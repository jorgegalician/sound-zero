import SwiftUI

/// Hardware inputs of the active interface, each with its own plug-in chain. The first row's +
/// adds the next free pair (up to the engine's four); with none, an "INPUT · None" row offers +.
struct InputRows: View {
    let store: SoundZeroStore
    let ui: PanelState

    /// `MAX_HARDWARE_INPUTS` in `sz-model`.
    private static var maxInputs: Int { 4 }

    var body: some View {
        let device = store.activeDevice
        let inputs = store.hardwareInputs
        if let device, device.input_channels >= 2 {
            if inputs.isEmpty {
                RowShell(
                    id: "input-none", ui: ui, meter: nil, kind: "INPUT", name: "None",
                    nameColor: Palette.mut, expandable: false,
                    control: { EmptyView() },
                    device: { EmptyView() },
                    add: { addButton(device) },
                    well: { EmptyView() }
                )
            } else {
                ForEach(Array(inputs.enumerated()), id: \.element.id) { index, input in
                    row(input, device: device, first: index == 0)
                }
            }
        }
    }

    private func row(_ input: InputNodeModel, device: DeviceModel, first: Bool) -> some View {
        let left = input.hardwareChannels ?? 0
        return RowShell(
            id: input.id, ui: ui,
            meter: (input.id, store.globalBypass || input.isBypassed),
            kind: "INPUT", name: input.name,
            control: {
                VolumeSlider(
                    value: nil, disabledHelp: "Set the gain on \(device.name)",
                    label: "\(input.name) gain", onChange: { _ in }
                )
            },
            device: { pairMenu(input, current: left, device: device) },
            add: { if first { addButton(device) } },
            well: {
                ChainWell(
                    store: store, ui: ui,
                    node: WellNode(
                        ref: .input(input.id), name: input.name,
                        chain: input.chain, bypassed: input.isBypassed
                    ),
                    onRemove: { store.removeInput(id: input.id) }
                ) { EmptyView() }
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
            : free == nil ? "\(device.name) has no free input pair" : "Add an input"
        return Button {
            guard let left = free, !full else { return }
            store.addHardwareInput(leftChannel: left, name: device.inputPairLabel(leftChannel: left))
        } label: {
            Text("+").font(SZFont.ui(16))
        }
        .buttonStyle(SquareButtonStyle())
        .disabled(free == nil || full)
        .help(help)
        .accessibilityLabel(help)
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
        .accessibilityLabel("\(input.name) channels: \(label)")
    }
}

/// Everything macOS plays through Sound Zero. Its meter is the system input; the well lists
/// favourites plus apps heard in the last 10 s (`sz_model::app_list`, D18), each with its own
/// level, volume and star.
struct AppsRow: View {
    let store: SoundZeroStore
    let ui: PanelState

    var body: some View {
        let system = store.state?.inputs.first(where: { $0.id == "system" })
        RowShell(
            id: "system", ui: ui,
            meter: ("system", store.globalBypass || (system?.isBypassed ?? false)),
            kind: "APPS", name: "System audio", expandable: !store.apps.isEmpty,
            control: { EmptyView() },
            device: { EmptyView() },
            add: { EmptyView() },
            well: {
                VStack(spacing: 2) {
                    ForEach(store.apps) { app in AppLine(store: store, app: app) }
                }
            }
        )
    }
}

/// icon · mini meter · name · volume · star.
private struct AppLine: View {
    let store: SoundZeroStore
    let app: AppRowModel

    var body: some View {
        HStack(spacing: 10) {
            Image(nsImage: AppIcons.icon(for: app.bundlePath))
                .resizable()
                .frame(width: 20, height: 20)
                .opacity(app.playing ? 1 : 0.45)
                .help(app.playing ? "Playing" : "Silent")
                .accessibilityHidden(true)
            StereoMeter(nodeId: MeterFeed.appKey(app.id), dimmed: store.globalBypass, label: app.name)
                .frame(width: 8, height: 18)
            Text(app.name)
                .font(SZFont.ui(13))
                .foregroundStyle(app.playing ? Palette.tx : Palette.mut)
                .lineLimit(1)
                .frame(maxWidth: .infinity, alignment: .leading)
            VolumeSlider(
                value: app.volume, disabledHelp: "",
                label: "\(app.name) volume",
                onChange: { store.setAppVolume(appId: app.id, volume: $0) }
            )
            Button {
                store.setAppFavorite(appId: app.id, favorite: !app.favorite)
            } label: {
                StarGlyph()
                    .fill(app.favorite ? Palette.acc : .clear)
                    .overlay(StarGlyph().stroke(app.favorite ? Palette.acc : Palette.faint, lineWidth: 1.3))
                    .frame(width: 14, height: 14)
                    .frame(width: 26, height: 26)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help(app.favorite ? "Remove from favourites" : "Always keep in the list")
            .accessibilityLabel(app.favorite ? "Remove \(app.name) from favourites" : "Add \(app.name) to favourites")
        }
        .padding(.leading, 8)
        .padding(.trailing, 4)
        .frame(height: 32)
        .background(RoundedRectangle(cornerRadius: 6).fill(Palette.slot))
        .accessibilityElement(children: .contain)
    }
}

/// App icons by bundle path, loaded once.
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

/// Five-point star (the design's favourite toggle).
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
