import SwiftUI

/// "Jump hosts (N)" on Home: the connections that are jump hosts only
/// (they aren't listed on Home, but every Connect via offers them). A tap
/// edits one in the normal form; a swipe deletes it, after the same
/// confirmation as Home's, which names the connections that go through it.
struct JumpHostsSheet<Form: View>: View {
    @Environment(\.dismiss) private var dismiss
    let store: ConnectionStore
    let form: (ServerConnection) -> Form
    let delete: (ServerConnection) -> Void

    @State private var editing: ServerConnection?

    private var jumpHosts: [ServerConnection] {
        store.connections.filter { $0.jumpHostOnly == true }
    }

    var body: some View {
        NavigationStack {
            List {
                ForEach(jumpHosts) { host in
                    Button { editing = host } label: {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(host.displayName).foregroundStyle(.primary)
                            Text(verbatim: "\(host.username)@\(host.host)")
                                .font(.footnote.monospaced()).foregroundStyle(.secondary)
                        }
                        .frame(minHeight: 44, alignment: .leading)
                    }
                    .swipeActions {
                        Button("Delete", role: .destructive) {
                            NSHConfirmation.present(
                                title: String(localized: "Delete \(host.displayName)?"),
                                message: ConnectionDeleteWords.message(for: host, in: store.connections),
                                context: "\(host.username)@\(host.host)",
                                symbol: "trash.fill",
                                actions: [.init(title: String(localized: "Delete"), symbol: "trash.fill", destructive: true) {
                                    delete(host)
                                }],
                                from: nil, over: nil,
                                cancel: {})
                        }
                    }
                }
            }
            .overlay { if jumpHosts.isEmpty { Color.clear.onAppear { dismiss() } } }
            .navigationTitle(Text("Jump hosts (\(jumpHosts.count))"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
            }
            .appSheet(item: $editing) { form($0) }
        }
    }
}
