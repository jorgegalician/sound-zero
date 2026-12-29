import SwiftUI

/// In-place Manage presets subpanel (no Done button).
/// Selecting a preset applies it and keeps Manage presets open, preserving draft name & focus.
struct ManagePresetsView: View {
    let store: SoundZeroStore
    let ui: PanelState
    @FocusState private var nameFocused: Bool

    private static let deviceWidth: CGFloat = 162
    private static let actionsWidth: CGFloat = 148

    var body: some View {
        let presets = store.state?.presets ?? []
        let activeSaved = store.currentPreset
        let devices = DevicePresetPolicy.choices(
            connected: store.outputDevices.map { ($0.uid, $0.name) },
            assigned: store.state?.device_presets ?? [:]
        )

        VStack(alignment: .leading, spacing: 0) {
            Text("Manage presets")
                .font(SZFont.ui(13, .semibold))
                .foregroundStyle(Palette.tx)
                .padding(.bottom, 12)
                .frame(maxWidth: .infinity, alignment: .leading)
                .overlay(alignment: .bottom) { Hairline(color: Color(hex: 0x2B2B2B)) }
                .accessibilityAddTraits(.isHeader)

            Text("Presets save device, routing, buffer, and plug-ins. Default clears Main’s chain only.")
                .font(SZFont.ui(12))
                .foregroundStyle(Palette.mut)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.vertical, 12)

            HStack(spacing: 8) {
                Text("Preset").frame(maxWidth: .infinity, alignment: .leading)
                Text("Loads with").frame(width: Self.deviceWidth, alignment: .leading)
                    .help("Loads by itself when audio moves to this device")
                Color.clear.frame(width: Self.actionsWidth, height: 1)
            }
            .font(SZFont.ui(11.5))
            .foregroundStyle(Palette.mut)
            .accessibilityHidden(true)

            row(name: "Default", preset: .standard, selected: store.isDefaultPresetSelected, devices: devices) {
                store.applyDefaultPreset()
            } actions: {
                EmptyView()
            }
            ForEach(presets) { preset in
                row(
                    name: preset.name, preset: .saved(preset.name),
                    selected: activeSaved == preset.name, devices: devices
                ) {
                    store.applyPreset(name: preset.name)
                } actions: {
                    Button("Duplicate") {
                        let existing = presets.map(\.name)
                        let copyName = PresetValidationPolicy.uniqueCopyName(from: preset.name, existing: existing)
                        store.duplicatePreset(sourceName: preset.name, newName: copyName)
                    }
                    .buttonStyle(GhostButtonStyle(height: 30))
                    .fixedSize()

                    Button("Delete") { store.deletePreset(name: preset.name) }
                        .buttonStyle(GhostButtonStyle(height: 30))
                        .fixedSize()
                }
            }

            saveRow(presets: presets, activeSaved: activeSaved)
                .padding(.top, 12)

            if let msg = ui.presetValidationMessage {
                Text(msg)
                    .font(SZFont.ui(11.5))
                    .foregroundStyle(Palette.red)
                    .padding(.top, 8)
            }
        }
        .padding(.top, 14)
        .padding(.horizontal, 20)
        .padding(.bottom, 20)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Palette.toolBg)
    }

    private func row(
        name: String, preset: DevicePresetModel, selected: Bool, devices: [DevicePresetPolicy.Choice],
        apply: @escaping () -> Void, @ViewBuilder actions: () -> some View
    ) -> some View {
        HStack(spacing: 8) {
            Button {
                // Keep Manage presets open & retain ui.presetDraftName and keyboard focus!
                apply()
                ui.presetValidationMessage = nil
            } label: {
                HStack(spacing: 8) {
                    SelectionMark(selected: selected)
                    Text(name)
                        .font(SZFont.ui(13, .medium))
                        .foregroundStyle(Palette.tx)
                        .lineLimit(1)
                        .truncationMode(.tail)
                    Spacer(minLength: 0)
                }
                .frame(maxWidth: .infinity, minHeight: 30, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help(name)
            .accessibilityAddTraits(selected ? .isSelected : [])
            .accessibilityIdentifier(AccessibilityID.presetsRow(name))

            deviceMenu(name: name, preset: preset, devices: devices)
            HStack(spacing: 8) { actions() }
                .frame(width: Self.actionsWidth, alignment: .trailing)
        }
        .padding(.vertical, 6)
        .frame(minHeight: 42)
        .overlay(alignment: .bottom) { Hairline(color: Color(hex: 0x2B2B2B)) }
    }

    /// A device loads one preset, so checking it here takes it from the preset that had it.
    private func deviceMenu(
        name: String, preset: DevicePresetModel, devices: [DevicePresetPolicy.Choice]
    ) -> some View {
        let summary = DevicePresetPolicy.summary(devices, preset: preset)
        return Menu {
            Section("Load “\(name)” when audio moves to") {
                ForEach(devices) { device in
                    let other = device.preset.flatMap { $0 == preset ? nil : " (now \($0.title))" } ?? ""
                    Toggle(device.name + other, isOn: Binding(
                        get: { device.preset == preset },
                        set: { store.setDevicePreset(uid: device.uid, name: device.name, preset: $0 ? preset : nil) }
                    ))
                }
            }
        } label: {
            DropdownLabel(text: summary, width: Self.deviceWidth)
        }
        .plainMenu()
        .accessibilityLabel("Devices that load \(name): \(summary)")
        .accessibilityIdentifier(AccessibilityID.presetsDevice(name))
    }

    private func saveRow(presets: [ChainPresetModel], activeSaved: String?) -> some View {
        HStack(spacing: 10) {
            TextField(
                "",
                text: Binding(
                    get: { ui.presetDraftName },
                    set: {
                        ui.presetDraftName = $0
                        ui.presetValidationMessage = nil
                    }
                ),
                prompt: Text("New preset name").foregroundStyle(Palette.dim)
            )
            .textFieldStyle(.plain)
            .font(SZFont.ui(12.5))
            .foregroundStyle(Palette.tx)
            .focused($nameFocused)
            .padding(.horizontal, 10)
            .frame(height: 32)
            .background(RoundedRectangle(cornerRadius: 6).fill(Palette.ctl))
            .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(Palette.ctlBorder, lineWidth: 1))
            .onSubmit { saveAs(presets: presets) }
            .accessibilityLabel("Preset name")
            .accessibilityIdentifier(AccessibilityID.presetsNewName)

            Button("Save as") { saveAs(presets: presets) }
                .buttonStyle(GhostButtonStyle(height: 32))
                .accessibilityIdentifier(AccessibilityID.presetsSaveAs)

            if store.presetHasChanges, let activeSaved {
                Button("Save changes") {
                    store.savePreset(name: activeSaved)
                    ui.presetValidationMessage = nil
                }
                .buttonStyle(GhostButtonStyle(height: 32))
                .accessibilityIdentifier(AccessibilityID.presetsSaveChanges)
            }
        }
    }

    private func saveAs(presets: [ChainPresetModel]) {
        if let err = PresetValidationPolicy.validateNewName(ui.presetDraftName, existing: presets.map(\.name)) {
            ui.presetValidationMessage = err
            nameFocused = true
            return
        }
        let trimmed = ui.presetDraftName.trimmingCharacters(in: .whitespacesAndNewlines)
        if store.savePreset(name: trimmed) {
            ui.presetDraftName = ""
            ui.presetValidationMessage = nil
        }
    }
}
