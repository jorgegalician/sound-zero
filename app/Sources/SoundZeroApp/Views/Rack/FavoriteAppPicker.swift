import SwiftUI

struct FavoriteAppPicker: View {
    let store: SoundZeroStore
    let ui: PanelState
    @State private var catalog: [InstalledApp]?
    @State private var query = ""
    @State private var highlighted: String?
    @State private var hovered: String?
    @FocusState private var focused: Bool

    var body: some View {
        let results = InstalledApp.matches(catalog ?? [], query: query, excluding: store.apps)
        let index = results.firstIndex { $0.id == highlighted }
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                Image(systemName: "magnifyingglass")
                TextField("Search installed apps…", text: $query)
                    .textFieldStyle(.plain)
                    .foregroundStyle(Palette.tx)
                    .focused($focused)
                    .onChange(of: query) { highlighted = nil }
                    .onKeyPress(.downArrow) {
                        highlighted = results.dropFirst((index ?? -1) + 1).first?.id ?? results.last?.id
                        return .handled
                    }
                    .onKeyPress(.upArrow) {
                        highlighted = results.dropFirst(max(0, (index ?? 0) - 1)).first?.id
                        return .handled
                    }
                    .onSubmit {
                        if let index { add(results[index]) }
                        else if !query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty, let first = results.first { add(first) }
                    }
                    .onExitCommand { ui.appPickerOpen = false }
                    .accessibilityIdentifier(AccessibilityID.appSearch)
                Button { ui.appPickerOpen = false } label: {
                    Image(systemName: "xmark").frame(width: 22, height: 22)
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Close app search")
            }
            .padding(.horizontal, 8)
            .frame(height: 32)
            .background(Palette.panel, in: RoundedRectangle(cornerRadius: 6))
            .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(Palette.ctlBorder))
            Text("Choose an app to keep its volume control here, even when silent.")
                .padding(.horizontal, 8)
            if results.isEmpty {
                Text(catalog == nil ? "Finding apps…" : "No matching apps to add")
                    .padding(8)
                    .frame(height: 102, alignment: .top)
            } else {
                ScrollViewReader { reader in
                    ScrollView {
                        LazyVStack(spacing: 0) {
                            ForEach(results) { app in
                                Button { add(app) } label: {
                                    HStack(spacing: 10) {
                                        Image(nsImage: AppIcons.icon(for: app.path))
                                            .resizable().frame(width: 16, height: 16)
                                        Text(app.name).font(SZFont.ui(13, .medium))
                                            .foregroundStyle(Palette.tx).lineLimit(1)
                                        Spacer()
                                        Label("Add to favorites", systemImage: "star")
                                    }
                                    .padding(.horizontal, 8)
                                    .frame(height: 34)
                                    .contentShape(Rectangle())
                                    .background((hovered ?? highlighted) == app.id ? Palette.ctlBorder : .clear,
                                                in: RoundedRectangle(cornerRadius: 5))
                                }
                                .buttonStyle(.plain)
                                .help(app.path)
                                .onHover { inside in hovered = inside ? app.id : nil }
                                .accessibilityIdentifier(AccessibilityID.appCandidate(app.id))
                            }
                        }
                    }
                    .onChange(of: highlighted) { _, id in
                        if let id { hovered = nil; reader.scrollTo(id) }
                    }
                    .onChange(of: query) {
                        if let first = results.first { reader.scrollTo(first.id, anchor: .top) }
                    }
                }
                .frame(height: CGFloat(min(results.count, 3)) * 34)
            }
        }
        .font(SZFont.ui(12))
        .foregroundStyle(Palette.mut)
        .padding(9)
        .background(Palette.ctl, in: RoundedRectangle(cornerRadius: 9))
        .overlay(RoundedRectangle(cornerRadius: 9).strokeBorder(Palette.ctlBorder))
        .task {
            focused = true
            catalog = await InstalledApp.discover()
        }
    }

    private func add(_ app: InstalledApp) {
        store.setAppFavorite(appId: app.id, favorite: true)
        ui.appPickerOpen = false
    }
}
