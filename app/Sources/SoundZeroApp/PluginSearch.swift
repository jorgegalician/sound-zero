import SwiftUI

/// ⌘K plug-in search, inline in the open chain: type, ↑/↓ to move, Return to insert, Esc to close.
struct PluginSearch: View {
    let store: SoundZeroStore
    let targetName: String
    let onPick: (PluginCatalogItem) -> Void
    let onClose: () -> Void

    @State private var query = ""
    @State private var highlighted = 0
    /// Set once a result is picked with the arrows (see `PluginSearchPolicy.pickOnReturn`).
    @State private var chose = false
    @FocusState private var focused: Bool
    private static let maxResults = 7

    var body: some View {
        let results = Array(store.pluginCatalog.prefix(Self.maxResults))
        VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: 8) {
                TextField("Search plug-ins", text: $query)
                    .textFieldStyle(.plain)
                    .font(SZFont.ui(13))
                    .foregroundStyle(Palette.tx)
                    .focused($focused)
                    .onChange(of: query) { _, q in
                        highlighted = 0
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
                    .accessibilityLabel("Search plug-ins to add to \(targetName)")
                Text("into \(targetName)")
                    .font(SZFont.ui(11))
                    .foregroundStyle(Palette.dim)
                    .lineLimit(1)
            }
            .padding(.horizontal, 8)
            .frame(height: 30)
            .background(RoundedRectangle(cornerRadius: 7).fill(Palette.well))
            .padding(.bottom, 4)

            if results.isEmpty {
                Text(query.isEmpty ? "Loading plug-ins…" : "No plug-ins match “\(query)”")
                    .font(SZFont.ui(12))
                    .foregroundStyle(Palette.mut)
                    .padding(.horizontal, 8)
                    .frame(height: 28)
            }
            ForEach(Array(results.enumerated()), id: \.element.id) { i, item in
                Button { onPick(item) } label: {
                    HStack(spacing: 6) {
                        Text(item.name).foregroundStyle(Palette.tx).lineLimit(1)
                        Text(item.vendor).foregroundStyle(Palette.mut).lineLimit(1)
                        Spacer(minLength: 8)
                        Text(item.format == "AudioUnit" ? "AU" : "VST3")
                            .font(SZFont.ui(10.5))
                            .foregroundStyle(i == highlighted ? Palette.tx2 : Palette.dim)
                    }
                    .font(SZFont.ui(13))
                    .padding(.horizontal, 8)
                    .frame(height: 28)
                    .background(RoundedRectangle(cornerRadius: 6).fill(i == highlighted ? Palette.accs : .clear))
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .onHover { if $0 { highlighted = i } }
            }
        }
        .padding(8)
        .background(RoundedRectangle(cornerRadius: 10).fill(Palette.panel))
        .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(Palette.line, lineWidth: 1))
        .onAppear { focused = true }
    }
}
