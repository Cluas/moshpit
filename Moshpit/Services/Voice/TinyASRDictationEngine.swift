import AVFoundation
import Foundation
import MoshpitKit

// MARK: - Testable backend seam

struct TinyASREngineUpdate: Equatable, Sendable {
    let finalized: String
    let volatile: String
    let turnFinished: Bool

    init(finalized: String, volatile: String, turnFinished: Bool = false) {
        self.finalized = finalized
        self.volatile = volatile
        self.turnFinished = turnFinished
    }
}

protocol TinyASRSessionDriving: AnyObject, Sendable {
    func push(samples: [Float]) -> TinyASREngineUpdate
    func finish() -> TinyASREngineUpdate
}

protocol TinyASRBackend: Sendable {
    func beginSession() async -> UUID
    func endSession(_ id: UUID) async
    func speechSampleCount(samples: [Float]) async throws -> Int
    func detectLanguage(samples: [Float], candidates: [String]) async throws -> (language: String, probability: Float)?
    func openSession(fileName: String, lang: String, hotwords: [String], lowCpu: Bool) async throws -> any TinyASRSessionDriving
}

private final class FfiTinyASRSession: TinyASRSessionDriving, @unchecked Sendable {
    private let session: TinyAsrSession

    init(session: TinyAsrSession) {
        self.session = session
    }

    func push(samples: [Float]) -> TinyASREngineUpdate {
        let update = session.push(samples: samples)
        return TinyASREngineUpdate(
            finalized: update.finalized,
            volatile: update.volatile,
            turnFinished: update.turnFinished
        )
    }

    func finish() -> TinyASREngineUpdate {
        let update = session.finish()
        return TinyASREngineUpdate(
            finalized: update.finalized,
            volatile: update.volatile,
            turnFinished: update.turnFinished
        )
    }
}

struct RuntimeTinyASRBackend: TinyASRBackend {
    private let runtime: TinyASRRuntime
    private let folder: URL

    init(runtime: TinyASRRuntime = .shared, folder: URL = TinyASR.bundledFolder) {
        self.runtime = runtime
        self.folder = folder
    }

    func beginSession() async -> UUID {
        await runtime.beginSession()
    }

    func endSession(_ id: UUID) async {
        await runtime.endSession(id)
    }

    func speechSampleCount(samples: [Float]) async throws -> Int {
        let lid = try await runtime.lid(folder: folder)
        return Int(lid.speechSampleCount(samples: samples))
    }

    func detectLanguage(samples: [Float], candidates: [String]) async throws -> (language: String, probability: Float)? {
        let lid = try await runtime.lid(folder: folder)
        return lid.detect(samples: samples, candidates: candidates).map {
            ($0.language, $0.probability)
        }
    }

    func openSession(fileName: String, lang: String, hotwords: [String], lowCpu: Bool) async throws -> any TinyASRSessionDriving {
        let model = try await runtime.model(fileName: fileName, folder: folder)
        let session = try model.startSession(lang: lang, hotwords: hotwords, lowCpu: lowCpu)
        return FfiTinyASRSession(session: session)
    }
}

// MARK: - Engine

/// Dictation engine powered by Telegram's bundled TinyASR model.
///
/// Audio capture callbacks push 16 kHz mono float samples into an in-memory queue
/// without blocking the audio tap. A background worker task drives either a direct
/// session (when the language is pinned or a single candidate exists) or waits for
/// Silero VAD speech (`TinyASR.autoDetectMinSpeechSamples`) before classifying the
/// spoken language with `TinyAsrLid` and replaying buffered samples into the `.tzf` model.
final class TinyASRDictationEngine: DictationEngine, @unchecked Sendable {
    let updates: AsyncThrowingStream<DictationUpdate, Error>
    let label: String

    var finalizeTimeout: Duration {
        .seconds(max(15, Int(recordedSeconds)))
    }

    private let backend: any TinyASRBackend
    private let isAvailable: @Sendable () -> Bool
    private let candidates: [String]
    private let hotwords: [String]
    private let script: DictationTranscript.ChineseScript?
    private let updateContinuation: AsyncThrowingStream<DictationUpdate, Error>.Continuation
    private let converter = DictationBufferConverter()

    private static let targetFormat = AVAudioFormat(
        commonFormat: .pcmFormatFloat32, sampleRate: 16_000, channels: 1, interleaved: false)
    private static let maximumSamples = 16_000 * 600

    private let lock = NSLock()
    private var pendingSamples: [Float] = []
    private var heardSamples = 0
    private var inputFinished = false
    private var cancelled = false
    private var waiter: CheckedContinuation<Void, Never>?
    private var workerTask: Task<Void, Never>?
    private var sessionLease: UUID?

    private var recordedSeconds: Double {
        lock.withLock { Double(heardSamples) / 16_000 }
    }

    init(candidates: [String],
         label: String,
         hotwords: [String] = [],
         script: DictationTranscript.ChineseScript? = nil,
         backend: any TinyASRBackend = RuntimeTinyASRBackend(),
         isAvailable: @escaping @Sendable () -> Bool = { TinyASR.isComplete(TinyASR.bundledFolder) }) {
        self.candidates = candidates.isEmpty ? ["en"] : candidates
        self.label = label
        self.hotwords = Array(hotwords.prefix(TinyASR.hotwordLimit))
        self.script = script
        self.backend = backend
        self.isAvailable = isAvailable
        (updates, updateContinuation) = AsyncThrowingStream.makeStream()
    }

    deinit {
        workerTask?.cancel()
        if let lease = lock.withLock({ () -> UUID? in
            let id = sessionLease
            sessionLease = nil
            return id
        }) {
            let backend = self.backend
            Task { await backend.endSession(lease) }
        }
    }

    func prepare(onProgress: @escaping @Sendable (DictationPreparation) -> Void) async throws {
        onProgress(.loading)
        Log.voice.info("voice prepare: model=\(TinyASR.variant, privacy: .public)\(ProcessMemory.logSuffix, privacy: .public)")
        guard isAvailable() else {
            throw DictationFailure.noWhisperModel
        }
        let lease = await backend.beginSession()
        let keep = lock.withLock { () -> Bool in
            guard !cancelled else { return false }
            sessionLease = lease
            return true
        }
        guard keep else {
            await backend.endSession(lease)
            throw CancellationError()
        }
    }

    func start() async throws {
        guard Self.targetFormat != nil else {
            throw DictationFailure.audioCapture(
                String(localized: "16 kHz mono audio is unavailable on this device."))
        }
        let shouldStart = lock.withLock { () -> Bool in
            guard !cancelled else { return false }
            pendingSamples.removeAll(keepingCapacity: true)
            heardSamples = 0
            inputFinished = false
            return true
        }
        guard shouldStart else { throw CancellationError() }
        workerTask = Task.detached(priority: .userInitiated) { [weak self] in
            await self?.runWorker()
        }
    }

    func append(_ buffer: AVAudioPCMBuffer) {
        guard let format = Self.targetFormat else { return }
        let converted: AVAudioPCMBuffer
        do {
            converted = try converter.convert(buffer, to: format)
        } catch {
            Log.voice.error("tinyasr buffer conversion failed: \(error.localizedDescription)")
            return
        }
        guard let channel = converted.floatChannelData?[0] else { return }
        let frames = Int(converted.frameLength)
        guard frames > 0 else { return }
        let slice = Array(UnsafeBufferPointer(start: channel, count: frames))
        enqueue(samples: slice)
    }

    /// Directly appends 16 kHz mono float samples (exposed for deterministic unit tests).
    func append(samples: [Float]) {
        guard !samples.isEmpty else { return }
        enqueue(samples: samples)
    }

    private func enqueue(samples: [Float]) {
        let toWake: CheckedContinuation<Void, Never>? = lock.withLock {
            guard !cancelled, !inputFinished else { return nil }
            let remaining = Self.maximumSamples - heardSamples
            guard remaining > 0 else { return nil }
            let accepted = min(remaining, samples.count)
            pendingSamples.append(contentsOf: samples.prefix(accepted))
            heardSamples += accepted
            let w = waiter
            waiter = nil
            return w
        }
        toWake?.resume()
    }

    func finishAudio() async {
        let toWake: CheckedContinuation<Void, Never>? = lock.withLock {
            inputFinished = true
            let w = waiter
            waiter = nil
            return w
        }
        toWake?.resume()
        await workerTask?.value
    }

    func cancel() {
        let (toWake, task, lease) = lock.withLock { () -> (CheckedContinuation<Void, Never>?, Task<Void, Never>?, UUID?) in
            cancelled = true
            inputFinished = true
            let w = waiter
            waiter = nil
            let t = workerTask
            workerTask = nil
            let l = sessionLease
            sessionLease = nil
            return (w, t, l)
        }
        toWake?.resume()
        task?.cancel()
        updateContinuation.finish()
        if let lease {
            let backend = self.backend
            Task { await backend.endSession(lease) }
        }
    }

    // MARK: - Worker pipeline

    private func runWorker() async {
        defer { releaseLease() }
        do {
            var prebuffered: [Float] = []
            let baseLanguage: String
            if candidates.count == 1 {
                baseLanguage = candidates[0]
            } else {
                var samplesSinceLastProbe = 0
                var sawSpeechAtCount: Int?
                while true {
                    if lock.withLock({ cancelled }) {
                        updateContinuation.finish()
                        return
                    }
                    let (chunk, eof) = takePending()
                    if !chunk.isEmpty {
                        prebuffered.append(contentsOf: chunk)
                        samplesSinceLastProbe += chunk.count
                    }
                    if eof {
                        break
                    }
                    if samplesSinceLastProbe >= TinyASR.autoDetectProbeStepSamples,
                       prebuffered.count >= TinyASR.autoDetectProbeStepSamples {
                        samplesSinceLastProbe = 0
                        let speechSamples = try await backend.speechSampleCount(samples: prebuffered)
                        if speechSamples > 0 {
                            let startedAt = sawSpeechAtCount ?? prebuffered.count
                            if sawSpeechAtCount == nil {
                                sawSpeechAtCount = startedAt
                            }
                            if speechSamples >= TinyASR.autoDetectMinSpeechSamples
                                || (prebuffered.count - startedAt) >= TinyASR.autoDetectMaxWaitAfterSpeechSamples {
                                break
                            }
                        } else if sawSpeechAtCount == nil,
                                  prebuffered.count > TinyASR.autoDetectSilencePrerollSamples * 2 {
                            prebuffered.removeFirst(prebuffered.count - TinyASR.autoDetectSilencePrerollSamples)
                        }
                    }
                    await waitForInput()
                }
                if lock.withLock({ cancelled }) {
                    updateContinuation.finish()
                    return
                }
                if prebuffered.isEmpty {
                    updateContinuation.yield(DictationUpdate(finalizedText: "", volatileText: ""))
                    updateContinuation.finish()
                    return
                }
                let detected = try await backend.detectLanguage(samples: prebuffered, candidates: candidates)
                baseLanguage = TinyASR.chooseAutoLanguage(lidResult: detected, candidates: candidates)
                let detectedLabel = detected?.language ?? "none"
                let detectedProb = detected?.probability ?? 0
                let bufferedSeconds = String(format: "%.2f", Double(prebuffered.count) / 16_000)
                Log.voice.info(
                    "voice lid: candidates=\(self.candidates.joined(separator: ","), privacy: .public) detected=\(detectedLabel, privacy: .public) p=\(String(format: "%.2f", detectedProb), privacy: .public) chosen=\(baseLanguage, privacy: .public) buffered=\(bufferedSeconds, privacy: .public)s")
            }

            guard let fileName = TinyASR.modelFile(forBaseLanguage: baseLanguage) else {
                throw DictationFailure.unsupportedLanguage(baseLanguage)
            }
            let sessionLang = TinyASR.sessionLanguage(baseLanguage: baseLanguage, script: script)
            let session = try await backend.openSession(
                fileName: fileName, lang: sessionLang, hotwords: hotwords, lowCpu: false)

            if !prebuffered.isEmpty {
                let initial = session.push(samples: prebuffered)
                emit(initial)
                prebuffered.removeAll(keepingCapacity: false)
            }

            while true {
                if lock.withLock({ cancelled }) {
                    updateContinuation.finish()
                    return
                }
                let (chunk, eof) = takePending()
                if !chunk.isEmpty {
                    let update = session.push(samples: chunk)
                    emit(update)
                    continue
                }
                if eof {
                    break
                }
                await waitForInput()
            }

            if lock.withLock({ cancelled }) {
                updateContinuation.finish()
                return
            }
            let started = ContinuousClock.now
            let finalUpdate = session.finish()
            let formatted = format(finalUpdate.finalized)
            Log.voice.info(
                "voice final: model=\(fileName, privacy: .public) lang=\(sessionLang, privacy: .public) audio=\(String(format: "%.2f", self.recordedSeconds), privacy: .public)s wall=\(WhisperModelStore.seconds(ContinuousClock.now - started), privacy: .public)s chars=\(formatted.count, privacy: .public)\(ProcessMemory.logSuffix, privacy: .public)")
            updateContinuation.yield(DictationUpdate(
                finalizedText: formatted,
                volatileText: "",
                turnFinished: finalUpdate.turnFinished
            ))
            updateContinuation.finish()
        } catch is CancellationError {
            updateContinuation.finish()
        } catch let failure as DictationFailure {
            if !lock.withLock({ cancelled }) {
                updateContinuation.finish(throwing: failure)
            } else {
                updateContinuation.finish()
            }
        } catch {
            if !lock.withLock({ cancelled }) {
                updateContinuation.finish(throwing: DictationFailure.engine(error.localizedDescription))
            } else {
                updateContinuation.finish()
            }
        }
    }

    private func takePending() -> (samples: [Float], eof: Bool) {
        lock.withLock {
            let chunk = pendingSamples
            pendingSamples.removeAll(keepingCapacity: true)
            return (chunk, inputFinished)
        }
    }

    private func waitForInput() async {
        await withCheckedContinuation { cont in
            let resumeNow = lock.withLock { () -> Bool in
                if cancelled || inputFinished || !pendingSamples.isEmpty {
                    return true
                }
                waiter = cont
                return false
            }
            if resumeNow {
                cont.resume()
            }
        }
    }

    private func emit(_ update: TinyASREngineUpdate) {
        guard !lock.withLock({ cancelled }) else { return }
        let finalized = format(update.finalized)
        let volatile = format(update.volatile)
        updateContinuation.yield(DictationUpdate(
            finalizedText: finalized,
            volatileText: volatile,
            turnFinished: update.turnFinished
        ))
    }

    private func format(_ text: String) -> String {
        guard !text.isEmpty else { return "" }
        let converted = DictationTranscript.converting(text, to: script)
        return DictationTranscript.collapsingRepeats(converted)
    }

    private func releaseLease() {
        let lease = lock.withLock { () -> UUID? in
            let id = sessionLease
            sessionLease = nil
            return id
        }
        if let lease {
            let backend = self.backend
            Task { await backend.endSession(lease) }
        }
    }
}
