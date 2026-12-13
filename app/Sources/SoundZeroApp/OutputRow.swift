import SwiftUI

/// Main, then the outputs added with + (each on its own pair of the same interface).
struct OutputRow: View {
    let store: SoundZeroStore
    let ui: PanelState
    let output: OutputNodeModel

    var body: some View {
        let device = store.activeDevice
        RowShell(
            id: output.id, ui: ui,
            meter: (output.id, store.globalBypass || output.bypassed),
            kind: "OUTPUT", name: output.is_primary ? "Main" : output.name,
            control: {
                if output.is_primary {
                    let deviceName = device?.name ?? "the output device"
                    VolumeSlider(
                        value: device?.has_volume == true ? store.deviceVolume : nil,
                        disabledHelp: "Set the level on \(deviceName)",
                        label: "\(deviceName) volume",
                        onChange: { store.setDeviceVolume($0) }
                    )
                } else {
                    CheckBox(title: "Mirror main", isOn: output.mirrorsPrimary) {
                        store.setOutputMirror(outputId: output.id, mirror: !output.mirrorsPrimary)
                    }
                    .help("Play exactly what Main gets, after Main's plug-ins")
                }
            },
            device: { output.is_primary ? AnyView(deviceMenu(device)) : AnyView(pairMenu(device)) },
            add: { if output.is_primary { addOutputButton(device) } },
            well: {
                ChainWell(
                    store: store, ui: ui,
                    node: WellNode(
                        ref: .output(output.id), name: displayName,
                        chain: output.chain, bypassed: output.bypassed
                    ),
                    onRemove: output.is_primary ? nil : { store.removeSecondaryOutput(id: output.id) }
                ) { wellHeader }
            }
        )
    }

    private var displayName: String { output.is_primary ? "Main" : output.name }

    /// Added outputs explain Mirror main or offer sources; Main shows sources once there is
    /// more than one input to choose from.
    @ViewBuilder private var wellHeader: some View {
        let inputs = store.state?.inputs ?? []
        if output.is_primary {
            if inputs.count > 1 { sources(inputs) }
        } else if output.mirrorsPrimary {
            WellNote(text: "Mirror main: plays exactly what Main gets, through its own plug-ins. Untick to pick sources yourself.")
        } else {
            WellNote(text: "Pick the sources this output plays.")
            sources(inputs)
        }
    }

    private func sources(_ inputs: [InputNodeModel]) -> some View {
        HStack(spacing: 14) {
            Text("Plays").font(SZFont.ui(12)).foregroundStyle(Palette.mut)
            ForEach(inputs) { input in
                let on = output.sources.contains(input.id)
                CheckBox(title: input.id == "system" ? "System audio" : input.name, isOn: on) {
                    store.setOutputSource(outputId: output.id, inputId: input.id, enabled: !on)
                }
            }
        }
        .padding(.bottom, 2)
    }

    private func effectiveMain(_ device: DeviceModel?) -> UInt16 {
        let saved = store.state?.outputs.first(where: { $0.is_primary })?.channels ?? 0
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

    /// Main: the output device, plus the channel pair when the device has more than one.
    private func deviceMenu(_ device: DeviceModel?) -> some View {
        var label = device.map { shortDeviceName($0.name) } ?? "No device"
        if let d = device, d.output_channels > 2 {
            let left = effectiveMain(d)
            label += " \(left + 1)/\(left + 2)"
        }
        let activeUid = device?.uid
        return Menu {
            Section("Output device") {
                ForEach(store.outputDevices) { d in
                    Toggle(d.name, isOn: Binding(
                        get: { d.uid == activeUid },
                        set: { _ in store.selectDevice(d.uid) }
                    ))
                }
            }
            if let d = device, d.output_channels > 2 {
                Section("Channels") { pairToggles(d) }
            }
        } label: {
            DropdownLabel(text: label)
        }
        .plainMenu()
        .help(device?.name ?? "Choose the output device")
        .accessibilityLabel("Output device: \(label)")
    }

    private func pairMenu(_ device: DeviceModel?) -> some View {
        let unavailable = Int(output.channels) + 2 > Int(device?.output_channels ?? 0)
            || abs(Int(output.channels) - Int(effectiveMain(device))) < 2
        let label = unavailable ? "Suspended" : "Outs \(output.channels + 1)/\(output.channels + 2)"
        return Menu {
            if let d = device { pairToggles(d) }
        } label: {
            DropdownLabel(text: label)
        }
        .plainMenu()
        .accessibilityLabel("\(output.name) channels: \(label)")
    }

    private func pairToggles(_ device: DeviceModel) -> some View {
        ForEach(pairs(device), id: \.self) { left in
            Toggle(device.outputPairLabel(leftChannel: left), isOn: Binding(
                get: { left == (output.is_primary ? effectiveMain(device) : output.channels) },
                set: { _ in store.setOutputChannels(outputId: output.id, leftChannel: left) }
            ))
        }
    }

    /// + on Main adds an output on the next free pair of the same interface.
    private func addOutputButton(_ device: DeviceModel?) -> some View {
        let all = (store.state?.outputs ?? []).map { $0.is_primary ? effectiveMain(device) : $0.channels }
        let count = Int((device?.output_channels ?? 0) / 2)
        let free = (0..<min(count, 16)).map { UInt16($0 * 2) }.first { !all.contains($0) }
        let help = free == nil
            ? "\(device?.name ?? "This device") has no free output pair"
            : "Add an output"
        return Button {
            guard let left = free else { return }
            store.addSecondaryOutput(
                id: "out-\(UUID().uuidString.prefix(8).lowercased())",
                leftChannel: left,
                name: "Output \((store.state?.outputs.count ?? 1) + 1)"
            )
        } label: {
            Text("+").font(SZFont.ui(16))
        }
        .buttonStyle(SquareButtonStyle())
        .disabled(free == nil)
        .help(help)
        .accessibilityLabel(help)
    }
}

