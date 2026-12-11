import SwiftUI

/// PRESET ▾ · Save (only with unsaved changes) · Bypass all. Presets are chain presets on Main.
struct PresetFooter: View {
    let store: SoundZeroStore
    @State private var naming = false
    @State private var newName = ""
    @FocusState private var nameFocused: Bool

    var body: some View {
        let current = store.currentPreset
        let changed = store.presetHasChanges
        HStack(spacing: 10) {
            Engraved(text: "PRESET")
            if naming {
                nameField
            } else {
                presetMenu(current: current)
                if changed {
                    Button("Save") {
                        if let current { store.savePreset(name: current) } else { startNaming() }
                    }
                    .buttonStyle(LinkButtonStyle())
                    .help(current.map { "Save Main's chain to “\($0)”" } ?? "Save Main's chain as a preset")
                }
            }
            Spacer(minLength: 0)
            Button {
                store.setGlobalBypass(!store.globalBypass)
            } label: {
                HStack(spacing: 7) {
                    PowerIcon(size: 12)
                    Text(store.globalBypass ? "Bypassed" : "Bypass all")
                }
            }
            .buttonStyle(BypassButtonStyle(engaged: store.globalBypass, height: 30))
            .help(store.globalBypass ? "Turn all plug-ins back on" : "Bypass every plug-in")
            .accessibilityAddTraits(store.globalBypass ? .isSelected : [])
        }
        .padding(EdgeInsets(top: 10, leading: 16, bottom: 10, trailing: 12))
        .background(Palette.foot)
        .overlay(alignment: .top) { Hairline(color: Palette.hair2) }
    }

    private func presetMenu(current: String?) -> some View {
        let presets = store.state?.presets ?? []
        return Menu {
            ForEach(presets) { p in
                Toggle(p.name, isOn: Binding(
                    get: { p.name == current },
                    set: { _ in store.applyPreset(name: p.name) }
                ))
            }
            if !presets.isEmpty { Divider() }
            Button("Save as new preset…") { startNaming() }
            if let current {
                Button("Duplicate “\(current)”") {
                    store.duplicatePreset(sourceName: current, newName: uniqueName("\(current) copy"))
                }
                Button("Delete “\(current)”", role: .destructive) { store.deletePreset(name: current) }
            }
        } label: {
            HStack(spacing: 6) {
                Text(current ?? (presets.isEmpty ? "None" : "Unsaved"))
                    .font(SZFont.ui(13, .semibold))
                    .foregroundStyle(current == nil ? Palette.mut : Palette.tx)
                    .lineLimit(1)
                Text("▼").font(.system(size: 7)).foregroundStyle(Palette.dim)
            }
            .contentShape(Rectangle())
        }
        .plainMenu()
        .accessibilityLabel("Preset: \(current ?? "none")")
    }

    private var nameField: some View {
        HStack(spacing: 8) {
            TextField("Preset name", text: $newName)
                .textFieldStyle(.plain)
                .font(SZFont.ui(13))
                .focused($nameFocused)
                .padding(.horizontal, 8)
                .frame(width: 150, height: 26)
                .background(RoundedRectangle(cornerRadius: 6).fill(Palette.well))
                .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(Palette.line, lineWidth: 1))
                .onSubmit(commitName)
                .onExitCommand { naming = false }
            Button("Save", action: commitName)
                .buttonStyle(LinkButtonStyle())
                .disabled(newName.trimmingCharacters(in: .whitespaces).isEmpty)
            Button("Cancel") { naming = false }
                .buttonStyle(LinkButtonStyle(color: Palette.mut))
        }
    }

    private func startNaming() {
        newName = uniqueName("Preset \((store.state?.presets.count ?? 0) + 1)")
        naming = true
        nameFocused = true
    }

    private func commitName() {
        let name = newName.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { return }
        store.savePreset(name: name)
        naming = false
    }

    private func uniqueName(_ base: String) -> String {
        let names = Set((store.state?.presets ?? []).map(\.name))
        var name = base
        var n = 2
        while names.contains(name) {
            name = "\(base) \(n)"
            n += 1
        }
        return name
    }
}
