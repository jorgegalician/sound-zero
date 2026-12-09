import SwiftUI

/// Menu-bar first popover for quick everyday control (status, presets, bypass, meters, quit).
struct MenuBarPopoverView: View {
    @Bindable var store: SoundZeroStore
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                let statusText: String = {
                    if let err = store.lastError {
                        return err.lowercased().contains("busy") ? "Driver Busy" : "Driver Error"
                    }
                    if store.globalBypass { return "Bypassed" }
                    return store.telemetry.driver_holding ? "Sound Zero Active" : "Standby"
                }()
                Label(
                    statusText,
                    systemImage: store.lastError != nil
                        ? "exclamationmark.triangle.fill"
                        : (store.globalBypass ? "pause.circle.fill" : "waveform")
                )
                .font(.headline)
                .foregroundStyle(
                    (store.lastError != nil || store.globalBypass) ? .orange : .primary
                )
                Spacer()
                Text(String(format: "%.1f ms", store.telemetry.addedLatencyMs))
                    .font(.system(.caption, design: .monospaced))
                    .foregroundStyle(.secondary)
            }

            if let err = store.lastError {
                Text(err)
                    .font(.caption)
                    .foregroundStyle(.orange)
            }

            if let primary = store.state?.outputs.first {
                let m = store.meter(forLeftChannel: primary.channels)
                let hold = store.peakHoldDb[primary.channels] ?? -120
                MeterBarView(
                    peakDb: m?.peak_dbfs ?? -120,
                    peakHoldDb: hold,
                    lufsShort: m?.lufs_short ?? -120,
                    onResetHold: { store.resetPeakHold(leftChannel: primary.channels) }
                )
            }

            DeviceVolumeView(store: store)

            Toggle(
                "Bypass All",
                isOn: Binding(
                    get: { store.globalBypass },
                    set: { store.setGlobalBypass($0) }
                )
            )

            if let presets = store.state?.presets, !presets.isEmpty {
                Divider()
                Text("Chain Presets")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)
                ForEach(presets) { preset in
                    Button(preset.name) {
                        store.applyPreset(name: preset.name, outputId: "primary")
                    }
                    .buttonStyle(.plain)
                }
            }

            Divider()
            HStack {
                Button("Open Workspace") {
                    openWindow(id: "workspace")
                    NSApp.activate(ignoringOtherApps: true)
                }
                Spacer()
                Button("Quit") {
                    SoundZeroStore.shared.shutdown()
                    NSApp.terminate(nil)
                }
                .keyboardShortcut("q")
            }
        }
        .padding(14)
        .frame(width: 260)
    }
}
