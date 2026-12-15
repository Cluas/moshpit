import SwiftUI
import UIKit

/// Settings › Accent drawn by NSH (`ui/src/accent.rs`): the built-in and the
/// user's own accents, from the host (``AccentModel``). A pick applies at
/// once (since B293 the root view keeps its navigation stack across accent
/// changes); New and a custom accent's edit button open the editor sheet
/// (``AccentEditorNSHPage``); a custom accent's row uses the shared
/// ``NSHContextMenus`` interaction; Delete asks with the system alert.
struct AccentNSHPage: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(AppSettings.self) private var settings
    @Environment(AppThemeStore.self) private var store
    @State private var model = AccentModel()
    @State private var menus = NSHContextMenus()
    @State private var failed = false
    @State private var editing: AppTheme?

    var body: some View {
        if failed {
            NSHPageFailed { failed = false }
        } else {
            NSHPage(
                screen: .accent,
                params: ["back": String(localized: "Appearance")],
                attach: { surface in
                    model.attach(surface, settings: settings, store: store)
                    menus.install(on: surface)
                    installMenus()
                    #if DEBUG
                    seedCapture()
                    #endif
                },
                onEvent: { if case .accent(let event) = $0 { handle(event) } },
                onFailure: { failed = true })
                .nshPage()
                // The title the next page's back button would show.
                .navigationTitle("Accent")
                .onChange(of: store.customThemes) { _, _ in
                    installMenus()
                }
                .appSheet(item: $editing) { theme in
                    AccentEditorNSHPage(theme: theme) { saved in
                        // Persisted at once (the user pressed Save), picked
                        // like any other accent.
                        store.save(saved)
                        model.pick(saved.id, settings: settings, store: store)
                        installMenus()
                    }
                }
        }
    }

    /// Long-press menus for custom accents, wired through the shared
    /// ``NSHContextMenus`` coordinator.
    private func installMenus() {
        var parts: [String: () -> [UIMenuElement]] = [:]
        for theme in store.customThemes {
            let id = theme.id
            parts[AccentRowMenus.cellID(id)] = {
                guard let theme = store.customThemes.first(where: { $0.id == id }) else { return [] }
                return [
                    UIAction(title: String(localized: "Edit"), image: UIImage(systemName: "slider.horizontal.3")) { _ in
                        editing = theme
                    },
                    UIAction(title: String(localized: "Delete"), image: UIImage(systemName: "trash"),
                             attributes: .destructive) { _ in
                        model.confirmDelete(id, settings: settings, store: store)
                    },
                ]
            }
        }
        menus.menus = parts
        menus.cornerRadius = Dictionary(uniqueKeysWithValues: parts.keys.map { ($0, 10) })
    }

    /// What the screen tells the host.
    private func handle(_ event: AccentEvent) {
        switch event {
        case .back:
            dismiss()
        case .select(let id):
            model.select(id, settings: settings, store: store)
        case .add:
            editing = store.makeDraft(basedOn: AppThemeCatalog.theme(for: settings.appThemeId))
        case .delete(let id):
            if let theme = store.customThemes.first(where: { $0.id == id }) {
                model.remove(theme, settings: settings, store: store)
            } else {
                model.cancelDelete(settings: settings, store: store)
            }
        case .cancelDelete:
            model.cancelDelete(settings: settings, store: store)
        }
    }

    #if DEBUG
    /// A capture run's editor or delete card, over the first custom accent.
    private func seedCapture() {
        if CaptureScreen.deleteRequested == false, let first = store.customThemes.first {
            model.confirmDelete(first.id, settings: settings, store: store)
        }
        if CaptureScreen.editorRequested == false {
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) {
                editing = store.customThemes.first
                    ?? store.makeDraft(basedOn: AppThemeCatalog.theme(for: settings.appThemeId))
            }
        }
    }
    #endif
}

/// What the NSH Accent page shows, owned by the host so a surface made again
/// starts from it (``NSHPage``'s third rule), and the state that carries it
/// (``AccentPageState``, the screen's own through the page bridge).
@MainActor
final class AccentModel {
    /// The custom accent the delete card asks about, while it shows.
    private(set) var deleting: String?
    private weak var surface: NSHSurface?

    /// The accent in effect (a stored id can outlive its theme, so it resolves
    /// to Signal Room, matching `AppThemeCatalog.theme(for:)`).
    func selectedID(_ settings: AppSettings, store: AppThemeStore) -> String {
        let id = settings.appThemeId
        let known = AppThemeCatalog.builtIns.contains { $0.id == id } || store.customThemes.contains { $0.id == id }
        return known ? id : AppThemeCatalog.signalRoom.id
    }

    /// `surface` shows the accents from now on, starting with the current
    /// state.
    func attach(_ surface: NSHSurface, settings: AppSettings, store: AppThemeStore) {
        self.surface = surface
        post(settings: settings, store: store)
    }

    /// The user picked accent `id`.
    func select(_ id: String, settings: AppSettings, store: AppThemeStore) {
        guard id != selectedID(settings, store: store) else { return }
        pick(id, settings: settings, store: store)
    }

    /// Accent `id` is applied immediately so the user sees the new accent live
    /// without leaving the gallery.
    func pick(_ id: String, settings: AppSettings, store: AppThemeStore) {
        if settings.appThemeId != id {
            withAnimation(.easeInOut(duration: 0.28)) {
                settings.appThemeId = id
            }
        }
        post(settings: settings, store: store)
    }

    /// Delete was picked in custom accent `id`'s menu: the card asks.
    func confirmDelete(_ id: String, settings: AppSettings, store: AppThemeStore) {
        deleting = id
        post(settings: settings, store: store)
    }

    /// The card's Cancel.
    func cancelDelete(settings: AppSettings, store: AppThemeStore) {
        guard deleting != nil else { return }
        deleting = nil
        post(settings: settings, store: store)
    }

    /// Deletes custom accent `theme` (the card's Delete); one that was
    /// in effect gives way to Signal Room.
    func remove(_ theme: AppTheme, settings: AppSettings, store: AppThemeStore) {
        deleting = nil
        let wasSelected = selectedID(settings, store: store) == theme.id
        store.delete(id: theme.id)
        if wasSelected {
            settings.appThemeId = AppThemeCatalog.signalRoom.id
        }
        post(settings: settings, store: store)
    }

    private func post(settings: AppSettings, store: AppThemeStore) {
        surface?.post(.accent(state: Self.state(
            builtIns: AppThemeCatalog.builtIns, custom: store.customThemes,
            selected: selectedID(settings, store: store), deleting: deleting)))
    }

    /// What the page shows: the built-in accents, the user's own (newest
    /// last), the one to tick, and the one the delete card asks about.
    nonisolated static func state(builtIns: [AppTheme], custom: [AppTheme], selected: String,
                                  deleting: String? = nil) -> AccentPageState {
        AccentPageState(builtIn: builtIns.map(accent), custom: custom.map(accent),
                        selected: selected, deleting: deleting)
    }

    /// One accent as the screen takes it: its name and the two colors its
    /// row's swatch shows.
    nonisolated static func accent(_ theme: AppTheme) -> AccentEntry {
        AccentEntry(id: theme.id, name: theme.name, accentHex: "#" + theme.accentHex,
                    screenBgHex: NSHScreenParams.hex(theme.screenBG))
    }
}

/// Shared accessibility-identifier lookup helpers kept for callers such as
/// ``NSHContextMenus`` and ``SSHKeysNSHPage``; Accent rows themselves now use
/// ``NSHContextMenus`` directly.
@MainActor
enum AccentRowMenus {
    /// The accessibility identifier of accent `id`'s cell on the NSH screen.
    nonisolated static func cellID(_ id: String) -> String { "accent-cell-\(id)" }

    /// The view under `root` with accessibility identifier `id`.
    static func view(identified id: String, in root: UIView) -> UIView? {
        if root.accessibilityIdentifier == id { return root }
        for child in root.subviews {
            if let hit = view(identified: id, in: child) { return hit }
        }
        return nil
    }
}
