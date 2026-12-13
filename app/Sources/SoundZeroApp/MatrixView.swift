import SwiftUI

/// Matrix view: device & volume bar -> source × output gain grid -> shared gain strip -> Monitor bar.
struct MatrixView: View {
    let store: SoundZeroStore
    let ui: PanelState

    private var device: DeviceModel? { store.activeDevice }

    private var visibleOutputs: [OutputNodeModel] {
        let all = store.state?.outputs ?? []
        if (device?.output_channels ?? 2) <= 2 {
            return all.filter(\.is_primary)
        }
        return all
    }

    private var visibleInputs: [InputNodeModel] {
        let all = store.state?.inputs ?? []
        let hasHw = (device?.input_channels ?? 0) >= 2
        return all.filter { $0.id == "system" || hasHw }
    }

    private var selectedOutput: OutputNodeModel? {
        visibleOutputs.first(where: { $0.id == ui.selectedOutputId }) ?? visibleOutputs.first
    }

    private var selectedInput: InputNodeModel? {
        visibleInputs.first(where: { $0.id == ui.selectedSourceId }) ?? visibleInputs.first
    }

    var body: some View {
        let outs = visibleOutputs
        let ins = visibleInputs
        VStack(spacing: 0) {
            deviceBar
            matrixGrid(inputs: ins, outputs: outs)
            if let out = selectedOutput, let inp = selectedInput, !out.mirrorsPrimary {
                gainStrip(output: out, input: inp)
            }
            if let out = selectedOutput {
                monitorBar(output: out)
            }
        }
    }

    // MARK: - Device & Main volume bar

    private var deviceBar: some View {
        let devName = device.map { shortDeviceName($0.name) } ?? "No device"
        let activeUid = device?.uid
        return HStack(spacing: 10) {
            InterfaceGlyph()
                .stroke(style: StrokeStyle(lineWidth: 1.6, lineCap: .round, lineJoin: .round))
                .frame(width: 18, height: 18)
                .foregroundStyle(Palette.tx2)
                .accessibilityHidden(true)

            Menu {
                ForEach(store.outputDevices) { d in
                    Toggle(d.name, isOn: Binding(
                        get: { d.uid == activeUid },
                        set: { _ in
                            ui.openNodeId = nil
                            ui.selectedOutputId = "primary"
                            ui.selectedSourceId = "system"
                            store.selectDevice(d.uid)
                        }
                    ))
                }
            } label: {
                DropdownLabel(text: devName, width: 150)
            }
            .plainMenu()
            .accessibilityLabel("Output device: \(devName)")
            .accessibilityIdentifier(AccessibilityID.matrixDevice)

            Spacer(minLength: 8)

            VolumeSlider(
                value: device?.has_volume == true ? store.deviceVolume : nil,
                disabledHelp: "Set Main volume on \(device?.name ?? "the interface")",
                label: "Main volume",
                sliderWidth: 162,
                readoutWidth: 58,
                accessibilityId: "sz.matrix.main.volume",
                onChange: { store.setDeviceVolume($0) }
            )
        }
        .padding(.vertical, 11)
        .padding(.horizontal, 20)
        .background(Palette.panel)
        .overlay(alignment: .bottom) { Hairline(color: Palette.line) }
    }

    // MARK: - Source × Output Grid

    private func matrixGrid(inputs: [InputNodeModel], outputs: [OutputNodeModel]) -> some View {
        let labelColWidth: CGFloat = outputs.count > 3 ? 148 : 196
        let colCount = max(outputs.count, 1)
        let cellWidth = (PopoverView.width - labelColWidth) / CGFloat(colCount)

        return VStack(spacing: 0) {
            // Header row: corner + output columns
            HStack(spacing: 0) {
                VStack(alignment: .leading, spacing: 3) {
                    Text("Gain")
                        .font(SZFont.ui(14, .semibold))
                        .foregroundStyle(Palette.tx)
                    Text("\(inputs.count) in / \(outputs.count) out")
                        .font(SZFont.ui(12))
                        .foregroundStyle(Palette.mut)
                }
                .padding(.leading, 21)
                .padding(.trailing, 12)
                .frame(width: labelColWidth, height: 72, alignment: .leading)
                .background(Palette.panel)

                ForEach(outputs) { out in
                    outputHeader(out, width: cellWidth)
                }
            }
            .overlay(alignment: .bottom) { Hairline(color: Palette.hair2) }

            // Source rows
            ForEach(inputs) { inp in
                HStack(spacing: 0) {
                    sourceLabel(inp)
                        .frame(width: labelColWidth, height: 64, alignment: .leading)
                        .background(Palette.panel)

                    ForEach(outputs) { out in
                        MatrixCell(
                            output: out,
                            input: inp,
                            isCurrent: selectedOutput?.id == out.id && selectedInput?.id == inp.id,
                            width: cellWidth,
                            onSelect: {
                                ui.selectedOutputId = out.id
                                ui.selectedSourceId = inp.id
                            },
                            onConnect: {
                                ui.selectedOutputId = out.id
                                ui.selectedSourceId = inp.id
                                store.setOutputSource(outputId: out.id, inputId: inp.id, enabled: true)
                            },
                            onGain: { gain in
                                ui.selectedOutputId = out.id
                                ui.selectedSourceId = inp.id
                                store.setRouteGain(outputId: out.id, inputId: inp.id, gain: gain)
                            }
                        )
                    }
                }
                .overlay(alignment: .bottom) { Hairline(color: Palette.hair2) }
            }
        }
    }

    private func outputHeader(_ out: OutputNodeModel, width: CGFloat) -> some View {
        let active = selectedOutput?.id == out.id
        let name = out.is_primary ? "Main" : out.name
        let baseSub = out.mirrorsPrimary ? "Mirror main" : "Out \(out.channels + 1)/\(out.channels + 2)"
        let sub = out.activeMonitorMode == .stereo ? baseSub : "\(baseSub) · \(out.activeMonitorMode.displayName)"
        return Button {
            ui.selectedOutputId = out.id
            if !out.mirrorsPrimary, let firstSrc = out.sources.first {
                ui.selectedSourceId = firstSrc
            }
        } label: {
            HStack(spacing: 12) {
                StereoMeter(
                    nodeId: out.id,
                    dimmed: store.globalBypass || out.bypassed,
                    label: name,
                    feed: store.meters
                )
                .frame(width: 12, height: 36)
                VStack(alignment: .leading, spacing: 3) {
                    Text(name)
                        .font(SZFont.ui(14, .semibold))
                        .foregroundStyle(Palette.tx)
                        .lineLimit(1)
                    Text(sub)
                        .font(SZFont.ui(11))
                        .foregroundStyle(active ? Color(hex: 0xBBBBBB) : Palette.mut)
                        .lineLimit(1)
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 16)
            .frame(width: width, height: 72)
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
        .accessibilityLabel("\(name), \(sub)")
        .accessibilityAddTraits(active ? .isSelected : [])
        .accessibilityIdentifier(AccessibilityID.matrixCol(out.id))
    }

    private func sourceLabel(_ inp: InputNodeModel) -> some View {
        let name = inp.id == "system" ? "System" : inp.name
        let sub: String = {
            if let ch = inp.hardwareChannels { return "In \(ch + 1)/\(ch + 2)" }
            return "Mac audio"
        }()
        return HStack(spacing: 11) {
            StereoMeter(
                nodeId: inp.id,
                dimmed: store.globalBypass || inp.isBypassed,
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

    private func gainStrip(output: OutputNodeModel, input: InputNodeModel) -> some View {
        let outName = output.is_primary ? "Main" : output.name
        let inName = input.id == "system" ? "System" : input.name
        let routeTitle = "\(inName) → \(outName)"
        let currentGain = output.routeGain(for: input.id)
        return HStack(spacing: 12) {
            Text(routeTitle)
                .font(SZFont.ui(13, .semibold))
                .foregroundStyle(Palette.tx)
                .lineLimit(1)

            if let gain = currentGain {
                RouteGainSlider(gain: gain, label: "\(routeTitle) gain") { next in
                    store.setRouteGain(outputId: output.id, inputId: input.id, gain: next)
                }
                Button("Disconnect") {
                    store.setOutputSource(outputId: output.id, inputId: input.id, enabled: false)
                }
                .buttonStyle(GhostButtonStyle(height: 30))
                .accessibilityIdentifier(AccessibilityID.matrixGainDisconnect)
            } else {
                Text("Disconnected")
                    .font(SZFont.ui(12))
                    .foregroundStyle(Palette.mut)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Button("Connect at 0 dB") {
                    store.setOutputSource(outputId: output.id, inputId: input.id, enabled: true)
                }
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

    private func monitorBar(output: OutputNodeModel) -> some View {
        let outName = output.is_primary ? "Main" : output.name
        return HStack(spacing: 12) {
            HStack(spacing: 9) {
                Text(outName).font(SZFont.ui(13, .semibold)).foregroundStyle(Palette.tx)
                Text("Monitor").font(SZFont.ui(12)).foregroundStyle(Palette.mut)
            }
            Spacer(minLength: 8)
            MonitorModeBar(
                outputId: output.id,
                outputName: outName,
                selected: output.activeMonitorMode
            ) { mode in
                store.setOutputMonitorMode(outputId: output.id, mode: mode)
            }
        }
        .padding(.vertical, 12)
        .padding(.horizontal, 20)
        .frame(minHeight: 57)
        .background(Palette.panel)
    }
}

/// Interactive Matrix grid cell: `+` connects at 0 dB; connected cell supports click, vertical drag (4 pt/dB), and arrows (±1 dB).
private struct MatrixCell: View {
    let output: OutputNodeModel
    let input: InputNodeModel
    let isCurrent: Bool
    let width: CGFloat
    let onSelect: () -> Void
    let onConnect: () -> Void
    let onGain: (RouteGainModel) -> Void

    @State private var dragStart: RouteGainModel?

    var body: some View {
        let outName = output.is_primary ? "Main" : output.name
        let inName = input.id == "system" ? "System" : input.name
        let mirrored = output.mirrorsPrimary
        let gain = output.routeGain(for: input.id)
        let desc = mirrored ? "Mirrors Main" : (gain?.displayText ?? "Connect at 0 dB")

        Button {
            guard !mirrored else { return }
            if gain == nil { onConnect() } else { onSelect() }
        } label: {
            cellContent(mirrored: mirrored, gain: gain)
                .frame(width: width, height: 64)
                .background(cellBackground(mirrored: mirrored, connected: gain != nil))
                .overlay(alignment: .leading) {
                    Rectangle().fill(Color(hex: 0x2C2C2C)).frame(width: 1)
                }
                .overlay {
                    if isCurrent && !mirrored {
                        Rectangle().strokeBorder(Color(hex: 0x999999), lineWidth: 1)
                    }
                }
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(mirrored)
        .simultaneousGesture(
            DragGesture(minimumDistance: 3)
                .onChanged { g in
                    guard !mirrored, let current = gain else { return }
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
        .accessibilityLabel("\(inName) to \(outName), \(desc)")
        .accessibilityAddTraits(gain != nil ? .isSelected : [])
        .accessibilityIdentifier(AccessibilityID.matrixCell(output.id, input.id))
    }

    private func nudge(_ gain: RouteGainModel?, _ delta: Int) -> KeyPress.Result {
        guard !output.mirrorsPrimary, let gain else { return .ignored }
        onGain(RouteGainPolicy.step(from: gain, delta: delta))
        return .handled
    }

    private func cellBackground(mirrored: Bool, connected: Bool) -> Color {
        if isCurrent && !mirrored { return Palette.cellCurrent }
        if connected && !mirrored { return Palette.cellActive }
        return Palette.cellBg
    }

    @ViewBuilder
    private func cellContent(mirrored: Bool, gain: RouteGainModel?) -> some View {
        if mirrored {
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
