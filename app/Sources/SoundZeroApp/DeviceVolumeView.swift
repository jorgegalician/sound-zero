import SwiftUI

/// Volume of the active output device. AirPods, built-in speakers and other consumer outputs
/// move their own hardware volume; audio interfaces keep the slider disabled because their level
/// lives on the hardware (knob or mixer software) and Sound Zero passes audio at full level.
struct DeviceVolumeView: View {
    @Bindable var store: SoundZeroStore

    var body: some View {
        if let device = store.activeDevice {
            let volume = device.has_volume ? store.deviceVolume : nil
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Image(systemName: icon(for: volume))
                        .frame(width: 18)
                        .foregroundStyle(.secondary)
                        .accessibilityHidden(true)
                    Slider(
                        value: Binding(
                            get: { volume ?? 1 },
                            set: { store.setDeviceVolume($0) }
                        ),
                        in: 0...1
                    )
                    .controlSize(.small)
                    .disabled(volume == nil)
                    .accessibilityLabel("\(device.name) volume")
                    Text(volume.map { "\(Int(($0 * 100).rounded()))%" } ?? "—")
                        .font(.system(.caption, design: .monospaced))
                        .foregroundStyle(.secondary)
                        .frame(width: 36, alignment: .trailing)
                }
                if volume == nil {
                    Text("Set the level on \(device.name)")
                        .font(.caption2)
                        .foregroundStyle(.tertiary)
                }
            }
            .help(
                volume == nil
                    ? "\(device.name) has no volume Sound Zero can control. Use its knob or mixer software."
                    : "\(device.name) volume"
            )
        }
    }

    private func icon(for volume: Float?) -> String {
        guard let v = volume else { return "dial.medium" }
        switch v {
        case ..<0.001: return "speaker.slash.fill"
        case ..<0.34: return "speaker.wave.1.fill"
        case ..<0.67: return "speaker.wave.2.fill"
        default: return "speaker.wave.3.fill"
        }
    }
}
