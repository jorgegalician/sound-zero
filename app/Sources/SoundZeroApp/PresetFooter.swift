import SwiftUI

/// Common footer shared by Rack, Matrix, Manage presets, and Settings:
/// `Preset <Name>[*] v` on the left, `Bypass all` / `Bypassed` on the right.
struct PresetFooter: View {
    let store: SoundZeroStore
    let ui: PanelState

    var body: some View {
        let label = store.presetDisplayName + (store.presetHasChanges ? " *" : "")
        HStack(spacing: 12) {
            Button {
                ui.presetPickerOpen.toggle()
            } label: {
                HStack(spacing: 7) {
                    Text("Preset")
                        .font(SZFont.ui(12))
                        .foregroundStyle(Palette.mut)
                    Text(label)
                        .font(SZFont.ui(12.5, .semibold))
                        .foregroundStyle(Palette.tx)
                        .lineLimit(1)
                        .truncationMode(.tail)
                    ChevronDownGlyph()
                        .stroke(style: StrokeStyle(lineWidth: 1.6, lineCap: .round, lineJoin: .round))
                        .frame(width: 11, height: 11)
                        .foregroundStyle(Color(hex: 0xC6C6C6))
                }
                .padding(.horizontal, 7)
                .frame(height: 30)
                .background(
                    RoundedRectangle(cornerRadius: 6)
                        .fill(ui.presetPickerOpen ? Palette.hover : .clear)
                )
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .padding(.leading, -7)
            .accessibilityLabel("Preset: \(label)")
            .accessibilityIdentifier(AccessibilityID.footerPreset)

            Spacer(minLength: 8)

            Button {
                store.setGlobalBypass(!store.globalBypass)
            } label: {
                HStack(spacing: 7) {
                    PowerIcon(size: 13)
                    Text(store.globalBypass ? "Bypassed" : "Bypass all")
                }
            }
            .buttonStyle(GhostButtonStyle(engagedRed: store.globalBypass, height: 30))
            .help(store.globalBypass ? "Turn all plug-ins back on" : "Bypass every plug-in")
            .accessibilityAddTraits(.isToggle)
            .accessibilityValue(store.globalBypass ? "On" : "Off")
            .accessibilityIdentifier(AccessibilityID.footerBypass)
        }
        .padding(.vertical, 10)
        .padding(.horizontal, 16)
        .frame(minHeight: 54)
        .background(Palette.foot)
        .overlay(alignment: .top) { Hairline(color: Palette.line) }
    }
}

/// Compact menu anchored above the footer: Default, saved presets with checkmark, divider, Manage presets….
struct PresetPickerMenu: View {
    let store: SoundZeroStore
    let ui: PanelState

    var body: some View {
        let presets = store.state?.presets ?? []
        let activeSaved = store.currentPreset
        let defaultChecked = store.isDefaultPresetSelected

        VStack(alignment: .leading, spacing: 2) {
            menuItem(
                title: "Default",
                checked: defaultChecked,
                id: AccessibilityID.presetMenuDefault
            ) {
                store.applyDefaultPreset()
                ui.presetPickerOpen = false
                if ui.page != .presets { ui.page = nil }
            }

            ForEach(presets) { preset in
                menuItem(
                    title: preset.name,
                    checked: activeSaved == preset.name,
                    id: AccessibilityID.presetMenuItem(preset.name)
                ) {
                    store.applyPreset(name: preset.name)
                    pruneStaleSelection()
                    ui.presetPickerOpen = false
                    if ui.page != .presets { ui.page = nil }
                }
            }

            Hairline(color: Color(hex: 0x464646))
                .padding(.vertical, 4)
                .padding(.horizontal, 6)

            menuItem(
                title: "Manage presets…",
                checked: false,
                id: AccessibilityID.presetMenuManage
            ) {
                ui.presetPickerOpen = false
                ui.page = .presets
                ui.searchNodeId = nil
                ui.presetValidationMessage = nil
            }
        }
        .padding(5)
        .frame(width: 236)
        .background(RoundedRectangle(cornerRadius: 10).fill(Palette.menuBg))
        .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(Palette.menuBorder, lineWidth: 1))
        .shadow(color: .black.opacity(0.5), radius: 14, y: 6)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Presets")
    }

    private func pruneStaleSelection() {
        guard let state = store.state else { return }
        let nodeIds = Set(state.outputs.map(\.id) + state.inputs.map(\.id))
        if let open = ui.openNodeId, !nodeIds.contains(open) { ui.openNodeId = nil }
        if let search = ui.searchNodeId, !nodeIds.contains(search) { ui.searchNodeId = nil }
        if !state.outputs.contains(where: { $0.id == ui.selectedOutputId }) {
            ui.selectedOutputId = state.outputs.first(where: \.is_primary)?.id ?? "primary"
        }
        if !state.inputs.contains(where: { $0.id == ui.selectedSourceId }) {
            ui.selectedSourceId = "system"
        }
    }

    private func menuItem(title: String, checked: Bool, id: String, action: @escaping () -> Void) -> some View {
        MenuRowButton(title: title, checked: checked, id: id, action: action)
    }
}

private struct MenuRowButton: View {
    let title: String
    let checked: Bool
    let id: String
    let action: () -> Void
    @State private var hover = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 8) {
                Group {
                    if checked {
                        CheckmarkGlyph()
                            .stroke(style: StrokeStyle(lineWidth: 1.8, lineCap: .round, lineJoin: .round))
                            .frame(width: 13, height: 13)
                            .foregroundStyle(Palette.tx)
                    } else {
                        Color.clear.frame(width: 13, height: 13)
                    }
                }
                Text(title)
                    .font(SZFont.ui(13, .medium))
                    .foregroundStyle(Palette.tx)
                    .lineLimit(1)
                    .truncationMode(.tail)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 9)
            .padding(.vertical, 6)
            .frame(minHeight: 30)
            .background(RoundedRectangle(cornerRadius: 6).fill(hover ? Color(hex: 0x404040) : .clear))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { hover = $0 }
        .accessibilityAddTraits(checked ? .isSelected : [])
        .accessibilityIdentifier(id)
    }
}

/// In-place Manage presets subpanel (no Done button).
/// Selecting a preset applies it and keeps Manage presets open, preserving draft name & focus.
struct ManagePresetsView: View {
    let store: SoundZeroStore
    let ui: PanelState
    @FocusState private var nameFocused: Bool

    var body: some View {
        let presets = store.state?.presets ?? []
        let activeSaved = store.currentPreset
        let changed = store.presetHasChanges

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

            if presets.isEmpty {
                Text("No saved presets.")
                    .font(SZFont.ui(12))
                    .foregroundStyle(Palette.mut)
                    .padding(.vertical, 8)
            } else {
                ForEach(presets) { preset in
                    let isSelected = activeSaved == preset.name
                    HStack(spacing: 10) {
                        Button {
                            // Keep Manage presets open & retain ui.presetDraftName and keyboard focus!
                            store.applyPreset(name: preset.name)
                            ui.presetValidationMessage = nil
                        } label: {
                            HStack(spacing: 8) {
                                if isSelected {
                                    CheckmarkGlyph()
                                        .stroke(style: StrokeStyle(lineWidth: 1.8, lineCap: .round, lineJoin: .round))
                                        .frame(width: 13, height: 13)
                                        .foregroundStyle(Palette.tx)
                                }
                                Text(preset.name)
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
                        .accessibilityAddTraits(isSelected ? .isSelected : [])
                        .accessibilityIdentifier(AccessibilityID.presetsRow(preset.name))

                        Button("Duplicate") {
                            let existing = presets.map(\.name)
                            let copyName = PresetValidationPolicy.uniqueCopyName(from: preset.name, existing: existing)
                            store.duplicatePreset(sourceName: preset.name, newName: copyName)
                        }
                        .buttonStyle(GhostButtonStyle(height: 30))

                        Button("Delete") {
                            store.deletePreset(name: preset.name)
                        }
                        .buttonStyle(GhostButtonStyle(height: 30))
                    }
                    .padding(.vertical, 6)
                    .frame(minHeight: 42)
                    .overlay(alignment: .bottom) { Hairline(color: Color(hex: 0x2B2B2B)) }
                }
            }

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

                if changed, let activeSaved {
                    Button("Save changes") {
                        store.savePreset(name: activeSaved)
                        ui.presetValidationMessage = nil
                    }
                    .buttonStyle(GhostButtonStyle(height: 32))
                    .accessibilityIdentifier(AccessibilityID.presetsSaveChanges)
                }
            }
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
