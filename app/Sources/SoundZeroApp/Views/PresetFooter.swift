import SwiftUI

/// Shared by Rack, Matrix, Manage presets and Settings.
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
                ui.managingPresets = true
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

/// Checkmark that keeps its space when hidden, so selecting a row never moves its name.
struct SelectionMark: View {
    let selected: Bool

    var body: some View {
        CheckmarkGlyph()
            .stroke(style: StrokeStyle(lineWidth: 1.8, lineCap: .round, lineJoin: .round))
            .frame(width: 13, height: 13)
            .foregroundStyle(Palette.tx)
            .opacity(selected ? 1 : 0)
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
                SelectionMark(selected: checked)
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
