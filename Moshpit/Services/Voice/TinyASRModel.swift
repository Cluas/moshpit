import Foundation
import MoshpitKit

// MARK: - TinyASR catalog & routing

/// Telegram's bundled int4 streaming + full-context Zipformer2 recognizer and
/// Silero VAD / TinyLID helper (Apache-2.0, vendored in `vendor/tinyasr`).
enum TinyASR {
    static let variant = "tinyasr-bundled"
    static let displayName = "TinyASR"
    static let zhFile = "zh.tzf"
    static let enFile = "en-es-it-pt.tzf"
    static let vadFile = "silero_vad.onnx"
    static let lidFile = "tinylid.bin"
    static let requiredFiles = [zhFile, enFile, vadFile, lidFile]
    static let approximateBytes: Int64 = 75_000_000
    static let hotwordLimit = 64
    static let supportedBaseLanguages: Set<String> = ["zh", "en", "es", "it", "pt"]
    /// Minimum VAD-detected speech samples (including padding) before running LID (~0.9 s).
    static let autoDetectMinSpeechSamples = 14_400
    /// Maximum samples to keep buffering after speech starts before forcing LID (~2.0 s).
    static let autoDetectMaxWaitAfterSpeechSamples = 32_000
    /// Leading silence preroll kept while waiting for speech so pre-roll onset isn't clipped (~0.5 s).
    static let autoDetectSilencePrerollSamples = 8_000
    /// How many new samples arrive between consecutive VAD speech probes (~0.25 s).
    static let autoDetectProbeStepSamples = 4_000

    /// Where build-time bundled TinyASR weights live inside the app bundle.
    static var bundledFolder: URL {
        let base = Bundle.main.resourceURL ?? Bundle.main.bundleURL
        return base.appendingPathComponent("TinyASR", isDirectory: true)
    }

    static func isComplete(_ folder: URL) -> Bool {
        let files = FileManager.default
        return requiredFiles.allSatisfy { name in
            let url = folder.appendingPathComponent(name)
            guard files.fileExists(atPath: url.path) else { return false }
            let size = (try? files.attributesOfItem(atPath: url.path)[.size] as? NSNumber)?.int64Value ?? 0
            return size > 0
        }
    }

    static func modelFile(forBaseLanguage code: String) -> String? {
        switch code {
        case "zh": return zhFile
        case "en", "es", "it", "pt": return enFile
        default: return nil
        }
    }

    static func sessionLanguage(baseLanguage: String,
                                script: DictationTranscript.ChineseScript?) -> String {
        guard baseLanguage == "zh" else { return baseLanguage }
        return script == .traditional ? "zh-Hant" : "zh-Hans"
    }

    /// TinyASR candidate languages derived from the user's spoken-language list,
    /// always including `"en"` for terminal command dictations.
    static func autoCandidates(from spokenLanguages: [String]) -> [String] {
        var candidates: [String] = []
        for identifier in spokenLanguages {
            let code = Locale(identifier: identifier).language.languageCode?.identifier ?? ""
            guard supportedBaseLanguages.contains(code), !candidates.contains(code) else { continue }
            candidates.append(code)
        }
        if !candidates.contains("en") {
            candidates.append("en")
        }
        return candidates
    }

    /// Resolves a `TinyAsrLid` verdict against `candidates`.
    ///
    /// `zh.tzf` carries ~7.4k Latin BPE tokens for Chinese-English code-switching
    /// whereas `en-es-it-pt.tzf` has no CJK vocabulary, so on bilingual (`zh` + `en`)
    /// setups a low-confidence `"en"` guess falls back to `"zh"`.
    static func chooseAutoLanguage(lidResult: (language: String, probability: Float)?,
                                   candidates: [String]) -> String {
        if let lidResult {
            let base = lidResult.language.split(separator: "-").first.map(String.init) ?? lidResult.language
            if base == "zh", candidates.contains("zh") {
                return "zh"
            }
            if base == "en", candidates.contains("zh"), lidResult.probability < 0.60 {
                return "zh"
            }
            if candidates.contains(base) {
                return base
            }
        }
        return candidates.first ?? "en"
    }

    /// Number of performance cores to dedicate to TinyASR inference (clamped to `2...4`).
    static func performanceCoreCount() -> UInt32 {
        var count: Int32 = 0
        var size = MemoryLayout<Int32>.size
        let cores: Int
        if sysctlbyname("hw.perflevel0.physicalcpu", &count, &size, nil, 0) == 0, count > 0 {
            cores = Int(count)
        } else {
            cores = ProcessInfo.processInfo.activeProcessorCount
        }
        return UInt32(max(2, min(4, cores)))
    }
}

// MARK: - Runtime & residency

/// Owns the resident `TinyAsrModel` (one `.tzf` at a time) and optional `TinyAsrLid`,
/// tracking active dictation sessions and unloading after 30 s of inactivity or on
/// memory warning / backgrounding via `WhisperModelResidency`.
actor TinyASRRuntime {
    static let shared = TinyASRRuntime()

    private let idleRelease: Duration
    private var loadedModel: (fileName: String, model: TinyAsrModel)?
    private var loadedLid: TinyAsrLid?
    private var loadingFile: String?
    private var loadWaiters: [CheckedContinuation<Void, Never>] = []
    private var sessions = WhisperSessionLedger()
    private var idleTimer: Task<Void, Never>?
    private var idleArming = 0

    init(idleRelease: Duration = .seconds(30)) {
        self.idleRelease = idleRelease
    }

    func beginSession() -> UUID {
        disarmIdleRelease()
        return sessions.open()
    }

    func endSession(_ id: UUID) {
        if sessions.close(id) {
            dropAll()
        } else {
            armIdleRelease()
        }
    }

    func unload() {
        if sessions.requestUnload() {
            dropAll()
        }
    }

    func model(fileName: String, folder: URL = TinyASR.bundledFolder) async throws -> TinyAsrModel {
        while loadingFile != nil {
            await withCheckedContinuation { loadWaiters.append($0) }
        }
        if let loadedModel, loadedModel.fileName == fileName {
            return loadedModel.model
        }
        guard TinyASR.isComplete(folder) else {
            throw WhisperModelFailure.notInstalled(TinyASR.displayName)
        }
        // Release any previous acoustic model first so zh.tzf and en-es-it-pt.tzf never share RAM.
        loadedModel = nil
        loadingFile = fileName
        defer {
            loadingFile = nil
            let waiting = loadWaiters
            loadWaiters.removeAll()
            for waiter in waiting { waiter.resume() }
        }

        let generation = sessions.generation
        let asrPath = folder.appendingPathComponent(fileName).path
        let vadPath = folder.appendingPathComponent(TinyASR.vadFile).path
        let threads = TinyASR.performanceCoreCount()
        let started = ContinuousClock.now
        let model = try await Task.detached(priority: .userInitiated) {
            try TinyAsrModel.loadFile(asrPath: asrPath, vadPath: vadPath, threads: threads)
        }.value
        let loadSeconds = WhisperModelStore.seconds(ContinuousClock.now - started)
        Log.voice.info(
            "voice load: model=\(fileName, privacy: .public) seconds=\(loadSeconds, privacy: .public)\(ProcessMemory.logSuffix, privacy: .public)")

        guard sessions.generation == generation else { return model }
        loadedModel = (fileName, model)
        armIdleRelease()
        return model
    }

    func lid(folder: URL = TinyASR.bundledFolder) async throws -> TinyAsrLid {
        if let loadedLid {
            return loadedLid
        }
        guard TinyASR.isComplete(folder) else {
            throw WhisperModelFailure.notInstalled(TinyASR.displayName)
        }
        let lidPath = folder.appendingPathComponent(TinyASR.lidFile).path
        let vadPath = folder.appendingPathComponent(TinyASR.vadFile).path
        let threads = TinyASR.performanceCoreCount()
        let generation = sessions.generation
        let lid = try await Task.detached(priority: .userInitiated) {
            try TinyAsrLid.loadFile(lidPath: lidPath, vadPath: vadPath, threads: threads)
        }.value
        guard sessions.generation == generation else { return lid }
        loadedLid = lid
        armIdleRelease()
        return lid
    }

    private func dropAll() {
        disarmIdleRelease()
        if let loaded = loadedModel {
            Log.voice.info(
                "voice unload: model=\(loaded.fileName, privacy: .public)\(ProcessMemory.logSuffix, privacy: .public)")
        }
        loadedModel = nil
        loadedLid = nil
    }

    private func armIdleRelease() {
        disarmIdleRelease()
        guard (loadedModel != nil || loadedLid != nil), sessions.openSessions.isEmpty else { return }
        let arming = idleArming
        let delay = idleRelease
        idleTimer = Task { [weak self] in
            try? await Task.sleep(for: delay)
            guard !Task.isCancelled else { return }
            await self?.idleExpired(arming)
        }
    }

    private func disarmIdleRelease() {
        idleArming += 1
        idleTimer?.cancel()
        idleTimer = nil
    }

    private func idleExpired(_ arming: Int) {
        guard arming == idleArming, sessions.openSessions.isEmpty, loadingFile == nil else { return }
        Log.voice.info("voice idle: releasing TinyASR after \(WhisperModelStore.seconds(self.idleRelease), privacy: .public)s unused")
        unload()
    }
}
