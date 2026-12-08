import AppIntents

/// Native macOS Shortcuts integration (`AppIntents`) for presets and bypass.
struct ToggleSoundZeroBypassIntent: AppIntent {
    static let title: LocalizedStringResource = "Toggle Sound Zero Bypass"
    static let description = IntentDescription("Toggles global plug-in bypass in Sound Zero.")

    @MainActor
    func perform() async throws -> some IntentResult {
        let store = SoundZeroStore.shared
        store.setGlobalBypass(!store.globalBypass)
        return .result()
    }
}

struct ApplySoundZeroPresetIntent: AppIntent {
    static let title: LocalizedStringResource = "Apply Sound Zero Chain Preset"
    static let description = IntentDescription("Loads a saved plug-in chain preset on an output.")

    @Parameter(title: "Preset Name")
    var presetName: String

    @MainActor
    func perform() async throws -> some IntentResult {
        SoundZeroStore.shared.applyPreset(name: presetName, outputId: "primary")
        return .result()
    }
}

struct SoundZeroShortcuts: AppShortcutsProvider {
    static var appShortcuts: [AppShortcut] {
        AppShortcut(
            intent: ToggleSoundZeroBypassIntent(),
            phrases: ["Toggle bypass in \(.applicationName)"],
            shortTitle: "Toggle Bypass",
            systemImageName: "waveform.slash"
        )
        AppShortcut(
            intent: ApplySoundZeroPresetIntent(),
            phrases: ["Apply preset in \(.applicationName)"],
            shortTitle: "Apply Chain Preset",
            systemImageName: "slider.horizontal.3"
        )
    }
}
