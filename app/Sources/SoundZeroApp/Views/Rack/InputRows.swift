import SwiftUI

/// Inputs of the playing interface and any other microphone the user added.
struct InputRows: View {
    let store: SoundZeroStore
    let ui: PanelState

    var body: some View {
        let inputs = store.visibleInputs.filter { $0.hardwareChannels != nil }
        if inputs.isEmpty {
            HStack {
                Text("No inputs. Add a microphone to use it with plug-ins.")
                    .font(SZFont.ui(12))
                    .foregroundStyle(Palette.mut)
                Spacer()
                addButton
            }
            .padding(.vertical, 10)
            .padding(.leading, 20)
            .padding(.trailing, 50)
            .frame(minHeight: 48)
            .background(Palette.panel)
        } else {
            ForEach(Array(inputs.enumerated()), id: \.element.id) { index, input in
                row(input, first: index == 0)
            }
        }
    }

    private func row(_ input: InputNodeModel, first: Bool) -> some View {
        let armed = store.isInputArmed(input)
        return RackRowShell(
            id: input.id,
            store: store,
            ui: ui,
            meterNodeId: input.id,
            meterDimmed: store.globalBypass || input.isBypassed || !armed,
            name: input.name,
            subtitle: store.micStatus[input.id]?.note
                ?? MixTarget.summary(input, outputs: store.state?.outputs ?? []),
            selectOutputOnOpen: false,
            topDivider: !first,
            control: {
                InputSwitch(name: input.name, on: armed, id: input.id) {
                    store.setInputArmed(inputId: input.id, armed: !armed)
                }
                // Lines the glyph up with Main's mute button and the checkboxes above.
                .padding(.leading, -RowMetrics.muteInset)
            },
            selector: { sourceMenu(input) },
            add: {
                if first {
                    addButton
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

    private func choices(editing: InputNodeModel? = nil) -> [InputChoiceGroup] {
        InputChoicePolicy.groups(
            devices: store.devices, activeUid: store.activeDevice?.uid,
            inputs: store.hardwareInputs, editing: editing
        )
    }

    /// With only the playing interface to choose from, one click takes its next free pair.
    @ViewBuilder
    private var addButton: some View {
        let groups = choices()
        let full = store.hardwareInputs.count >= InputChoicePolicy.maxInputs
        let help = full
            ? "Sound Zero handles up to \(InputChoicePolicy.maxInputs) inputs"
            : groups.isEmpty ? "No free input" : "Add input"
        Group {
            if !full, groups.contains(where: { $0.choices.contains { $0.device != nil } }) {
                Menu {
                    sections(groups) { choice in
                        Button(choice.title) { add(choice) }
                    }
                } label: {
                    plus
                        .frame(width: 28, height: 28)
                        .background(RoundedRectangle(cornerRadius: 6).fill(Palette.slot))
                        .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(Palette.ctlBorder, lineWidth: 1))
                        .contentShape(Rectangle())
                }
                .plainMenu()
            } else {
                Button { groups.first?.choices.first.map(add) } label: {
                    plus.opacity(groups.isEmpty || full ? 0.35 : 1)
                }
                    .buttonStyle(SquareButtonStyle(size: 28, radius: 6, bordered: true, fill: Palette.slot))
                    .disabled(groups.isEmpty || full)
            }
        }
        .absorbsRowClicks()
        .help(help)
        .accessibilityLabel("Add input")
        .accessibilityIdentifier(AccessibilityID.rackAddInput)
    }

    private var plus: some View {
        Text("+").font(SZFont.ui(16, .regular)).foregroundStyle(Color.white)
    }

    private func add(_ choice: InputChoice) {
        let id = store.addHardwareInput(
            leftChannel: choice.left, name: choice.inputName, device: choice.device
        )
        if let id { ui.openNodeId = id }
    }

    private func sections<Item: View>(
        _ groups: [InputChoiceGroup], @ViewBuilder item: @escaping (InputChoice) -> Item
    ) -> some View {
        ForEach(groups) { group in
            Section(group.title) {
                ForEach(group.choices) { item($0) }
            }
        }
    }

    private func sourceMenu(_ input: InputNodeModel) -> some View {
        let label = InputChoicePolicy.label(input, devices: store.devices)
        return Menu {
            sections(choices(editing: input)) { choice in
                Toggle(choice.title, isOn: Binding(
                    get: { choice.left == input.hardwareChannels && choice.device?.uid == input.device?.uid },
                    set: { _ in move(input, to: choice) }
                ))
            }
        } label: {
            DropdownLabel(text: label)
        }
        .plainMenu()
        .accessibilityLabel("\(input.name) microphone or channel pair: \(label)")
        .accessibilityIdentifier(AccessibilityID.rackPair(input.id))
    }

    private func move(_ input: InputNodeModel, to choice: InputChoice) {
        if choice.device?.uid == input.device?.uid {
            store.setInputChannels(inputId: input.id, leftChannel: choice.left)
        } else {
            store.setInputDevice(inputId: input.id, to: choice)
        }
    }
}
