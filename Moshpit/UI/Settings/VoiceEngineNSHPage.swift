import SwiftUI

/// Settings › Voice Input › Recognition drawn by NSH
/// (`ui/src/voice_engine.rs`): the engine in use and whether Whisper still
/// lacks a model come from the host (``VoiceEngineModel``), a pick goes back
/// to it, and Download a model pushes the SwiftUI model page as the SwiftUI
/// page's link does.
struct VoiceEngineNSHPage: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(AppSettings.self) private var settings
    @State private var model = VoiceEngineModel()
    @State private var failed = false
    @State private var showModels = false

    var body: some View {
        if failed {
            NSHPageFailed { failed = false }
        } else {
            NSHPage(
                screen: .voiceEngine,
                attach: { model.attach($0, settings: settings) },
                onMessage: { message in
                    switch message["ev"] as? String {
                    case "back":
                        dismiss()
                    case "select":
                        if let engine = (message["engine"] as? String).flatMap(VoiceEngineKind.init(rawValue:)) {
                            model.select(engine, settings: settings)
                        }
                    case "models":
                        showModels = true
                    default:
                        break
                    }
                },
                onFailure: { failed = true })
                .nshPage()
                // The title the model page's back button shows.
                .navigationTitle("Recognition")
                // Again on the way back from the model page, counted off the
                // main thread so directory enumeration never stalls navigation.
                .onAppear { model.refreshAsync(settings: settings) }
                .navigationDestination(isPresented: $showModels) { WhisperModelNSHPage() }
        }
    }
}

/// What the NSH Recognition page shows, owned by the host so a surface made
/// again starts from it (``NSHPage``'s third rule), and the message that
/// carries it (`{"op": "engine", …}`, `ui/src/voice_engine.rs`'s `Message`).
@MainActor
final class VoiceEngineModel {
    /// How many Whisper models are on the device, counted off the main thread
    /// when the page appears (nil: not yet scanned).
    private(set) var installedCount: Int?
    private weak var surface: NSHSurface?
    private var scanTask: Task<Void, Never>?
    /// Counts the installed models off the main actor: the store's catalog, or a test's.
    var countInstalled: @Sendable () -> Int = { WhisperModelStore.catalog().filter(\.isInstalled).count }

    /// `surface` shows the engine from now on, starting with the current
    /// state and kicking off an async model-directory scan if not yet counted.
    func attach(_ surface: NSHSurface, settings: AppSettings) {
        self.surface = surface
        post(settings)
        if installedCount == nil {
            refreshAsync(settings: settings)
        }
    }

    /// Synchronous refresh kept for tests; UI appearance uses ``refreshAsync(settings:)``.
    func refresh(settings: AppSettings) {
        installedCount = countInstalled()
        post(settings)
    }

    /// Scans installed Whisper models off the main thread, then updates the page.
    func refreshAsync(settings: AppSettings) {
        scanTask?.cancel()
        let count = countInstalled
        scanTask = Task { [weak self] in
            let found = await Task.detached(priority: .userInitiated) {
                count()
            }.value
            guard !Task.isCancelled, let self else { return }
            self.installedCount = found
            self.post(settings)
        }
    }

    /// The user picked `engine`. Whisper starts on auto-detect: naming the
    /// user's own language for them (as this did until B670) made mixed
    /// Chinese–English speech worse, and pure English sentences came out
    /// translated or not at all.
    func select(_ engine: VoiceEngineKind, settings: AppSettings) {
        guard settings.voiceEngine != engine else { return }
        settings.voiceEngine = engine
        post(settings)
    }

    private func post(_ settings: AppSettings) {
        // While the async directory scan hasn't finished yet, avoid flashing a
        // false "Download a model first" banner.
        let count = installedCount ?? 1
        surface?.post(Self.message(engine: settings.voiceEngine, installedModels: count))
    }

    /// The screen's message: the engine in use, and whether Whisper needs a
    /// model downloaded first (the SwiftUI page's SETUP group).
    nonisolated static func message(engine: VoiceEngineKind, installedModels: Int) -> [String: Any] {
        [
            "op": "engine",
            "engine": engine.rawValue,
            "needsModel": engine == .whisper && installedModels == 0,
        ]
    }
}
