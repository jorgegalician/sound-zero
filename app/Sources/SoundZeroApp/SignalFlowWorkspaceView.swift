import SwiftUI

/// Compact horizontal left-to-right signal-flow workspace (Inputs -> Signal Chains -> Outputs).
/// Adaptive Light & Dark mode using native macOS 15+ materials and controls.
struct SignalFlowWorkspaceView: View {
    @Bindable var store: SoundZeroStore
    @State private var pluginPickerOutputId: String?
    @State private var pluginSearchQuery = ""
    @State private var showingSavePreset = false
    @State private var secondaryLeftCh: UInt16 = 4
    @State private var hwInputLeftCh: UInt16 = 0

    var body: some View {
        VStack(spacing: 0) {
            headerBar
            Divider()
            if !store.isConsentGranted {
                firstRunConsentBanner
                Divider()
            } else if let err = store.lastError {
                driverErrorBanner(err)
                Divider()
            }
            ScrollView {
                HStack(alignment: .top, spacing: 18) {
                    inputsColumn
                        .frame(width: 210)
                    Image(systemName: "chevron.right")
                        .foregroundStyle(.tertiary)
                        .padding(.top, 44)
                    ChainRailView(
                        store: store,
                        pluginPickerOutputId: $pluginPickerOutputId,
                        pluginSearchQuery: $pluginSearchQuery
                    )
                    .frame(maxWidth: .infinity)
                    Image(systemName: "chevron.right")
                        .foregroundStyle(.tertiary)
                        .padding(.top, 44)
                    outputsColumn
                        .frame(width: 230)
                }
                .padding(20)
            }
            if let note = store.lastStatusNote {
                Divider()
                HStack {
                    Image(systemName: "info.circle")
                        .foregroundStyle(.secondary)
                    Text(note)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                    Spacer()
                }
                .padding(.horizontal, 16)
                .padding(.vertical, 6)
                .background(.bar)
            }
        }
        .sheet(isPresented: $showingSavePreset) {
            SavePresetSheet(store: store, isPresented: $showingSavePreset)
        }
        .popover(
            isPresented: Binding(
                get: { pluginPickerOutputId != nil },
                set: { if !$0 { pluginPickerOutputId = nil } }
            )
        ) {
            PluginBrowserPopover(
                store: store,
                query: $pluginSearchQuery,
                outputId: $pluginPickerOutputId
            )
        }
    }

    private var headerBar: some View {
        HStack(spacing: 12) {
            statusBadge
            Divider().frame(height: 18)

            Menu {
                if let presets = store.state?.presets, !presets.isEmpty {
                    ForEach(presets) { preset in
                        Button(preset.name) {
                            store.applyPreset(name: preset.name, outputId: "primary")
                        }
                    }
                    Divider()
                }
                Button("Save Current Chain as Preset…") {
                    showingSavePreset = true
                }
            } label: {
                Label("Presets", systemImage: "slider.horizontal.3")
            }
            .menuStyle(.borderlessButton)
            .fixedSize()

            Picker(
                "Device",
                selection: Binding(
                    get: { store.state?.selected_device_uid ?? "" },
                    set: { uid in
                        if store.isConsentGranted {
                            store.selectDevice(uid)
                        } else {
                            store.grantConsentAndStart(deviceUid: uid, claimSystemOutput: true)
                        }
                    }
                )
            ) {
                ForEach(store.outputDevices) { dev in
                    Text(dev.name).tag(dev.uid)
                }
            }
            .labelsHidden()
            .frame(maxWidth: 210)

            Picker(
                "Buffer",
                selection: Binding(
                    get: { store.state?.buffer_frames ?? 64 },
                    set: { store.setBufferFrames($0) }
                )
            ) {
                ForEach([32 as UInt32, 64, 128, 256, 512], id: \.self) { f in
                    Text("\(f) smp").tag(f)
                }
            }
            .labelsHidden()
            .frame(width: 88)

            Spacer()

            Text(
                String(
                    format: "%.0f kHz · %.1f ms",
                    store.telemetry.sample_rate / 1000.0,
                    store.telemetry.addedLatencyMs
                )
            )
            .font(.system(.callout, design: .monospaced))
            .foregroundStyle(.secondary)

            Toggle(
                isOn: Binding(
                    get: { store.globalBypass },
                    set: { store.setGlobalBypass($0) }
                )
            ) {
                Label(
                    store.globalBypass ? "Bypassed" : "Bypass",
                    systemImage: store.globalBypass ? "pause.circle.fill" : "power"
                )
            }
            .toggleStyle(.button)
            .tint(store.globalBypass ? .orange : .accentColor)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .background(.bar)
    }

    private var statusBadge: some View {
        let (label, icon, color): (String, String, Color) = {
            if !store.isConsentGranted {
                return ("Standby", "circle.dashed", .secondary)
            }
            if let err = store.lastError {
                let title = err.lowercased().contains("busy") ? "Driver Busy" : "Driver Error"
                return (title, "exclamationmark.triangle.fill", .orange)
            }
            if store.globalBypass {
                return ("Bypassed", "pause.circle.fill", .orange)
            }
            if store.telemetry.driver_holding {
                return ("Active", "checkmark.circle.fill", .green)
            }
            return ("Connecting", "arrow.triangle.2.circlepath", .yellow)
        }()
        return Label(label, systemImage: icon)
            .font(.callout.weight(.medium))
            .foregroundStyle(color)
    }

    private func driverErrorBanner(_ message: String) -> some View {
        HStack(spacing: 10) {
            Image(systemName: "exclamationmark.triangle.fill")
                .foregroundStyle(.orange)
            Text(message)
                .font(.callout)
                .foregroundStyle(.primary)
            Spacer()
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 9)
        .background(.orange.opacity(0.12))
    }

    private var firstRunConsentBanner: some View {
        HStack {
            Image(systemName: "speaker.wave.2.circle")
                .font(.title2)
                .foregroundStyle(.tint)
            VStack(alignment: .leading, spacing: 2) {
                Text("Sound Zero has not claimed macOS system audio yet.")
                    .font(.callout.weight(.semibold))
                Text("Choose your output interface and confirm to start low-latency routing.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            Spacer()
            if let first = store.outputDevices.first(where: { !$0.is_built_in })
                ?? store.outputDevices.first
            {
                Button("Enable on \(first.name)") {
                    store.grantConsentAndStart(deviceUid: first.uid, claimSystemOutput: true)
                }
                .buttonStyle(.borderedProminent)
            }
        }
        .padding(14)
        .background(.regularMaterial)
    }

    private var inputsColumn: some View {
        let hwInput = store.state?.inputs.first(where: { $0.id != "system" })
        let maxInPairs = max(1, Int((store.activeDevice?.input_channels ?? 2) / 2))
        return VStack(alignment: .leading, spacing: 12) {
            Text("INPUTS")
                .font(.caption.weight(.semibold))
                .foregroundStyle(.secondary)

            GroupBox {
                VStack(alignment: .leading, spacing: 6) {
                    Label("System Audio", systemImage: "macbook")
                        .font(.callout.weight(.medium))
                    Text("Sound Zero Virtual Output")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(4)
            }

            GroupBox {
                VStack(alignment: .leading, spacing: 8) {
                    Toggle(
                        isOn: Binding(
                            get: { hwInput != nil },
                            set: { enabled in
                                store.setHardwareInput(
                                    enabled: enabled,
                                    leftChannel: hwInputLeftCh,
                                    name: "Interface In \(hwInputLeftCh + 1)/\(hwInputLeftCh + 2)"
                                )
                            }
                        )
                    ) {
                        Label("Hardware Input", systemImage: "mic")
                            .font(.callout.weight(.medium))
                    }
                    if maxInPairs > 0 {
                        Picker("Input Pair", selection: $hwInputLeftCh) {
                            ForEach(0..<min(maxInPairs, 8), id: \.self) { pairIdx in
                                let left = UInt16(pairIdx * 2)
                                let label =
                                    store.activeDevice?.inputPairLabel(leftChannel: left)
                                    ?? "In \(left + 1)/\(left + 2)"
                                Text(label).tag(left)
                            }
                        }
                        .labelsHidden()
                        .onChange(of: hwInputLeftCh) { _, newVal in
                            if hwInput != nil {
                                store.setHardwareInput(
                                    enabled: true,
                                    leftChannel: newVal,
                                    name: store.activeDevice?.inputPairLabel(leftChannel: newVal)
                                        ?? "Interface In \(newVal + 1)/\(newVal + 2)"
                                )
                            }
                        }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(4)
            }
        }
    }

    private var outputsColumn: some View {
        let secondary = store.state?.outputs.first(where: { !$0.is_primary })
        let maxOutPairs = max(1, Int((store.activeDevice?.output_channels ?? 2) / 2))
        return VStack(alignment: .leading, spacing: 12) {
            Text("OUTPUTS")
                .font(.caption.weight(.semibold))
                .foregroundStyle(.secondary)

            ForEach(store.state?.outputs ?? []) { output in
                let m = store.meter(forLeftChannel: output.channels)
                GroupBox {
                    VStack(alignment: .leading, spacing: 8) {
                        HStack {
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
                        }
                        Text(
                            store.activeDevice?.outputPairLabel(leftChannel: output.channels)
                                ?? "Outs \(output.channels + 1)/\(output.channels + 2)"
                        )
                        .font(.system(.caption, design: .monospaced))
                        .foregroundStyle(.secondary)
                        MeterBarView(
                            peakDb: m?.peak_dbfs ?? -120,
                            lufsShort: m?.lufs_short ?? -120
                        )
                    }
                    .padding(4)
                }
            }

            GroupBox {
                VStack(alignment: .leading, spacing: 8) {
                    Toggle(
                        isOn: Binding(
                            get: { secondary != nil },
                            set: { enabled in
                                store.setSecondaryOutput(
                                    enabled: enabled,
                                    leftChannel: secondaryLeftCh,
                                    name: "Secondary \(secondaryLeftCh + 1)/\(secondaryLeftCh + 2)"
                                )
                            }
                        )
                    ) {
                        Text("Secondary Output")
                            .font(.callout.weight(.medium))
                    }
                    if maxOutPairs > 1 {
                        Picker("Pair", selection: $secondaryLeftCh) {
                            ForEach(1..<min(maxOutPairs, 8), id: \.self) { pairIdx in
                                let left = UInt16(pairIdx * 2)
                                let label =
                                    store.activeDevice?.outputPairLabel(leftChannel: left)
                                    ?? "Outs \(left + 1)/\(left + 2)"
                                Text(label).tag(left)
                            }
                        }
                        .labelsHidden()
                        .onChange(of: secondaryLeftCh) { _, newVal in
                            if secondary != nil {
                                store.setSecondaryOutput(
                                    enabled: true,
                                    leftChannel: newVal,
                                    name: "Secondary \(newVal + 1)/\(newVal + 2)"
                                )
                            }
                        }
                    }
                }
                .padding(4)
            }
        }
    }
}
