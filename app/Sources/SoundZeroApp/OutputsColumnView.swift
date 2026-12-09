import SwiftUI

/// Right column of the signal-flow workspace: Primary + Secondary outputs with real hardware
/// channel pair pickers, per-output source routing toggles, independent bypass, and Peak-Hold/LUFS meters.
struct OutputsColumnView: View {
    @Bindable var store: SoundZeroStore

    var body: some View {
        let outputs = store.state?.outputs ?? []
        let inputs = store.state?.inputs ?? []
        let maxOutPairs = max(1, Int((store.activeDevice?.output_channels ?? 2) / 2))
        let usedLefts = Set(outputs.map(\.channels))

        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("OUTPUTS")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)
                Spacer()
                if let nextFree = firstAvailablePair(maxPairs: maxOutPairs, used: usedLefts) {
                    Button {
                        let idx = outputs.count
                        store.addSecondaryOutput(
                            id: "secondary-\(nextFree)",
                            leftChannel: nextFree,
                            name: "Secondary \(idx)"
                        )
                    } label: {
                        Label("Add Output", systemImage: "plus")
                    }
                    .buttonStyle(.borderless)
                    .controlSize(.small)
                    .accessibilityLabel("Add secondary output pair")
                }
            }

            ForEach(outputs) { output in
                outputCard(output: output, inputs: inputs, maxOutPairs: maxOutPairs, usedLefts: usedLefts)
            }
        }
    }

    private func outputCard(
        output: OutputNodeModel,
        inputs: [InputNodeModel],
        maxOutPairs: Int,
        usedLefts: Set<UInt16>
    ) -> some View {
        let m = store.meter(forLeftChannel: output.channels)
        let hold = store.peakHoldDb[output.channels] ?? -120
        return GroupBox {
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 6) {
                    Label(
                        output.name,
                        systemImage: output.is_primary ? "hifispeaker.2" : "waveform.path.ecg"
                    )
                    .font(.callout.weight(.medium))
                    Spacer()
                    Toggle(
                        "Bypass",
                        isOn: Binding(
                            get: { output.bypassed },
                            set: { store.setOutputBypass(outputId: output.id, bypassed: $0) }
                        )
                    )
                    .toggleStyle(.button)
                    .controlSize(.mini)
                    .tint(output.bypassed ? .orange : .secondary)

                    if !output.is_primary {
                        Button {
                            store.removeSecondaryOutput(id: output.id)
                        } label: {
                            Image(systemName: "xmark")
                                .font(.caption2)
                                .foregroundStyle(.secondary)
                        }
                        .buttonStyle(.plain)
                        .help("Remove secondary output")
                        .accessibilityLabel("Remove \(output.name)")
                    }
                }

                if maxOutPairs > 1 {
                    Picker(
                        "Channel Pair",
                        selection: Binding(
                            get: { output.channels },
                            set: { store.setOutputChannels(outputId: output.id, leftChannel: $0) }
                        )
                    ) {
                        ForEach(0..<min(maxOutPairs, 8), id: \.self) { pairIdx in
                            let left = UInt16(pairIdx * 2)
                            if left == output.channels || !usedLefts.contains(left) {
                                let label =
                                    store.activeDevice?.outputPairLabel(leftChannel: left)
                                    ?? "Outs \(left + 1)/\(left + 2)"
                                Text(label).tag(left)
                            }
                        }
                    }
                    .labelsHidden()
                    .controlSize(.small)
                } else {
                    Text(
                        store.activeDevice?.outputPairLabel(leftChannel: output.channels)
                            ?? "Outs \(output.channels + 1)/\(output.channels + 2)"
                    )
                    .font(.system(.caption, design: .monospaced))
                    .foregroundStyle(.secondary)
                }

                if inputs.count > 1 {
                    HStack(spacing: 6) {
                        ForEach(inputs) { inp in
                            let isRouted = output.sources.contains(inp.id)
                            Toggle(
                                inp.id == "system" ? "System" : "HW In",
                                isOn: Binding(
                                    get: { isRouted },
                                    set: {
                                        store.setOutputSource(
                                            outputId: output.id,
                                            inputId: inp.id,
                                            enabled: $0
                                        )
                                    }
                                )
                            )
                            .toggleStyle(.button)
                            .controlSize(.mini)
                        }
                    }
                }

                if output.is_primary {
                    DeviceVolumeView(store: store)
                }

                MeterBarView(
                    peakDb: m?.peak_dbfs ?? -120,
                    peakHoldDb: hold,
                    lufsShort: m?.lufs_short ?? -120,
                    onResetHold: { store.resetPeakHold(leftChannel: output.channels) }
                )
            }
            .padding(4)
        }
    }

    private func firstAvailablePair(maxPairs: Int, used: Set<UInt16>) -> UInt16? {
        let cap = min(maxPairs, 8)
        for pairIdx in 1..<cap {
            let left = UInt16(pairIdx * 2)
            if !used.contains(left) { return left }
        }
        return nil
    }
}
