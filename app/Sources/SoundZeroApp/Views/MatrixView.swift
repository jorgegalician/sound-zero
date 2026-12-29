import SwiftUI

struct MatrixView: View {
    let store: SoundZeroStore
    let ui: PanelState

    private var device: DeviceModel? { store.activeDevice }

    /// The Sound Zero column appears with the first hardware input, because only those go there.
    private var visibleTargets: [MixTarget] {
        let all = store.state?.outputs ?? []
        let outputs = (device?.output_channels ?? 2) <= 2 ? all.filter(\.is_primary) : all
        let hasInputs = visibleInputs.contains { $0.hardwareChannels != nil }
        return outputs.map(MixTarget.output) + (hasInputs ? [.inputDevice] : [])
    }

    private var visibleInputs: [InputNodeModel] {
        let all = store.state?.inputs ?? []
        let hasHw = (device?.input_channels ?? 0) >= 2
        return all.filter { $0.id == "system" || hasHw }
    }

    private var selectedTarget: MixTarget? {
        visibleTargets.first(where: { $0.id == ui.selectedOutputId }) ?? visibleTargets.first
    }

    private var selectedInput: InputNodeModel? {
        visibleInputs.first(where: { $0.id == ui.selectedSourceId }) ?? visibleInputs.first
    }

    var body: some View {
        VStack(spacing: 0) {
            deviceBar
            matrixGrid(inputs: visibleInputs, targets: visibleTargets)
            if let target = selectedTarget, let input = selectedInput {
                if target.locked(input) == nil { gainStrip(target: target, input: input) }
                monitorBar(target: target, input: input)
            }
        }
    }

    // MARK: - Device & Main volume bar

    private var deviceBar: some View {
        HStack(spacing: 10) {
            InterfaceGlyph()
                .stroke(style: StrokeStyle(lineWidth: 1.6, lineCap: .round, lineJoin: .round))
                .frame(width: 18, height: 18)
                .foregroundStyle(Palette.tx2)
                .accessibilityHidden(true)

            OutputDeviceMenu(
                store: store,
                device: device,
                width: 150,
                accessibilityId: AccessibilityID.matrixDevice,
                onSelectConnected: { uid in
                    ui.openNodeId = nil
                    ui.selectedOutputId = "primary"
                    ui.selectedSourceId = "system"
                    store.selectDevice(uid)
                },
                onConnectBluetooth: { bt in
                    ui.openNodeId = nil
                    ui.selectedOutputId = "primary"
                    ui.selectedSourceId = "system"
                    store.connectBluetoothDevice(bt)
                }
            )

            Spacer(minLength: 8)

            MainVolumeControl(
                store: store,
                sliderWidth: 162,
                readoutWidth: 58,
                muteId: AccessibilityID.matrixMainMute,
                volumeId: "sz.matrix.main.volume"
            )
        }
        .padding(.vertical, 11)
        .padding(.horizontal, 20)
        .background(Palette.panel)
        .overlay(alignment: .bottom) { Hairline(color: Palette.line) }
    }

    // MARK: - Source × Output Grid

    private func matrixGrid(inputs: [InputNodeModel], targets: [MixTarget]) -> some View {
        let labelColWidth: CGFloat = targets.count > 3 ? 148 : 196
        let colCount = max(targets.count, 1)
        let cellWidth = (PopoverView.width - labelColWidth) / CGFloat(colCount)

        return VStack(spacing: 0) {
            HStack(spacing: 0) {
                VStack(alignment: .leading, spacing: 3) {
                    Text("Gain")
                        .font(SZFont.ui(14, .semibold))
                        .foregroundStyle(Palette.tx)
                    Text("\(inputs.count) in / \(targets.count) out")
                        .font(SZFont.ui(12))
                        .foregroundStyle(Palette.mut)
                }
                .padding(.leading, 21)
                .padding(.trailing, 12)
                .frame(width: labelColWidth, height: 72, alignment: .leading)
                .background(Palette.panel)

                ForEach(targets) { targetHeader($0, width: cellWidth) }
            }
            .overlay(alignment: .bottom) { Hairline(color: Palette.hair2) }

            ForEach(inputs) { inp in
                HStack(spacing: 0) {
                    sourceLabel(inp)
                        .frame(width: labelColWidth, height: 64, alignment: .leading)
                        .background(Palette.panel)

                    ForEach(targets) { target in
                        MatrixCell(
                            target: target,
                            input: inp,
                            isCurrent: selectedTarget?.id == target.id && selectedInput?.id == inp.id,
                            width: cellWidth,
                            onSelect: { select(target, inp) },
                            onGain: { gain in
                                select(target, inp)
                                store.setGain(target, inputId: inp.id, gain: gain)
                            }
                        )
                    }
                }
                .overlay(alignment: .bottom) { Hairline(color: Palette.hair2) }
            }
        }
    }

    private func select(_ target: MixTarget, _ input: InputNodeModel) {
        ui.selectedOutputId = target.id
        ui.selectedSourceId = input.id
    }

    private func subtitle(_ target: MixTarget) -> String {
        guard case .output(let out) = target else { return "Input device" }
        let base = out.mirrorsPrimary ? "Mirror main" : "Out \(out.channels + 1)/\(out.channels + 2)"
        return out.activeMonitorMode == .stereo ? base : "\(base) · \(out.activeMonitorMode.displayName)"
    }

    private func targetHeader(_ target: MixTarget, width: CGFloat) -> some View {
        let active = selectedTarget?.id == target.id
        let sub = subtitle(target)
        let tight = visibleTargets.count > 3
        return Button {
            ui.selectedOutputId = target.id
            if let input = visibleInputs.first(where: { target.gain($0) != nil })
                ?? visibleInputs.first(where: { target.locked($0) == nil }) {
                ui.selectedSourceId = input.id
            }
        } label: {
            HStack(spacing: tight ? 8 : 12) {
                if case .output(let out) = target {
                    StereoMeter(
                        nodeId: out.id,
                        dimmed: store.globalBypass || out.bypassed,
                        label: target.name,
                        feed: store.meters
                    )
                    .frame(width: 12, height: 36)
                }
                VStack(alignment: .leading, spacing: 3) {
                    Text(target.name)
                        .font(SZFont.ui(14, .semibold))
                        .foregroundStyle(Palette.tx)
                        .lineLimit(1)
                    Text(sub)
                        .font(SZFont.ui(11))
                        .foregroundStyle(active ? Color(hex: 0xBBBBBB) : Palette.mut)
                        .lineLimit(1)
                }
            }
            .padding(.horizontal, tight ? 10 : 16)
            .frame(width: width, height: 72, alignment: .leading)
            .background(active ? Palette.focus : Palette.cellBg)
            .overlay(alignment: .leading) {
                Rectangle().fill(Color(hex: 0x2C2C2C)).frame(width: 1)
            }
            .overlay(alignment: .bottom) {
                if active { Rectangle().fill(Color.white).frame(height: 2) }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("\(target.name), \(sub)")
        .accessibilityAddTraits(active ? .isSelected : [])
        .accessibilityIdentifier(AccessibilityID.matrixCol(target.id))
    }

    private func sourceLabel(_ inp: InputNodeModel) -> some View {
        let name = inp.displayName
        let armed = store.isInputArmed(inp)
        let sub: String = {
            if let ch = inp.hardwareChannels { return "In \(ch + 1)/\(ch + 2)\(armed ? "" : " · Off")" }
            return "Mac audio"
        }()
        return HStack(spacing: 11) {
            StereoMeter(
                nodeId: inp.id,
                dimmed: store.globalBypass || inp.isBypassed || !armed,
                label: name,
                feed: store.meters
            )
            .frame(width: 12, height: 32)
            VStack(alignment: .leading, spacing: 3) {
                Text(name)
                    .font(SZFont.ui(14, .semibold))
                    .foregroundStyle(Palette.tx)
                    .lineLimit(1)
                Text(sub)
                    .font(SZFont.ui(11))
                    .foregroundStyle(Palette.mut)
                    .lineLimit(1)
            }
        }
        .padding(.leading, 21)
        .padding(.trailing, 10)
    }

    // MARK: - Shared Route Gain Strip & Output Monitor Bar

    private func gainStrip(target: MixTarget, input: InputNodeModel) -> some View {
        let routeTitle = "\(input.displayName) → \(target.name)"
        func set(_ gain: RouteGainModel?) { store.setGain(target, inputId: input.id, gain: gain) }
        return HStack(spacing: 12) {
            Text(routeTitle)
                .font(SZFont.ui(13, .semibold))
                .foregroundStyle(Palette.tx)
                .lineLimit(1)

            if let gain = target.gain(input) {
                RouteGainSlider(gain: gain, label: "\(routeTitle) gain") { set($0) }
                Button("Disconnect") { set(nil) }
                .buttonStyle(GhostButtonStyle(height: 30))
                .accessibilityIdentifier(AccessibilityID.matrixGainDisconnect)
            } else {
                Text("Disconnected")
                    .font(SZFont.ui(12))
                    .foregroundStyle(Palette.mut)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Button("Connect at 0 dB") { set(.unity) }
                .buttonStyle(GhostButtonStyle(height: 30))
                .accessibilityIdentifier(AccessibilityID.matrixGainConnect)
            }
        }
        .padding(.vertical, 13)
        .padding(.horizontal, 19)
        .frame(minHeight: 56)
        .background(Palette.gainRow)
        .overlay(alignment: .bottom) { Hairline(color: Palette.line) }
    }

    /// The Sound Zero device has no monitor mode of its own, so its column shows the input's.
    @ViewBuilder
    private func monitorBar(target: MixTarget, input: InputNodeModel) -> some View {
        switch target {
        case .output(let out):
            monitorBar(id: out.id, name: target.name, mode: out.activeMonitorMode) {
                store.setOutputMonitorMode(outputId: out.id, mode: $0)
            }
        case .inputDevice where input.hardwareChannels != nil:
            monitorBar(id: input.id, name: input.name, mode: input.activeMonitorMode) {
                store.setInputMonitorMode(inputId: input.id, mode: $0)
            }
        case .inputDevice:
            EmptyView()
        }
    }

    private func monitorBar(
        id: String, name: String, mode: MonitorModeModel, onSelect: @escaping (MonitorModeModel) -> Void
    ) -> some View {
        HStack(spacing: 12) {
            HStack(spacing: 9) {
                Text(name).font(SZFont.ui(13, .semibold)).foregroundStyle(Palette.tx).lineLimit(1)
                Text("Monitor").font(SZFont.ui(12)).foregroundStyle(Palette.mut)
            }
            Spacer(minLength: 8)
            MonitorModeBar(outputId: id, outputName: name, selected: mode, onSelect: onSelect)
        }
        .padding(.vertical, 12)
        .padding(.horizontal, 20)
        .frame(minHeight: 57)
        .background(Palette.panel)
    }
}

/// Interactive Matrix grid cell: `+` connects at 0 dB; connected cell supports click, vertical drag (4 pt/dB), and arrows (±1 dB).
private struct MatrixCell: View {
    let target: MixTarget
    let input: InputNodeModel
    let isCurrent: Bool
    let width: CGFloat
    let onSelect: () -> Void
    let onGain: (RouteGainModel) -> Void

    @State private var dragStart: RouteGainModel?

    var body: some View {
        let lockedReason = target.locked(input)
        let locked = lockedReason != nil
        let gain = target.gain(input)
        let desc = lockedReason ?? gain?.displayText ?? "Connect at 0 dB"

        Button {
            guard !locked else { return }
            if gain == nil { onGain(.unity) } else { onSelect() }
        } label: {
            cellContent(locked: locked, gain: gain)
                .frame(width: width, height: 64)
                .background(cellBackground(locked: locked, connected: gain != nil))
                .overlay(alignment: .leading) {
                    Rectangle().fill(Color(hex: 0x2C2C2C)).frame(width: 1)
                }
                .overlay {
                    if isCurrent && !locked {
                        Rectangle().strokeBorder(Color(hex: 0x999999), lineWidth: 1)
                    }
                }
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(locked)
        .help(lockedReason ?? "")
        .simultaneousGesture(
            DragGesture(minimumDistance: 3)
                .onChanged { g in
                    guard !locked, let current = gain else { return }
                    if dragStart == nil { dragStart = current }
                    let base = dragStart ?? current
                    let next = RouteGainPolicy.dragged(from: base, translationY: g.translation.height)
                    if next != current { onGain(next) }
                }
                .onEnded { _ in dragStart = nil }
        )
        .onKeyPress(.upArrow) { nudge(gain, +1) }
        .onKeyPress(.rightArrow) { nudge(gain, +1) }
        .onKeyPress(.downArrow) { nudge(gain, -1) }
        .onKeyPress(.leftArrow) { nudge(gain, -1) }
        .accessibilityLabel("\(input.displayName) to \(target.name), \(desc)")
        .accessibilityAddTraits(gain != nil ? .isSelected : [])
        .accessibilityIdentifier(AccessibilityID.matrixCell(target.id, input.id))
    }

    private func nudge(_ gain: RouteGainModel?, _ delta: Int) -> KeyPress.Result {
        guard let gain else { return .ignored }
        onGain(RouteGainPolicy.step(from: gain, delta: delta))
        return .handled
    }

    private func cellBackground(locked: Bool, connected: Bool) -> Color {
        if isCurrent && !locked { return Palette.cellCurrent }
        if connected && !locked { return Palette.cellActive }
        return Palette.cellBg
    }

    @ViewBuilder
    private func cellContent(locked: Bool, gain: RouteGainModel?) -> some View {
        if locked {
            Text("—").font(SZFont.ui(13)).foregroundStyle(Palette.mut)
        } else if let gain {
            VStack(spacing: 7) {
                Text(gain.displayText)
                    .font(SZFont.ui(13, .medium).monospacedDigit())
                    .foregroundStyle(Color.white)
                GeometryReader { geo in
                    let barW = min(geo.size.width * 0.56, 84)
                    ZStack(alignment: .leading) {
                        Capsule().fill(Color(hex: 0x464646)).frame(width: barW, height: 3)
                        Capsule().fill(Palette.acc)
                            .frame(width: barW * CGFloat(gain.fraction), height: 3)
                    }
                    .frame(maxWidth: .infinity)
                }
                .frame(height: 3)
            }
        } else {
            Text("+").font(SZFont.ui(15, .regular)).foregroundStyle(Palette.dim)
        }
    }
}
