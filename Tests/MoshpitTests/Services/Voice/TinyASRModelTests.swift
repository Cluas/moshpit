import Foundation
import Testing
@testable import Moshpit

@Suite("TinyASR model & routing")
struct TinyASRModelTests {

    @Test("Maps supported base languages to the bundled model files")
    func modelFileMapping() {
        #expect(TinyASR.modelFile(forBaseLanguage: "zh") == "zh.tzf")
        #expect(TinyASR.modelFile(forBaseLanguage: "en") == "en-es-it-pt.tzf")
        #expect(TinyASR.modelFile(forBaseLanguage: "es") == "en-es-it-pt.tzf")
        #expect(TinyASR.modelFile(forBaseLanguage: "it") == "en-es-it-pt.tzf")
        #expect(TinyASR.modelFile(forBaseLanguage: "pt") == "en-es-it-pt.tzf")
        #expect(TinyASR.modelFile(forBaseLanguage: "ja") == nil)
        #expect(TinyASR.modelFile(forBaseLanguage: "ko") == nil)
        #expect(TinyASR.modelFile(forBaseLanguage: "yue") == nil)
    }

    @Test("Maps Chinese script to Simplified or Traditional session code")
    func sessionLanguageMapping() {
        #expect(TinyASR.sessionLanguage(baseLanguage: "zh", script: .simplified) == "zh-Hans")
        #expect(TinyASR.sessionLanguage(baseLanguage: "zh", script: .traditional) == "zh-Hant")
        #expect(TinyASR.sessionLanguage(baseLanguage: "zh", script: nil) == "zh-Hans")
        #expect(TinyASR.sessionLanguage(baseLanguage: "en", script: .traditional) == "en")
    }

    @Test("Auto candidates filter to supported languages and always include English")
    func autoCandidatesSelection() {
        #expect(TinyASR.autoCandidates(from: ["en-US"]) == ["en"])
        #expect(TinyASR.autoCandidates(from: ["zh-Hans-CN", "en-US"]) == ["zh", "en"])
        #expect(TinyASR.autoCandidates(from: ["ja-JP", "en-US"]) == ["en"])
        #expect(TinyASR.autoCandidates(from: ["ja-JP"]) == ["en"])
        #expect(TinyASR.autoCandidates(from: ["es-ES", "zh-Hant-TW"]) == ["es", "zh", "en"])
    }

    @Test("Auto language resolution prefers Chinese on low-confidence English code-switching")
    func chooseAutoLanguage() {
        let bilingual = ["zh", "en"]
        let zhHit = TinyASR.chooseAutoLanguage(lidResult: ("zh", 0.55), candidates: bilingual)
        #expect(zhHit == "zh")

        let weakEn = TinyASR.chooseAutoLanguage(lidResult: ("en", 0.55), candidates: bilingual)
        #expect(weakEn == "zh")

        let moderateEn = TinyASR.chooseAutoLanguage(lidResult: ("en", 0.68), candidates: bilingual)
        #expect(moderateEn == "en")

        let strongEn = TinyASR.chooseAutoLanguage(lidResult: ("en", 0.88), candidates: bilingual)
        #expect(strongEn == "en")

        let enWithRegion = TinyASR.chooseAutoLanguage(lidResult: ("en-US", 0.90), candidates: bilingual)
        #expect(enWithRegion == "en")

        let noLid = TinyASR.chooseAutoLanguage(lidResult: nil, candidates: bilingual)
        #expect(noLid == "zh")

        let spanish = TinyASR.chooseAutoLanguage(lidResult: ("es", 0.80), candidates: ["es", "en"])
        #expect(spanish == "es")
    }

    @Test("LocalDictationPlan routes TinyASR variant to tinyasr")
    func localPlanRouting() {
        let plan = LocalDictationPlan.plan(variant: TinyASR.variant, streamingInstalled: false)
        #expect(plan == .tinyasr)
        let fam = WhisperModelStore.family(of: TinyASR.variant)
        #expect(fam == .tinyasr)
    }

    @Test("Bundled model sets bundled flag and is excluded from downloadable storage total")
    func modelPageStateForBundledModel() {
        let options = [
            WhisperModelOption(
                id: TinyASR.variant,
                name: TinyASR.displayName,
                summary: "Built in.",
                approximateBytes: TinyASR.approximateBytes,
                installedBytes: 0,
                partialBytes: 0,
                isBundled: true),
            WhisperModelOption(
                id: "openai_whisper-base",
                name: "Base",
                summary: "Fast.",
                approximateBytes: 145_000_000,
                installedBytes: 150_000_000,
                partialBytes: 0),
        ]
        let state = WhisperModelPageModel.state(
            options: options, progress: [:], failure: nil, selected: TinyASR.variant)
        #expect(state.models.count == 2)
        #expect(state.models[0].bundled)
        #expect(state.models[0].selected)
        #expect(!state.models[1].bundled)
        #expect(state.storage == WhisperModelPageModel.format(150_000_000))

        let onlyBundled = WhisperModelPageModel.state(
            options: [options[0]], progress: [:], failure: nil, selected: TinyASR.variant)
        #expect(onlyBundled.storage == nil)
    }

    @Test("TinyASRDictationEngine direct mode streams updates, forwards hotwords, and releases lease")
    func engineDirectMode() async throws {
        let backend = FakeTinyASRBackend()
        let engine = TinyASRDictationEngine(
            candidates: ["zh"],
            label: "TinyASR · Auto",
            hotwords: ["AppSettings.swift", "tinyasr"],
            script: .simplified,
            backend: backend,
            isAvailable: { true })

        try await engine.prepare { _ in }
        try await engine.start()

        let pump = Task<[DictationUpdate], Error> {
            var collected: [DictationUpdate] = []
            for try await update in engine.updates {
                collected.append(update)
            }
            return collected
        }

        engine.append(samples: [Float](repeating: 0.1, count: 1_600))
        await engine.finishAudio()
        let updates = try await pump.value

        #expect(!updates.isEmpty)
        let lastUpdate = try #require(updates.last)
        #expect(lastUpdate == DictationUpdate(finalizedText: "打开 AppSettings.swift", volatileText: ""))

        let opened = await backend.openedCalls
        #expect(opened.count == 1)
        #expect(opened[0].fileName == "zh.tzf")
        #expect(opened[0].lang == "zh-Hans")
        #expect(opened[0].hotwords == ["AppSettings.swift", "tinyasr"])
        let lidCalls = await backend.lidCalls
        #expect(lidCalls == 0)
        let openLeases = await backend.openLeases
        #expect(openLeases.isEmpty)
    }

    @Test("TinyASRDictationEngine bilingual auto mode buffers 1.2s, runs LID, and replays samples")
    func engineAutoLidMode() async throws {
        let backend = FakeTinyASRBackend()
        await backend.setNextLid(("en", 0.92))
        let engine = TinyASRDictationEngine(
            candidates: ["zh", "en"],
            label: "TinyASR · Auto",
            hotwords: ["Cargo.toml"],
            script: .simplified,
            backend: backend,
            isAvailable: { true })

        try await engine.prepare { _ in }
        try await engine.start()

        let pump = Task<[DictationUpdate], Error> {
            var collected: [DictationUpdate] = []
            for try await update in engine.updates {
                collected.append(update)
            }
            return collected
        }

        // Under 1.2s triggers LID only once threshold or finishAudio is reached.
        engine.append(samples: [Float](repeating: 0.05, count: 10_000))
        engine.append(samples: [Float](repeating: 0.05, count: 10_000))
        await engine.finishAudio()
        let updates = try await pump.value

        let lidCalls = await backend.lidCalls
        #expect(lidCalls == 1)
        let opened = await backend.openedCalls
        #expect(opened.count == 1)
        #expect(opened[0].fileName == "en-es-it-pt.tzf")
        #expect(opened[0].lang == "en")
        let lastUpdate = try #require(updates.last)
        #expect(lastUpdate.volatileText.isEmpty)
        let pushedSamples = backend.pushedSampleCount
        #expect(pushedSamples == 20_000)
        let openLeases = await backend.openLeases
        #expect(openLeases.isEmpty)
    }

    @Test("TinyASRDictationEngine auto mode waits through leading silence before running LID")
    func engineAutoLidWaitsThroughLeadingSilenceBeforeDetecting() async throws {
        let backend = FakeTinyASRBackend()
        await backend.setNextLid(("en", 0.92))
        let engine = TinyASRDictationEngine(
            candidates: ["zh", "en"],
            label: "TinyASR · Auto",
            script: .simplified,
            backend: backend,
            isAvailable: { true })

        try await engine.prepare { _ in }
        try await engine.start()

        let pump = Task<[DictationUpdate], Error> {
            var collected: [DictationUpdate] = []
            for try await update in engine.updates {
                collected.append(update)
            }
            return collected
        }

        // Feed 3 seconds of leading silence in chunks; LID must stay idle and preroll stays trimmed.
        for _ in 0..<3 {
            engine.append(samples: [Float](repeating: 0.0, count: 16_000))
            try await Task.sleep(for: .milliseconds(25))
        }
        let lidDuringSilence = await backend.lidCalls
        #expect(lidDuringSilence == 0)

        // Now speak English for 1 second.
        engine.append(samples: [Float](repeating: 0.1, count: 16_000))
        await engine.finishAudio()
        _ = try await pump.value

        let lidAfterSpeech = await backend.lidCalls
        #expect(lidAfterSpeech == 1)
        let opened = await backend.openedCalls
        #expect(opened.count == 1)
        #expect(opened[0].fileName == "en-es-it-pt.tzf")
        #expect(opened[0].lang == "en")
        let pushedSamples = backend.pushedSampleCount
        #expect(pushedSamples > 16_000)
        #expect(pushedSamples < 48_000)
    }

    @Test("TinyASRDictationEngine cancel ends stream cleanly and releases lease")
    func engineCancel() async throws {
        let backend = FakeTinyASRBackend()
        let engine = TinyASRDictationEngine(
            candidates: ["zh", "en"],
            label: "TinyASR · Auto",
            backend: backend,
            isAvailable: { true })

        try await engine.prepare { _ in }
        try await engine.start()
        engine.cancel()

        var updates: [DictationUpdate] = []
        for try await update in engine.updates {
            updates.append(update)
        }
        #expect(updates.isEmpty)

        // Allow detached lease cleanup task to settle.
        try await Task.sleep(for: .milliseconds(20))
        let openLeases = await backend.openLeases
        #expect(openLeases.isEmpty)
    }
}

// MARK: - Fakes

private final class PushCounter: @unchecked Sendable {
    private let lock = NSLock()
    private var count = 0

    var value: Int {
        lock.withLock { count }
    }

    func add(_ samples: Int) {
        lock.withLock { count += samples }
    }
}

private actor FakeTinyASRBackend: TinyASRBackend {
    struct OpenedCall: Equatable {
        let fileName: String
        let lang: String
        let hotwords: [String]
    }

    private(set) var openLeases: Set<UUID> = []
    private(set) var lidCalls = 0
    private(set) var openedCalls: [OpenedCall] = []
    private let counter = PushCounter()
    nonisolated var pushedSampleCount: Int { counter.value }
    private var lidAnswer: (language: String, probability: Float)? = ("zh", 0.9)

    func setNextLid(_ answer: (language: String, probability: Float)?) {
        lidAnswer = answer
    }

    func beginSession() async -> UUID {
        let id = UUID()
        openLeases.insert(id)
        return id
    }

    func endSession(_ id: UUID) async {
        openLeases.remove(id)
    }

    func speechSampleCount(samples: [Float]) async throws -> Int {
        samples.reduce(0) { count, sample in
            abs(sample) > 0.01 ? count + 1 : count
        }
    }

    func detectLanguage(samples _: [Float], candidates _: [String]) async throws -> (language: String, probability: Float)? {
        lidCalls += 1
        return lidAnswer
    }

    func openSession(fileName: String, lang: String, hotwords: [String], lowCpu _: Bool) async throws -> any TinyASRSessionDriving {
        openedCalls.append(OpenedCall(fileName: fileName, lang: lang, hotwords: hotwords))
        let counter = self.counter
        return FakeSession(onPush: { count in
            counter.add(count)
        })
    }

    private final class FakeSession: TinyASRSessionDriving, @unchecked Sendable {
        let onPush: @Sendable (Int) -> Void

        init(onPush: @escaping @Sendable (Int) -> Void) {
            self.onPush = onPush
        }

        func push(samples: [Float]) -> TinyASREngineUpdate {
            onPush(samples.count)
            return TinyASREngineUpdate(finalized: "打开", volatile: "AppSettings.swift")
        }

        func finish() -> TinyASREngineUpdate {
            TinyASREngineUpdate(finalized: "打开 AppSettings.swift", volatile: "")
        }
    }
}
