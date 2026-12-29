import SwiftUI

/// Speaker toggle shared by Main and the app rows: red and crossed out while muted.
struct MuteButton: View {
    let name: String
    /// `nil` = this output has no mute control, so the button is disabled.
    let muted: Bool?
    var disabledHelp = ""
    let accessibilityId: String
    let onToggle: (Bool) -> Void

    var body: some View {
        let on = muted == true
        Button {
            onToggle(!on)
        } label: {
            Image(systemName: on ? "speaker.slash.fill" : "speaker.wave.2.fill")
                .font(.system(size: 12, weight: .medium))
                .foregroundStyle(on ? Palette.red : muted == nil ? Palette.dim : Color(hex: 0x999999))
                .frame(width: 24, height: 24)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(muted == nil)
        .help(muted == nil ? disabledHelp : on ? "Unmute \(name)" : "Mute \(name)")
        .accessibilityLabel("Mute \(name)")
        .accessibilityAddTraits(.isToggle)
        .accessibilityValue(on ? "On" : "Off")
        .accessibilityIdentifier(accessibilityId)
    }
}

/// Switches a hardware input on or off (D51): a microphone, crossed out while off. Never red,
/// because an input that is off is an ordinary choice.
struct InputSwitch: View {
    let name: String
    let on: Bool
    let id: String
    let onToggle: () -> Void

    var body: some View {
        Button(action: onToggle) {
            Image(systemName: on ? "mic.fill" : "mic.slash.fill")
                .font(.system(size: 13, weight: .medium))
                .foregroundStyle(on ? Palette.tx2 : Palette.faint)
                .frame(width: 24, height: 24)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(on ? "Turn \(name) off everywhere" : "Turn \(name) on")
        .accessibilityLabel("\(name) input")
        .accessibilityAddTraits(.isToggle)
        .accessibilityValue(on ? "On" : "Off")
        .accessibilityIdentifier(AccessibilityID.inputArm(id))
    }
}

/// Main's mute button and volume slider: the output device's own controls (D11, D30). Both are
/// disabled for audio interfaces, whose level lives on the hardware.
struct MainVolumeControl: View {
    let store: SoundZeroStore
    let sliderWidth: CGFloat
    let readoutWidth: CGFloat
    let muteId: String
    let volumeId: String

    var body: some View {
        let device = store.activeDevice
        let name = device?.name ?? "the output device"
        HStack(spacing: 2) {
            MuteButton(
                name: "Main",
                muted: store.deviceMuted,
                disabledHelp: "Mute Main on \(name)",
                accessibilityId: muteId,
                onToggle: { store.setDeviceMuted($0) }
            )
            VolumeSlider(
                value: device?.has_volume == true ? store.deviceVolume : nil,
                disabledHelp: "Set Main volume on \(name)",
                label: "Main volume",
                sliderWidth: sliderWidth,
                readoutWidth: readoutWidth,
                accessibilityId: volumeId,
                muted: store.deviceMuted == true,
                onChange: { store.setDeviceVolume($0) }
            )
        }
    }
}
