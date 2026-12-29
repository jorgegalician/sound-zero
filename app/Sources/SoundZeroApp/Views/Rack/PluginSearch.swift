import SwiftUI

struct PluginSearch: View {
    let store: SoundZeroStore
    let ownerId: String
    let targetName: String
    let onPick: (PluginCatalogItem) -> Void
    let onClose: () -> Void

    @State private var query = ""
    @State private var highlighted = 0
    @State private var chose = false
    @FocusState private var focused: Bool
    private static let maxResults = 7

    var body: some View {
        let results = Array(store.pluginCatalog.prefix(Self.maxResults))
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 8) {
                TextField(
                    "",
                    text: $query,
                    prompt: Text("Search by name or vendor").foregroundStyle(Palette.dim)
                )
                    .textFieldStyle(.plain)
                    .font(SZFont.ui(12))
                    .foregroundStyle(Palette.tx)
                    .focused($focused)
                    .padding(.horizontal, 8)
                    .frame(height: 30)
                    .background(RoundedRectangle(cornerRadius: 6).fill(Palette.ctl))
                    .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(Palette.ctlBorder, lineWidth: 1))
                    .onChange(of: query) { _, q in
                        highlighted = 0
                        chose = false
                        store.searchPlugins(filter: q)
                    }
                    .onKeyPress(.downArrow) {
                        highlighted = min(highlighted + 1, max(results.count - 1, 0))
                        chose = true
                        return .handled
                    }
                    .onKeyPress(.upArrow) {
                        highlighted = max(highlighted - 1, 0)
                        chose = true
                        return .handled
                    }
                    .onSubmit {
                        if let i = PluginSearchPolicy.pickOnReturn(
                            query: query, usedArrows: chose,
                            highlighted: highlighted, resultCount: results.count
                        ) {
                            onPick(results[i])
                        }
                    }
                    .onExitCommand(perform: onClose)
                    .accessibilityLabel("Search plug-ins for \(targetName)")
                    .accessibilityIdentifier(AccessibilityID.chainSearch(ownerId))

                Button("Cancel", action: onClose)
                    .buttonStyle(GhostButtonStyle(height: 30))
            }

            if results.isEmpty {
                Text(PluginSearchPolicy.emptyMessage(
                    loading: store.pluginCatalogLoading, installedCount: store.installedPluginCount
                ))
                    .font(SZFont.ui(12))
                    .foregroundStyle(Palette.mut)
                    .padding(.vertical, 4)
            } else {
                VStack(spacing: 2) {
                    ForEach(Array(results.enumerated()), id: \.element.id) { i, item in
                        Button { onPick(item) } label: {
                            HStack(spacing: 8) {
                                Text(item.name)
                                    .font(SZFont.ui(12.5, .medium))
                                    .foregroundStyle(Palette.tx)
                                    .lineLimit(1)
                                Spacer(minLength: 8)
                                Text("\(item.vendor) · \(item.format == "AudioUnit" ? "AU" : "VST3")")
                                    .font(SZFont.ui(11.5))
                                    .foregroundStyle(Palette.mut)
                                    .lineLimit(1)
                            }
                            .padding(.leading, 8)
                            .padding(.trailing, 36)
                            .frame(height: 28)
                            .background(
                                RoundedRectangle(cornerRadius: 5)
                                    .fill(i == highlighted ? Color(hex: 0x353535) : .clear)
                            )
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .onHover { if $0 { highlighted = i } }
                        .overlay(alignment: .trailing) {
                            let on = store.isPluginFavorite(item.id)
                            StarButton(
                                on: on,
                                help: on ? "Remove \(item.name) from favorites" : "List \(item.name) first",
                                label: "Favorite \(item.name)",
                                accessibilityId: AccessibilityID.pluginStar(item.id)
                            ) {
                                store.setPluginFavorite(item.id, favorite: !on)
                            }
                            .padding(.trailing, 4)
                        }
                    }
                }
            }
        }
        .padding(.vertical, 4)
        .onAppear { focused = true }
    }
}
