import SwiftUI

/// System audio row (always last in Rack) with independent app disclosure.
struct AppsRow: View {
    let store: SoundZeroStore
    let ui: PanelState
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let system = store.state?.inputs.first(where: { $0.id == "system" })
        let summary = summaryText
        VStack(spacing: 0) {
            HStack(spacing: 15) {
                StereoMeter(
                    nodeId: "system",
                    dimmed: store.globalBypass || (system?.isBypassed ?? false),
                    label: "System",
                    feed: store.meters
                )
                .frame(width: RowMetrics.meterWidth, height: 32)

                Button(action: toggleApps) {
                    HStack(spacing: 14) {
                        Text("System")
                            .font(SZFont.ui(14, .semibold))
                            .foregroundStyle(Palette.tx)
                        Text(summary)
                            .font(SZFont.ui(12))
                            .foregroundStyle(Palette.mut)
                            .lineLimit(1)
                            .truncationMode(.tail)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(.trailing, 100)
                        Group {
                            if ui.appsExpanded {
                                ChevronDownGlyph()
                                    .stroke(style: StrokeStyle(lineWidth: 1.7, lineCap: .round, lineJoin: .round))
                            } else {
                                ChevronRightGlyph()
                                    .stroke(style: StrokeStyle(lineWidth: 1.7, lineCap: .round, lineJoin: .round))
                            }
                        }
                        .frame(width: 14, height: 14)
                        .foregroundStyle(Palette.mut)
                        .padding(.trailing, 5)
                    }
                    .frame(maxWidth: .infinity, minHeight: 34)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(ui.appsExpanded ? "Collapse System apps" : "Expand System apps")
                .accessibilityValue(summary)
                .accessibilityIdentifier(AccessibilityID.rackSystemToggle)
                .overlay(alignment: .trailing) {
                    Button {
                        ui.searchNodeId = nil
                        ui.appsExpanded = true
                        ui.appPickerOpen.toggle()
                    } label: {
                        HStack(spacing: 5) {
                            Image(systemName: "plus")
                            Text("Add app…")
                        }
                    }
                    .buttonStyle(GhostButtonStyle(height: 28, horizontalPadding: 10))
                    .accessibilityLabel("Add app to favorites")
                    .accessibilityIdentifier(AccessibilityID.rackAddApp)
                    .padding(.trailing, 34)
                }
            }
            .padding(.leading, 20)
            .padding(.trailing, 15)
            .padding(.vertical, 10)
            .frame(minHeight: 54)
            .modifier(RackRowSurface(open: false, toggle: toggleApps))
            .overlay(alignment: .top) { Hairline(color: Color(hex: 0x343434)) }

            if ui.appsExpanded {
                VStack(spacing: 2) {
                    if ui.appPickerOpen {
                        FavoriteAppPicker(store: store, ui: ui)
                            .padding(.vertical, 4)
                            .id(AccessibilityID.appSearch)
                    }
                    if store.apps.isEmpty && !ui.appPickerOpen {
                        Text("Apps playing audio or starred appear here.")
                            .font(SZFont.ui(12))
                            .foregroundStyle(Palette.mut)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(.vertical, 6)
                    } else {
                        ForEach(store.apps) { app in
                            AppLine(store: store, app: app)
                        }
                    }
                }
                .padding(.top, 6)
                .padding(.bottom, 8)
                .padding(.leading, 45)
                .padding(.trailing, 21)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Palette.appsBg)
                .overlay(alignment: .top) { Hairline(color: Color(hex: 0x2C2C2C)) }
            }
        }
    }

    private func toggleApps() {
        withAnimation(reduceMotion ? nil : .easeOut(duration: 0.16)) {
            ui.appsExpanded.toggle()
            ui.appPickerOpen = false
        }
    }

    private var summaryText: String {
        if store.apps.isEmpty { return "No active apps" }
        if ui.appsExpanded {
            return store.apps.count == 1 ? "1 app" : "\(store.apps.count) apps"
        }
        return store.apps.map(\.name).joined(separator: ", ")
    }
}

private struct AppLine: View {
    let store: SoundZeroStore
    let app: AppRowModel

    var body: some View {
        HStack(spacing: 12) {
            StereoMeter(
                nodeId: MeterFeed.appKey(app.id),
                dimmed: store.globalBypass,
                label: app.name,
                feed: store.meters
            )
            .frame(width: 8, height: 20)

            Image(nsImage: AppIcons.icon(for: app.bundlePath))
                .resizable()
                .frame(width: 16, height: 16)
                .opacity(app.playing ? 1 : 0.45)
                .help(app.playing ? "Playing" : "Silent")
                .accessibilityHidden(true)

            Text(app.name)
                .font(SZFont.ui(13, .medium))
                .foregroundStyle(app.playing ? Palette.tx : Palette.mut)
                .lineLimit(1)
                .truncationMode(.tail)
                .frame(maxWidth: .infinity, alignment: .leading)

            MuteButton(
                name: app.name,
                muted: app.muted,
                accessibilityId: AccessibilityID.appMute(app.id),
                onToggle: { store.setAppMuted(appId: app.id, muted: $0) }
            )

            VolumeSlider(
                value: app.volume,
                disabledHelp: "",
                label: "\(app.name) volume",
                sliderWidth: 186,
                readoutWidth: 36,
                accessibilityId: AccessibilityID.appSlider(app.id),
                muted: app.muted,
                onChange: { store.setAppVolume(appId: app.id, volume: $0) }
            )

            StarButton(
                on: app.favorite,
                help: app.favorite ? "Remove \(app.name) from favorites" : "Always show \(app.name)",
                label: "Always show \(app.name)",
                accessibilityId: AccessibilityID.appStar(app.id)
            ) {
                store.setAppFavorite(appId: app.id, favorite: !app.favorite)
            }
        }
        .frame(minHeight: 36)
        .accessibilityElement(children: .contain)
    }
}

@MainActor
enum AppIcons {
    private static var cache: [String: NSImage] = [:]

    static func icon(for bundlePath: String?) -> NSImage {
        let key = bundlePath ?? ""
        if let hit = cache[key] { return hit }
        let image = bundlePath.map { NSWorkspace.shared.icon(forFile: $0) }
            ?? NSWorkspace.shared.icon(for: .unixExecutable)
        cache[key] = image
        return image
    }
}
