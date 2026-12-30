import AVFoundation
import Foundation
import Observation
import MoshpitKit

/// One incremental update from a dictation engine: the complete transcript
/// state so far, not a delta. Engines own the assembly because the two
/// recognition APIs report differently — SpeechAnalyzer emits *segments*
/// (finalized text accumulates, the volatile hypothesis is replaced), while
/// SFSpeechRecognizer re-reports the *whole utterance* on every callback.
/// Normalizing here keeps the controller and UI dumb.
struct DictationUpdate: Equatable, Sendable {
    /// Text the engine has committed — it will not change anymore.
    var finalizedText: String
    /// The engine's current in-flight hypothesis for the audio after
    /// `finalizedText`. Rendered dimmer in the UI; replaced on every update.
    var volatileText: String
    /// TinyASR's EOU signal: true when the model detects the user has
    /// finished their turn and no unfinalized speech remains.
    var turnFinished: Bool = false
}

/// What `prepare()` is currently doing, so the overlay can say which of the
/// two very different waits the user is looking at — fetching hundreds of
/// megabytes, or loading bytes that are already on disk.
enum DictationPreparation: Equatable, Sendable {
    /// Fetching model assets. 0…1 where the source reports progress.
    case downloading(progress: Double)
    /// Assets are local; CoreML or the speech daemon is loading them.
    case loading
}

/// Where a dictation session currently is. Drives the overlay's status line
/// and which controls make sense (Insert is only offered while listening).
enum DictationPhase: Equatable {
    case idle
    /// Permission checks + engine selection underway (sub-second normally).
    case starting
    /// First use of an on-device model locale: the system is downloading its
    /// speech assets. `progress` is 0…1 where known.
    case downloadingModel(progress: Double)
    /// Assets are on disk and being loaded into memory. Distinct from
    /// `downloadingModel` because it needs no network and is bounded — a
    /// Whisper model can spend several seconds here on first load while
    /// CoreML compiles it, and "Downloading 100%" sitting still is alarming.
    case loadingModel
    case listening
    /// User stopped recording to review or edit in the panel before committing.
    case paused
    /// Mic stopped; waiting for the engine to finalize the tail of the audio.
    case finishing
    /// The system took the microphone (call, Siri). Whatever was heard is
    /// kept — Insert still works; only new audio is off the table.
    case interrupted
    case failed(DictationFailure)
}

enum DictationFailure: Equatable, Error {
    case microphoneDenied
    case speechRecognitionDenied
    /// No engine on this device/OS can transcribe the chosen language.
    case unsupportedLanguage(String)
    /// Whisper is selected but no model is on disk. Recoverable, and the fix
    /// is a specific place in Settings — so it says where.
    case noWhisperModel
    case audioCapture(String)
    case engine(String)

    /// User-facing message for the overlay's failed state.
    var message: String {
        switch self {
        case .microphoneDenied:
            return String(localized: "Microphone access is off. Enable it in Settings → Privacy → Microphone.")
        case .speechRecognitionDenied:
            return String(localized: "Speech recognition is off. Enable it in Settings → Privacy → Speech Recognition.")
        case .unsupportedLanguage(let name):
            return String(localized: "Dictation isn't available for \(name) on this device.")
        case .noWhisperModel:
            return String(localized: "No Whisper model is downloaded yet. Pick one in Settings → Voice Input → Model.")
        case .audioCapture(let detail):
            return String(localized: "Couldn't start the microphone: \(detail)")
        case .engine(let detail):
            return detail
        }
    }
}

/// Everything a session needs to choose an engine and a language. Assembled
/// from `AppSettings` at the moment the mic key is tapped, so changing any of
/// it in Settings takes effect on the next session with no extra plumbing.
struct DictationRequest: Equatable, Sendable {
    var engine: VoiceEngineKind = .whisper
    /// BCP-47 for the Apple engines; "" means Automatic.
    var appleLocaleId: String = ""
    /// Whisper language code ("zh", "en", …); "" means let Whisper detect.
    var whisperLanguage: String = ""
    /// Whisper variant; "" means use the best installed one.
    var whisperModelId: String = ""
    /// Words to expect, best first: the agent, the project, file names and
    /// identifiers on the pane's screen (`DictationHotwords`). Read from the
    /// pane when the mic key is tapped; empty outside a terminal.
    var hotwords: [String] = []
}

extension DictationFailure: LocalizedError {
    /// So a failure that leaks into a generic `localizedDescription` still
    /// reads as its real message, not "error 4".
    var errorDescription: String? { message }
}

/// A speech-to-text engine the controller can drive. Two implementations:
/// `ModernDictationEngine` (iOS 26+, SpeechAnalyzer's on-device models) and
/// `LegacyDictationEngine` (SFSpeechRecognizer, iOS 18–25). Tests inject a
/// scripted fake through `VoiceDictationController`'s factory.
protocol DictationEngine: AnyObject {
    /// Complete-state updates, finishing when the engine has delivered its
    /// final result (after `finishAudio()`) or throwing on recognition error.
    var updates: AsyncThrowingStream<DictationUpdate, Error> { get }
    /// Short label naming the engine and language actually in play — shown on
    /// the overlay so a session running in the wrong language is visible
    /// *before* the user talks to it for a minute and gets nonsense back.
    var label: String { get }
    /// How long `finishAudio()` may take before the controller gives up and
    /// keeps whatever transcript exists. Engines that stream have delivered
    /// nearly everything by then; Whisper does all its work here and needs
    /// room proportional to the utterance.
    var finalizeTimeout: Duration { get }
    /// Authorization + model assets. May be slow on first use of a locale
    /// (model download, then load) — progress lands in `onProgress`.
    func prepare(onProgress: @escaping @Sendable (DictationPreparation) -> Void) async throws
    /// Begin accepting audio. Only valid after `prepare()`.
    func start() async throws
    /// Feed one microphone buffer. Called on the audio tap's thread.
    func append(_ buffer: AVAudioPCMBuffer)
    /// No more audio is coming — finalize and end `updates`.
    func finishAudio() async
    /// Abandon the session; `updates` ends without further results.
    func cancel()
}

extension DictationEngine {
    /// Streaming engines have essentially finished by the time the mic stops.
    var finalizeTimeout: Duration { .seconds(5) }
}

/// Microphone capture, abstracted so controller tests never touch real audio
/// hardware (Simulator CI has no deterministic mic).
protocol DictationAudioSource: AnyObject {
    /// Ask for (or verify) record permission. False = denied.
    func requestPermission() async -> Bool
    /// Start capturing. `onBuffer` fires on the audio thread with raw mic
    /// buffers; `onLevel` fires with a 0…1 loudness for the level meter;
    /// `onInterruption` fires when the system takes the mic away (phone call).
    func start(onBuffer: @escaping @Sendable (AVAudioPCMBuffer) -> Void,
               onLevel: @escaping @Sendable (Float) -> Void,
               onInterruption: @escaping @Sendable () -> Void) throws
    func stop()
}

/// Drives one dictation session: mic permission → engine prep (model
/// download) → live transcription → insert-or-cancel. Owned by the terminal
/// screen while the overlay is up; thrown away afterwards.
///
/// The transcript is buffered here and only *sent to the remote* when the
/// user taps Insert — dictating straight into a shell would make every
/// mis-hearing an executed keystroke. (Blink's Prompt Mode and Termius's
/// voice typing made the same call: compose first, commit once.)
@Observable
@MainActor
final class VoiceDictationController {
    private(set) var phase: DictationPhase = .idle
    private(set) var finalizedText = ""
    private(set) var volatileText = ""
    /// Mic loudness 0…1 for the overlay's level meter.
    private(set) var level: Float = 0
    /// Engine + language of the running session, for the overlay's chip.
    /// Empty until an engine has been selected.
    private(set) var engineLabel = ""
    /// True while waiting for EOU grace period before auto-settling into `.paused`.
    private(set) var eouSettling = false
    /// True when the active session was started by hold-to-talk (Push-to-Talk).
    var holdToTalk = false

    /// Everything the user has said so far, as it would be inserted.
    var transcript: String {
        (editedTranscript ?? DictationTranscript.join(finalizedText, volatileText))
            .trimmingCharacters(in: .whitespacesAndNewlines)
    }

    var isListening: Bool { phase == .listening }

    @ObservationIgnored
    private let makeEngines: (DictationRequest, [String]) async throws -> [DictationEngine]
    @ObservationIgnored private let audioSource: DictationAudioSource
    @ObservationIgnored private var engine: DictationEngine?
    @ObservationIgnored private var consumeTask: Task<Void, Never>?
    /// Bumped by every `start` and `cancel`. A `start` still awaiting its
    /// engine when this moves on has been cancelled (or replaced) and must
    /// not wire anything up — and a `finish` still waiting on the engine's
    /// last words must not hand them out.
    @ObservationIgnored private var attempt = 0
    /// The stop in progress — mic off, engine finalizing — so a second
    /// caller (Insert tapped while an interruption is finalizing) waits for
    /// the same one instead of reading a half-finished transcript.
    @ObservationIgnored private var stopping: Task<Void, Never>?
    /// Set by a session's first `finish()`. Insert stays tappable while the
    /// engine finalizes, which can take seconds with Whisper; a second
    /// Insert (or Insert, then Send) used to get the transcript as well, and
    /// it was typed into the terminal twice.
    @ObservationIgnored private var finishClaimed = false
    /// The engine's final pass, while it runs: a cancel stops it the way the
    /// budget running out does, rather than leaving a Whisper decode working
    /// for nobody.
    @ObservationIgnored private var finalPass: Task<Void, Never>?
    /// The mic is open: started, and not stopped since.
    @ObservationIgnored private var capturing = false
    /// Transcript already captured before a `resume(_:)` from `.paused`.
    @ObservationIgnored private var prefixText = ""
    /// In-panel user edit kept off-observation so typing in the dictation
    /// editor never triggers an NSH panel rebuild mid-keystroke.
    @ObservationIgnored private var editedTranscript: String?
    /// Grace period after TinyASR reports `turnFinished` before auto-settling
    /// into `.paused` for review. Overridable in tests.
    @ObservationIgnored var eouGracePeriod: Duration = .milliseconds(1200)
    /// Invoked when EOU grace expires and the session transitions to `.paused`.
    @ObservationIgnored var onAutoSettle: (@MainActor () -> Void)?
    @ObservationIgnored private var eouTimer: Task<Void, Never>?

    init(engineFactory: @escaping (DictationRequest, [String]) async throws -> [DictationEngine]
             = DictationEngineFactory.candidates,
         audioSource: DictationAudioSource = MicrophoneAudioSource()) {
        makeEngines = engineFactory
        self.audioSource = audioSource
    }

    /// Let go mid-dictation: the terminal it belongs to went away (back to
    /// Home, a notification opening another pane). That is a cancel, and
    /// nothing else would make it one: the capture's stop observers hold
    /// the audio engine, so the mic stayed on, the orange dot with it and
    /// other apps' audio ducked, feeding an engine whose update stream kept
    /// it, model and all, for good (B861).
    deinit {
        if capturing { audioSource.stop() }
        engine?.cancel()
        consumeTask?.cancel()
        finalPass?.cancel()
    }

    /// Kick off a session. Safe to call from `.idle`/`.failed`; anything
    /// else is ignored. Use ``resume(_:)`` to append from `.paused`.
    func start(_ request: DictationRequest) async {
        switch phase {
        case .idle, .failed: break
        default: return
        }
        prefixText = ""
        editedTranscript = nil
        await begin(request)
    }

    /// Resume recording from `.paused`, preserving what was already heard
    /// (or edited) so new speech appends cleanly to it.
    func resume(_ request: DictationRequest) async {
        guard phase == .paused else { return }
        prefixText = transcript
        editedTranscript = nil
        await begin(request)
    }

    private func begin(_ request: DictationRequest) async {
        phase = .starting
        cancelEouTimer()
        finalizedText = prefixText
        volatileText = ""
        level = 0
        engineLabel = ""
        finishClaimed = false
        attempt += 1
        let attempt = self.attempt

        guard await audioSource.requestPermission() else {
            if attempt == self.attempt { phase = .failed(.microphoneDenied) }
            return
        }

        // Work down the candidate list: an engine whose locale looked fine
        // can still fail to prepare (asset install unavailable, reservation
        // cap) — degrade to the next one and only fail when all did.
        let onProgress: @Sendable (DictationPreparation) -> Void = { [weak self] step in
            Task { @MainActor [weak self] in
                // Don't regress the phase if listening already started
                // (progress callbacks can trail the install completing).
                guard let self, phase == .starting || isPreparing else { return }
                switch step {
                case .downloading(let progress): phase = .downloadingModel(progress: progress)
                case .loading: phase = .loadingModel
                }
            }
        }
        // Resolved here rather than inside the factory: reading the user's
        // language ranking and installed keyboards is main-actor work, and
        // this is the main actor.
        let spoken = VoiceLanguageResolver.spokenLanguageCandidates()
        var selected: DictationEngine?
        var lastError: Error?
        do {
            let candidates = try await makeEngines(request, spoken)
            for (index, candidate) in candidates.enumerated() {
                // Cancelled meanwhile: don't go on preparing the next one.
                guard attempt == self.attempt else { break }
                do {
                    try await candidate.prepare(onProgress: onProgress)
                    guard attempt == self.attempt else {
                        candidate.cancel()
                        break
                    }
                    try await candidate.start()
                    selected = candidate
                    // B677: which engine actually runs, and how far down
                    // the list it was.
                    Log.voice.info(
                        "voice engine: \(candidate.label, privacy: .public) (\(index + 1, privacy: .public) of \(candidates.count, privacy: .public))")
                    break
                } catch let failure as DictationFailure where failure == .speechRecognitionDenied {
                    // Denial is a user decision, not an engine defect —
                    // falling through would just re-ask. Surface it.
                    throw failure
                } catch {
                    lastError = error
                    candidate.cancel()
                    Log.voice.error("engine unavailable, trying next: \(error.localizedDescription)")
                }
            }
        } catch let failure as DictationFailure {
            if attempt == self.attempt { phase = .failed(failure) }
            return
        } catch {
            if attempt == self.attempt { phase = .failed(.engine(error.localizedDescription)) }
            return
        }
        // Cancelled while the engine was being prepared — a Whisper model
        // loading takes seconds, and the mic key or Cancel is right there.
        // Nothing may start now: this used to open the mic and go on
        // listening behind an overlay that was already gone, holding the
        // engine (and a Whisper model) for good.
        guard attempt == self.attempt else {
            selected?.cancel()
            return
        }
        guard let engine = selected else {
            if let failure = lastError as? DictationFailure {
                phase = .failed(failure)
            } else if let lastError {
                phase = .failed(.engine(lastError.localizedDescription))
            } else {
                phase = .failed(.engine(String(localized: "Speech recognition is unavailable.")))
            }
            return
        }
        self.engine = engine
        engineLabel = engine.label

        consumeTask = Task { [weak self] in
            do {
                for try await update in engine.updates {
                    guard let self else { return }
                    // One line, shown and inserted alike (B672).
                    let fresh = DictationTranscript.singleLine(update.finalizedText)
                    finalizedText = prefixText.isEmpty ? fresh : DictationTranscript.join(prefixText, fresh)
                    volatileText = DictationTranscript.singleLine(update.volatileText)
                    handleEou(turnFinished: update.turnFinished)
                }
            } catch {
                guard let self, phase == .listening else { return }
                // A DictationFailure travels as itself; anything else (an
                // Apple recognition error) keeps its own message.
                phase = .failed((error as? DictationFailure) ?? .engine(error.localizedDescription))
                stopAudio()
            }
        }

        do {
            try audioSource.start(
                onBuffer: { [weak engine] buffer in engine?.append(buffer) },
                onLevel: { [weak self] level in
                    Task { @MainActor [weak self] in self?.level = level }
                },
                onInterruption: { [weak self] in
                    Task { @MainActor [weak self] in await self?.handleInterruption() }
                })
        } catch {
            // The mic can fail after the audio session went active (with
            // other apps' audio ducked) and the tap went in: stop it, or the
            // music stays quiet behind the failure card (B860).
            stopAudio()
            engine.cancel()
            self.engine = nil
            phase = .failed(.audioCapture(error.localizedDescription))
            return
        }
        capturing = true
        phase = .listening
    }

    /// Stop the mic, let the engine finalize, and return the transcript
    /// (nil when nothing usable was heard). Ends in `.idle`.
    ///
    /// nil, too, for everything but the session's first call, and when the
    /// session is cancelled before the engine is done. Cancel stays on screen
    /// while the engine finalizes — seconds, with Whisper decoding the whole
    /// utterance here — and the transcript used to come back anyway once it
    /// was: the overlay had gone, and the words the user had just cancelled
    /// were typed into the terminal, with a Return after them if Send had
    /// started the finish.
    func finish() async -> String? {
        await finish(submit: false)?.text
    }

    /// What a finish hands the terminal: the text, whether Send may press
    /// Return after it, and whether B676 safety guard downgraded Send to
    /// Insert because the finalized words differed from what the user saw.
    struct Commit: Equatable {
        let text: String
        let submit: Bool
        var downgraded: Bool = false
    }

    /// Stop recording and finalize the transcript while keeping the panel
    /// open in `.paused` so the user can review or edit before committing
    /// (P1-2: tapping the mic key while listening no longer blind-inserts).
    func stopAndReview() async {
        guard phase == .listening || isPreparing else { return }
        cancelEouTimer()
        let attempt = self.attempt
        await stopListening()
        guard attempt == self.attempt, !finishClaimed else { return }
        finalizedText = transcript
        volatileText = ""
        engine = nil
        consumeTask = nil
        phase = .paused
    }

    /// Replace the buffered transcript after an in-panel user edit without
    /// firing an Observation rebuild while the editor has keyboard focus.
    func overrideTranscript(_ text: String) {
        editedTranscript = DictationTranscript.singleLine(text)
    }

    /// ``finish()`` for Insert (`submit` false) and Send (`submit` true).
    ///
    /// Send presses Return only on what the user read (B676). The tap comes
    /// before the engine's last word: Whisper decodes the whole recording
    /// only now, its live preview a second or more behind the speech, and
    /// Apple's engines may still revise their guess. The transcript that
    /// comes back can name a different file, or carry words the preview
    /// never showed — and Send used to press Return on it, executing a shell
    /// command nobody had read. When the words changed (not their case, their
    /// spacing or a sentence's punctuation: ``DictationTranscript/sameWords``)
    /// the text is typed and left for the user to send.
    /// Stop the mic and return the commit decision. `trustFinal` bypasses the
    /// B676 wording downgrade when the user explicitly sent via Push-to-Talk
    /// release (which has no separate review step).
    func finish(submit: Bool, trustFinal: Bool = false) async -> Commit? {
        guard !finishClaimed else { return nil }
        finishClaimed = true
        cancelEouTimer()
        let shown = transcript
        let attempt = self.attempt
        await stopListening()
        guard attempt == self.attempt else { return nil }
        let text = transcript
        reset()
        guard !text.isEmpty else { return nil }
        let same = trustFinal || DictationTranscript.sameWords(shown, text)
        return Commit(text: text, submit: submit && same, downgraded: submit && !same)
    }

    /// Abandon the session and discard the transcript.
    func cancel() {
        attempt += 1
        cancelEouTimer()
        stopAudio()
        engine?.cancel()
        consumeTask?.cancel()
        finalPass?.cancel()
        prefixText = ""
        editedTranscript = nil
        finalizedText = ""
        volatileText = ""
        reset()
    }

    /// Between "go" and "listening": fetching or loading model assets.
    private var isPreparing: Bool {
        if case .downloadingModel = phase { return true }
        return phase == .loadingModel
    }

    /// The system claimed the mic mid-session. Finalize what was heard and
    /// park in `.interrupted` so the user can still insert it.
    private func handleInterruption() async {
        guard phase == .listening || isPreparing else { return }
        cancelEouTimer()
        let attempt = self.attempt
        await stopListening()
        // Cancelled, or finished, meanwhile: the session is over.
        guard attempt == self.attempt, !finishClaimed else { return }
        phase = .interrupted
    }

    /// Mic off + engine finalization (bounded — a wedged recognizer must not
    /// hold the overlay hostage; whatever transcript exists is kept). A call
    /// while one is already running waits for that one.
    private func stopListening() async {
        if let stopping {
            await stopping.value
            return
        }
        guard phase == .listening || isPreparing else { return }
        let stop = Task { @MainActor in await self.finalize() }
        stopping = stop
        await stop.value
        stopping = nil
    }

    private func finalize() async {
        phase = .finishing
        stopAudio()
        guard let engine else { return }
        let consumeTask = consumeTask
        // The budget is the engine's, not a fixed 5 s: a streaming engine has
        // already delivered nearly everything, while Whisper hasn't started —
        // decoding a minute of speech happens entirely inside finishAudio(),
        // and cutting it off at 5 s would throw away the whole transcript.
        //
        // The wait has to END at the budget, which a task group racing the
        // two (as this did) never does: it returns only once every child has,
        // so the timer winning changed nothing while the finishing side sat on
        // an await nothing can cancel — `consumeTask.value`, behind a
        // recognizer that never delivered its final result once the audio
        // ended, or a final pass stuck inside `finishAudio()`. The overlay
        // stayed on "finishing" for good, and the `engine.cancel()` below
        // never ran. `WriteLane.wait` stops waiting at the budget instead.
        let budget = engine.finalizeTimeout
        let finishing = Task { @MainActor in
            await engine.finishAudio()
            await consumeTask?.value
        }
        finalPass = finishing
        defer { finalPass = nil }
        let stopped = ContinuousClock.now
        let finalized = await WriteLane.wait(atMost: budget) { await finishing.value }
        // B677: the wait between the tap and the text, whatever the engine.
        Log.voice.info(
            "voice finish: engine=\(engine.label, privacy: .public) wait=\(WhisperModelStore.seconds(ContinuousClock.now - stopped), privacy: .public)s finalized=\(finalized, privacy: .public)")
        if !finalized {
            // Out of budget. Stop the final pass where it can still be
            // stopped — a Whisper decode checks between windows, and would
            // otherwise hold the model past this session — let the recognizer
            // go, and stop reading it: its final result, should it ever come,
            // has nobody left to show it.
            finishing.cancel()
            engine.cancel()
            consumeTask?.cancel()
        }
    }

    private func stopAudio() {
        audioSource.stop()
        capturing = false
        level = 0
    }

    private func handleEou(turnFinished: Bool) {
        guard turnFinished, !holdToTalk, phase == .listening, !transcript.isEmpty else {
            cancelEouTimer()
            return
        }
        guard eouTimer == nil else { return }
        eouSettling = true
        let grace = eouGracePeriod
        let expectedAttempt = attempt
        eouTimer = Task { @MainActor [weak self] in
            try? await Task.sleep(for: grace)
            guard let self,
                  !Task.isCancelled,
                  attempt == expectedAttempt,
                  phase == .listening,
                  eouSettling
            else { return }
            eouTimer = nil
            eouSettling = false
            onAutoSettle?()
            await stopAndReview()
        }
    }

    private func cancelEouTimer() {
        eouTimer?.cancel()
        eouTimer = nil
        if eouSettling {
            eouSettling = false
        }
    }

    private func reset() {
        cancelEouTimer()
        holdToTalk = false
        engine = nil
        consumeTask = nil
        phase = .idle
    }
}

/// Joining rule for transcript pieces: English-like segments need a space
/// between them, CJK must not grow spaces mid-sentence. Pure + tested.
enum DictationTranscript {
    /// ASCII marks that end a clause — a following ASCII word wants a space
    /// ("Hello." + "How" → "Hello. How"). Their CJK counterparts (。，) are
    /// full-width and never take one.
    private static let clauseEnders: Set<Unicode.Scalar> = [".", ",", "!", "?", ";", ":", ")"]

    /// Concatenate two transcript pieces, inserting a single space only at an
    /// ASCII word/clause boundary — "hello"+"world" → "hello world",
    /// "wait,"+"go" → "wait, go" — while "你好"+"世界" → "你好世界" and
    /// pieces already separated ("hello "+"world") pass through untouched.
    static func join(_ head: String, _ tail: String) -> String {
        guard !head.isEmpty else { return tail }
        guard !tail.isEmpty else { return head }
        guard let last = head.unicodeScalars.last, let first = tail.unicodeScalars.first,
              last.isASCII, first.isASCII else {
            return head + tail
        }
        let wordlike = CharacterSet.alphanumerics
        guard wordlike.contains(first) else { return head + tail }
        let needsSpace = wordlike.contains(last) || clauseEnders.contains(last)
        return needsSpace ? head + " " + tail : head + tail
    }

    /// The two ways of writing Chinese.
    enum ChineseScript: Sendable {
        case simplified
        case traditional
    }

    /// `text` with its Chinese characters in `script` (ICU's Hant-Hans
    /// transform); everything else — English, punctuation, kana — as it was.
    /// Nil `script` leaves the text alone.
    static func converting(_ text: String, to script: ChineseScript?) -> String {
        guard let script, !text.isEmpty else { return text }
        let transform = StringTransform("Hant-Hans")
        return text.applyingTransform(transform, reverse: script == .traditional) ?? text
    }

    /// A stretch of 2–16 characters said six or more times in a row is a
    /// decoder stuck in a loop, not speech: keep it once. Pure.
    ///
    /// B670: Whisper turned "那如果有smart phone的话其实" into "SK-SK-SK-…" for
    /// the rest of its token budget, temperature fallback and all; a person
    /// saying the same thing six times running ("blah blah blah…") loses
    /// the repeats, which is the cheaper mistake.
    static func collapsingRepeats(_ text: String, minimumRepeats: Int = 6) -> String {
        let chars = Array(text)
        var out: [Character] = []
        out.reserveCapacity(chars.count)
        var i = 0
        scan: while i < chars.count {
            for length in 2 ... 16 where i + length * minimumRepeats <= chars.count {
                let unit = chars[i ..< i + length]
                var end = i + length
                var count = 1
                while end + length <= chars.count, chars[end ..< end + length].elementsEqual(unit) {
                    count += 1
                    end += length
                }
                guard count >= minimumRepeats else { continue }
                out.append(contentsOf: unit)
                i = end
                continue scan
            }
            out.append(chars[i])
            i += 1
        }
        return String(out)
    }
}
