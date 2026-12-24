import SwiftUI

struct OutputRow: View {
    let store: SoundZeroStore
    let ui: PanelState
    let output: OutputNodeModel
    let isFirst: Bool

    var body: some View {
        let device = store.activeDevice
        RackRowShell(
            id: output.id,
            store: store,
            ui: ui,
            meterNodeId: output.id,
            meterDimmed: store.globalBypass || output.bypassed,
            name: displayName,
            subtitle: rowSubtitle,
            selectOutputOnOpen: true,
            topDivider: !isFirst,
            control: {
                if output.is_primary {
                    // The button's own inset hangs into the column gap, so its glyph lines up
                    // with the controls of the rows below.
                    MainVolumeControl(
                        store: store,
                        sliderWidth: RowMetrics.mainSliderWidth,
                        readoutWidth: RowMetrics.readoutWidth,
                        muteId: AccessibilityID.mainMute,
                        volumeId: "sz.main.volume"
                    )
                    .padding(.leading, -RowMetrics.muteInset)
                } else {
                    CheckBox(
                        title: "Mirror main",
                        isOn: output.mirrorsPrimary,
                        accessibilityId: AccessibilityID.rackMirror(output.id)
                    ) {
                        store.setOutputMirror(outputId: output.id, mirror: !output.mirrorsPrimary)
                    }
                    .help("Play Main after Main’s plug-ins through this output’s own chain")
                }
            },
            selector: {
                if output.is_primary {
                    deviceMenu(device)
                } else {
                    pairMenu(device)
                }
            },
            add: {
                if output.is_primary {
                    addOutputButton(device)
                } else {
                    Color.clear.frame(width: RowMetrics.actionWidth, height: 1)
                }
            },
            drawer: {
                outputDrawer(device: device)
            }
        )
    }

    private var displayName: String { output.is_primary ? "Main" : output.name }

    private var rowSubtitle: String? {
        if output.mirrorsPrimary { return nil }
        let inputs = visibleInputs
        let active = inputs.filter { output.sources.contains($0.id) }
        if active.isEmpty { return "No sources" }
        return active.map { inp in
            let base = inp.id == "system" ? "System" : inp.name
            let muted = output.routeGain(for: inp.id)?.isMuted == true
            return muted ? "\(base) (muted)" : base
        }.joined(separator: " + ")
    }

    private var visibleInputs: [InputNodeModel] {
        let all = store.state?.inputs ?? []
        let hasHw = (store.activeDevice?.input_channels ?? 0) >= 2
        return all.filter { $0.id == "system" || hasHw }
    }

    @ViewBuilder
    private func outputDrawer(device: DeviceModel?) -> some View {
        if !output.mirrorsPrimary {
            TrayRow {
                Text("Sources").font(SZFont.ui(12)).foregroundStyle(Palette.mut)
            } content: {
                sourcesStrip
            }
        }
        if output.is_primary, let device, device.output_channels > 2 {
            TrayRow {
                Text("Channels").font(SZFont.ui(12)).foregroundStyle(Palette.mut)
            } content: {
                pairMenu(device, width: 108)
            }
        }
        TrayRow(alignment: .top) {
            ChainLabelColumn(
                ownerId: output.id,
                nodeName: displayName,
                hasSlots: !output.chain.isEmpty,
                bypassed: output.bypassed
            ) {
                store.setChainBypass(.output(output.id), bypassed: !output.bypassed)
            }
        } content: {
            ChainWell(
                store: store,
                ui: ui,
                node: WellNode(
                    ref: .output(output.id),
                    name: displayName,
                    chain: output.chain,
                    bypassed: output.bypassed
                ),
                removeTitle: output.is_primary ? nil : "Remove output",
                onRemove: output.is_primary ? nil : {
                    ui.openNodeId = nil
                    if ui.selectedOutputId == output.id { ui.selectedOutputId = "primary" }
                    store.removeSecondaryOutput(id: output.id)
                }
            )
        }
        TrayRow {
            Text("Monitor").font(SZFont.ui(12)).foregroundStyle(Palette.mut)
        } content: {
            MonitorModeBar(
                outputId: output.id,
                outputName: displayName,
                selected: output.activeMonitorMode
            ) { mode in
                store.setOutputMonitorMode(outputId: output.id, mode: mode)
            }
        }
    }

    private var sourcesStrip: some View {
        let inputs = visibleInputs
        return FlowWrap(spacing: 6) {
            ForEach(inputs) { input in
                let gain = output.routeGain(for: input.id)
                let connected = gain != nil
                let labelBase = input.id == "system" ? "System" : input.name
                let title = gain.map { "\(labelBase) \($0.displayText)" } ?? labelBase
                Button {
                    store.setOutputSource(outputId: output.id, inputId: input.id, enabled: !connected)
                } label: {
                    HStack(spacing: 4) {
                        steady(labelBase, widest: labelBase, .leading)
                        steady(gain?.displayText ?? "", widest: RouteGainModel.db(-60).displayText, .trailing)
                    }
                }
                .buttonStyle(ChipButtonStyle(selected: connected))
                .accessibilityLabel(title)
                .accessibilityAddTraits(connected ? .isSelected : [])
                .accessibilityIdentifier(AccessibilityID.rackSource(output.id, input.id))
            }
            Button("Gain…") {
                let preferred = inputs.first {
                    if let g = output.routeGain(for: $0.id) { return g != .unity }
                    return false
                }?.id ?? inputs.first { output.sources.contains($0.id) }?.id ?? "system"
                ui.openMatrixForOutput(output.id, preferredSourceId: preferred)
            }
            .buttonStyle(GhostButtonStyle(height: 28, horizontalPadding: 10))
            .accessibilityLabel("Adjust route gains for \(displayName) in Matrix")
            .accessibilityIdentifier(AccessibilityID.rackGainLink(output.id))
        }
    }

    /// Text as wide as `widest` in the selected weight, so connecting a source never moves the next chip.
    private func steady(_ text: String, widest: String, _ alignment: Alignment) -> some View {
        Text(widest)
            .fontWeight(.semibold)
            .hidden()
            .overlay(alignment: alignment) { Text(text).fixedSize() }
    }

    private func effectiveMain(_ device: DeviceModel?) -> UInt16 {
        let saved = store.state?.outputs.first(where: \.is_primary)?.channels ?? 0
        return Int(saved) + 2 <= Int(device?.output_channels ?? 2) ? saved : 0
    }

    private var usedLefts: Set<UInt16> {
        Set((store.state?.outputs ?? []).filter { $0.id != output.id }.map {
            $0.is_primary ? effectiveMain(store.activeDevice) : $0.channels
        })
    }

    private func pairs(_ device: DeviceModel?) -> [UInt16] {
        let count = min(Int((device?.output_channels ?? 2) / 2), 16)
        return (0..<max(count, 1)).map { UInt16($0 * 2) }.filter { !usedLefts.contains($0) }
    }

    private func deviceMenu(_ device: DeviceModel?) -> some View {
        OutputDeviceMenu(
            store: store,
            device: device,
            width: RowMetrics.deviceWidth,
            accessibilityId: AccessibilityID.rackDevice(output.id),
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
    }

    private func pairMenu(_ device: DeviceModel?, width: CGFloat = RowMetrics.deviceWidth) -> some View {
        let current = output.is_primary ? effectiveMain(device) : output.channels
        let unavailable = !output.is_primary && (
            Int(output.channels) + 2 > Int(device?.output_channels ?? 0)
                || abs(Int(output.channels) - Int(effectiveMain(device))) < 2
        )
        let label = unavailable ? "Suspended" : "Out \(current + 1)/\(current + 2)"
        return Menu {
            if let d = device {
                ForEach(pairs(d), id: \.self) { left in
                    Toggle(d.outputPairLabel(leftChannel: left), isOn: Binding(
                        get: { left == current },
                        set: { _ in store.setOutputChannels(outputId: output.id, leftChannel: left) }
                    ))
                }
            }
        } label: {
            DropdownLabel(text: label, width: width)
        }
        .plainMenu()
        .accessibilityLabel("\(displayName) channel pair: \(label)")
        .accessibilityIdentifier(AccessibilityID.rackPair(output.id))
    }

    private func addOutputButton(_ device: DeviceModel?) -> some View {
        let all = (store.state?.outputs ?? []).map { $0.is_primary ? effectiveMain(device) : $0.channels }
        let count = Int((device?.output_channels ?? 0) / 2)
        let free = (0..<min(count, 16)).map { UInt16($0 * 2) }.first { !all.contains($0) }
        let disabled = free == nil || (device?.output_channels ?? 2) <= 2
        let help = disabled ? "No free output pair" : "Add output"
        return Button {
            guard let left = free else { return }
            let newId = "out-\(UUID().uuidString.prefix(8).lowercased())"
            let name = nextOutputName(count: (store.state?.outputs.count ?? 1))
            if store.addSecondaryOutput(id: newId, leftChannel: left, name: name) {
                ui.openNodeId = newId
                ui.selectedOutputId = newId
            }
        } label: {
            Text("+").font(SZFont.ui(16, .regular)).foregroundStyle(Color.white)
        }
        .buttonStyle(SquareButtonStyle(size: 28, radius: 6, bordered: true, fill: Palette.slot))
        .disabled(disabled)
        .absorbsRowClicks()
        .help(help)
        .accessibilityLabel("Add output")
        .accessibilityIdentifier(AccessibilityID.rackAddOutput)
    }

    private func nextOutputName(count: Int) -> String {
        let names = Set((store.state?.outputs ?? []).map(\.name))
        for candidate in ["Phones", "Analyzer", "Alt", "Output \(count + 1)"] {
            if !names.contains(candidate) { return candidate }
        }
        return "Output \(count + 1)"
    }
}

/// Shared output-device picker menu used by Rack (`OutputRow`) and Matrix (`MatrixView`).
/// Lists active CoreAudio outputs plus paired Bluetooth audio outputs that connect on selection.
struct OutputDeviceMenu: View {
    let store: SoundZeroStore
    let device: DeviceModel?
    let width: CGFloat
    let accessibilityId: String
    let onSelectConnected: (String) -> Void
    let onConnectBluetooth: (PairedBluetoothDevice) -> Void

    var body: some View {
        let connecting = store.connectingBluetooth
        let label = connecting != nil ? "Connecting…" : (device?.name ?? "No device")
        let activeUid = device?.uid
        let helpText = connecting.map { "Connecting to \($0.name)…" } ?? (device?.name ?? "Output device")
        let spoken = connecting.map { "Connecting to \($0.name)" } ?? "Output device: \(label)"

        Menu {
            ForEach(store.outputDevices) { d in
                Toggle(d.output_channels == 1 ? "\(d.name) (waiting for stereo)" : d.name, isOn: Binding(
                    get: { d.uid == activeUid && connecting == nil },
                    set: { _ in onSelectConnected(d.uid) }
                ))
            }
            if !store.connectableBluetoothDevices.isEmpty {
                Divider()
                Section("Bluetooth") {
                    ForEach(store.connectableBluetoothDevices) { bt in
                        let isThisConnecting = connecting?.address == bt.address
                        Button(isThisConnecting ? "Connecting \(bt.name)…" : bt.name) {
                            onConnectBluetooth(bt)
                        }
                        .disabled(isThisConnecting)
                    }
                }
            }
        } label: {
            DropdownLabel(text: label, width: width)
        }
        .plainMenu()
        .help(helpText)
        .accessibilityLabel(spoken)
        .accessibilityIdentifier(accessibilityId)
    }
}

struct FlowWrap: Layout {
    var spacing: CGFloat = 6

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let maxW = proposal.width ?? 480
        var x: CGFloat = 0
        var y: CGFloat = 0
        var rowH: CGFloat = 0
        for s in subviews {
            let sz = s.sizeThatFits(.unspecified)
            if x > 0 && x + sz.width > maxW {
                x = 0
                y += rowH + spacing
                rowH = 0
            }
            x += sz.width + spacing
            rowH = max(rowH, sz.height)
        }
        return CGSize(width: maxW, height: y + rowH)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var x = bounds.minX
        var y = bounds.minY
        var rowH: CGFloat = 0
        for s in subviews {
            let sz = s.sizeThatFits(.unspecified)
            if x > bounds.minX && x + sz.width > bounds.maxX {
                x = bounds.minX
                y += rowH + spacing
                rowH = 0
            }
            s.place(at: CGPoint(x: x, y: y), proposal: ProposedViewSize(sz))
            x += sz.width + spacing
            rowH = max(rowH, sz.height)
        }
    }
}
