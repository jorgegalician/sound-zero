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
        let armed = store.isInputArmed(input)
        return RackRowShell(
            id: input.id,
            store: store,
            ui: ui,
            meterNodeId: input.id,
            meterDimmed: store.globalBypass || input.isBypassed || !armed,
            name: input.name,
            subtitle: MixTarget.summary(input, outputs: store.state?.outputs ?? []),
            selectOutputOnOpen: false,
            topDivider: !first,
            control: {
                InputSwitch(name: input.name, on: armed, id: input.id) {
                    store.setInputArmed(inputId: input.id, armed: !armed)
                }
                // Lines the glyph up with Main's mute button and the checkboxes above.
                .padding(.leading, -RowMetrics.muteInset)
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
                TrayRow {
                    Text("Sends to").font(SZFont.ui(12)).foregroundStyle(Palette.mut)
                } content: {
                    targetsStrip(input)
                }
                if input.activeSend.gain != nil {
                    TrayRow {
                        Text("Channels").font(SZFont.ui(12)).foregroundStyle(Palette.mut)
                    } content: {
                        sendPairMenu(input)
                    }
                }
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
                TrayRow {
                    Text("Monitor").font(SZFont.ui(12)).foregroundStyle(Palette.mut)
                } content: {
                    MonitorModeBar(
                        outputId: input.id, outputName: input.name, selected: input.activeMonitorMode
                    ) { store.setInputMonitorMode(inputId: input.id, mode: $0) }
                }
            }
        )
    }

    /// The Sound Zero input device, then every output that mixes its own sources.
    private func targetsStrip(_ input: InputNodeModel) -> some View {
        let outputs = (store.state?.outputs ?? []).map(MixTarget.output)
        return FlowWrap(spacing: 6) {
            ForEach([.inputDevice] + outputs.filter { $0.locked(input) == nil }) { target in
                let gain = target.gain(input)
                RouteChip(
                    name: target.name, gain: gain,
                    accessibilityId: AccessibilityID.inputTarget(input.id, target.id)
                ) {
                    store.setGain(target, inputId: input.id, gain: gain == nil ? .unity : nil)
                }
            }
            Button("Gain…") {
                ui.openMatrixForOutput(MixTarget.inputDeviceId, preferredSourceId: input.id)
            }
            .buttonStyle(GhostButtonStyle(height: 28, horizontalPadding: 10))
            .accessibilityLabel("Adjust where \(input.name) goes in Matrix")
            .accessibilityIdentifier(AccessibilityID.rackGainLink(input.id))
        }
    }

    /// Inputs may share a pair here; the device adds them up.
    private func sendPairMenu(_ input: InputNodeModel) -> some View {
        let current = input.sendLeft
        let label = current.map { "\($0 + 1)/\($0 + 2)" } ?? "Choose…"
        return HStack(spacing: 10) {
            Menu {
                ForEach(InputSendModel.pairs, id: \.self) { left in
                    Toggle("\(left + 1)/\(left + 2)", isOn: Binding(
                        get: { left == current },
                        set: { _ in store.setInputSendChannels(inputId: input.id, leftChannel: left) }
                    ))
                }
            } label: {
                DropdownLabel(text: label, width: 108)
            }
            .plainMenu()
            .accessibilityLabel("\(input.name) channels in the Sound Zero input: \(label)")
            .accessibilityIdentifier(AccessibilityID.inputSendPair(input.id))
            Text("of the Sound Zero input in other apps")
                .font(SZFont.ui(12))
                .foregroundStyle(Palette.mut)
        }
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
        .absorbsRowClicks()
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
