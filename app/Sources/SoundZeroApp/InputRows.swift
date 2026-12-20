import SwiftUI

/// Hardware input rows in Rack (hidden when the active device has < 2 input channels).
struct InputRows: View {
    let store: SoundZeroStore
    let ui: PanelState

    private static let maxInputs = 4

    var body: some View {
        if let device = store.activeDevice, device.input_channels >= 2 {
            let inputs = store.hardwareInputs
            if inputs.isEmpty {
                HStack {
                    Text("No hardware inputs")
                        .font(SZFont.ui(12))
                        .foregroundStyle(Palette.mut)
                    Spacer()
                    addButton(device)
                }
                .padding(.vertical, 10)
                .padding(.leading, 20)
                .padding(.trailing, 50)
                .frame(minHeight: 48)
                .background(Palette.panel)
            } else {
                ForEach(Array(inputs.enumerated()), id: \.element.id) { index, input in
                    row(input, device: device, first: index == 0)
                }
            }
        }
    }

    private func row(_ input: InputNodeModel, device: DeviceModel, first: Bool) -> some View {
        let left = input.hardwareChannels ?? 0
        let chainSummary: String? = input.chain.isEmpty
            ? nil
            : input.chain.map(\.display_name).joined(separator: " → ")
        return RackRowShell(
            id: input.id,
            store: store,
            ui: ui,
            meterNodeId: input.id,
            meterDimmed: store.globalBypass || input.isBypassed,
            name: input.name,
            subtitle: chainSummary,
            selectOutputOnOpen: false,
            topDivider: !first,
            control: {
                VolumeSlider(
                    value: nil,
                    disabledHelp: "Set \(input.name) gain on \(device.name)",
                    label: "\(input.name) gain",
                    onChange: { _ in }
                )
            },
            selector: { pairMenu(input, current: left, device: device) },
            add: {
                if first {
                    addButton(device)
                } else {
                    Color.clear.frame(width: RowMetrics.actionWidth, height: 1)
                }
            },
            drawer: {
                TrayRow(alignment: .top) {
                    ChainLabelColumn(
                        ownerId: input.id,
                        nodeName: input.name,
                        hasSlots: !input.chain.isEmpty,
                        bypassed: input.isBypassed
                    ) {
                        store.setChainBypass(.input(input.id), bypassed: !input.isBypassed)
                    }
                } content: {
                    ChainWell(
                        store: store,
                        ui: ui,
                        node: WellNode(
                            ref: .input(input.id),
                            name: input.name,
                            chain: input.chain,
                            bypassed: input.isBypassed
                        ),
                        removeTitle: "Remove input",
                        onRemove: {
                            ui.openNodeId = nil
                            if ui.selectedSourceId == input.id { ui.selectedSourceId = "system" }
                            store.removeInput(id: input.id)
                        }
                    )
                }
            }
        )
    }

    private var usedLefts: [UInt16] { store.hardwareInputs.compactMap(\.hardwareChannels) }

    private func freePairs(_ device: DeviceModel, except: UInt16? = nil) -> [UInt16] {
        let count = min(Int(device.input_channels / 2), 16)
        return (0..<count).map { UInt16($0 * 2) }
            .filter { $0 == except || !usedLefts.contains($0) }
    }

    private func addButton(_ device: DeviceModel) -> some View {
        let free = freePairs(device).first
        let full = store.hardwareInputs.count >= Self.maxInputs
        let help = full
            ? "Sound Zero handles up to \(Self.maxInputs) inputs"
            : free == nil ? "No free input pair" : "Add input"
        return Button {
            guard let left = free, !full else { return }
            let label = device.inputPairLabel(leftChannel: left)
            if let newId = store.addHardwareInput(leftChannel: left, name: label) {
                ui.openNodeId = newId
            }
        } label: {
            Text("+").font(SZFont.ui(16, .regular)).foregroundStyle(Color.white)
        }
        .buttonStyle(SquareButtonStyle(size: 28, radius: 6, bordered: true, fill: Palette.slot))
        .disabled(free == nil || full)
        .help(help)
        .accessibilityLabel("Add input")
        .accessibilityIdentifier(AccessibilityID.rackAddInput)
    }

    private func pairMenu(_ input: InputNodeModel, current: UInt16, device: DeviceModel) -> some View {
        let label = "In \(current + 1)/\(current + 2)"
        return Menu {
            ForEach(freePairs(device, except: current), id: \.self) { left in
                Toggle(device.inputPairLabel(leftChannel: left), isOn: Binding(
                    get: { left == current },
                    set: { _ in store.setInputChannels(inputId: input.id, leftChannel: left) }
                ))
            }
        } label: {
            DropdownLabel(text: label)
        }
        .plainMenu()
        .accessibilityLabel("\(input.name) channel pair: \(label)")
        .accessibilityIdentifier(AccessibilityID.rackPair(input.id))
    }
}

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

                Button {
                    withAnimation(reduceMotion ? nil : .easeOut(duration: 0.16)) {
                        ui.appsExpanded.toggle()
                        ui.appPickerOpen = false
                    }
                } label: {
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
            .background(Palette.panel)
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

    private var summaryText: String {
        if store.apps.isEmpty { return "No active apps" }
        if ui.appsExpanded {
            return store.apps.count == 1 ? "1 app" : "\(store.apps.count) apps"
        }
        return store.apps.map(\.name).joined(separator: ", ")
    }
}

/// App row: vertical mini meter · real app icon · name · horizontal slider · star.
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

            Button {
                store.setAppMuted(appId: app.id, muted: !app.muted)
            } label: {
                Image(systemName: app.muted ? "speaker.slash.fill" : "speaker.wave.2.fill")
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(app.muted ? Palette.red : Color(hex: 0x999999))
                    .frame(width: 24, height: 24)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help(app.muted ? "Unmute \(app.name)" : "Mute \(app.name)")
            .accessibilityLabel("Mute \(app.name)")
            .accessibilityAddTraits(.isToggle)
            .accessibilityValue(app.muted ? "On" : "Off")
            .accessibilityIdentifier(AccessibilityID.appMute(app.id))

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

            Button {
                store.setAppFavorite(appId: app.id, favorite: !app.favorite)
            } label: {
                StarGlyph()
                    .fill(app.favorite ? Color.white : .clear)
                    .overlay(
                        StarGlyph().stroke(app.favorite ? Color.white : Color(hex: 0x999999), lineWidth: 1.3)
                    )
                    .frame(width: 15, height: 15)
                    .frame(width: 24, height: 24)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help(app.favorite ? "Remove \(app.name) from favorites" : "Always show \(app.name)")
            .accessibilityLabel("Always show \(app.name)")
            .accessibilityAddTraits(.isToggle)
            .accessibilityValue(app.favorite ? "On" : "Off")
            .accessibilityIdentifier(AccessibilityID.appStar(app.id))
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

struct StarGlyph: Shape {
    func path(in r: CGRect) -> Path {
        let pts: [(CGFloat, CGFloat)] = [
            (8, 1.8), (9.9, 5.7), (14.2, 6.3), (11.1, 9.3), (11.8, 13.6),
            (8, 11.6), (4.2, 13.6), (4.9, 9.3), (1.8, 6.3), (6.1, 5.7),
        ]
        var p = Path()
        for (i, (x, y)) in pts.enumerated() {
            let pt = CGPoint(x: r.minX + x / 16 * r.width, y: r.minY + y / 16 * r.height)
            if i == 0 { p.move(to: pt) } else { p.addLine(to: pt) }
        }
        p.closeSubpath()
        return p
    }
}
