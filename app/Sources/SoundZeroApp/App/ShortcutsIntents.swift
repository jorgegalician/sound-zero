import AppIntents

/// Actions for the Shortcuts app and Siri (D54). Each one fails with the reason, so an automation
/// stops instead of carrying on as if it had worked.
struct SoundZeroIntentError: Error, CustomLocalizedStringResourceConvertible {
    let text: String
    var localizedStringResource: LocalizedStringResource { "\(text)" }
}

enum SwitchAction: String, AppEnum {
    case on, off, toggle

    static let typeDisplayRepresentation: TypeDisplayRepresentation = "Change"
    static let caseDisplayRepresentations: [SwitchAction: DisplayRepresentation] = [
        .on: "On", .off: "Off", .toggle: "Toggle",
    ]

    func applied(to current: Bool) -> Bool {
        switch self {
        case .on: true
        case .off: false
        case .toggle: !current
        }
    }
}

@MainActor
private func require(_ done: Bool) throws {
    guard !done else { return }
    throw SoundZeroIntentError(text: SoundZeroStore.shared.lastError ?? "Sound Zero could not do that.")
}

/// Names are what the user sees, so a shortcut stays readable and can be typed.
private func named<T>(_ name: String, in items: [T], what: String, _ key: (T) -> String) throws -> T {
    if let hit = items.first(where: { key($0).caseInsensitiveCompare(name) == .orderedSame }) { return hit }
    throw SoundZeroIntentError(text: "Sound Zero has no \(what) named “\(name)”.")
}

struct PresetOptions: DynamicOptionsProvider {
    @MainActor func results() async throws -> [String] {
        ["Default"] + (SoundZeroStore.shared.state?.presets.map(\.name) ?? [])
    }
}

struct RowOptions: DynamicOptionsProvider {
    @MainActor func results() async throws -> [String] {
        SoundZeroStore.shared.state?.outputs.map(\.displayName) ?? []
    }
}

struct InputOptions: DynamicOptionsProvider {
    @MainActor func results() async throws -> [String] { SoundZeroStore.shared.hardwareInputs.map(\.name) }
}

struct DeviceOptions: DynamicOptionsProvider {
    @MainActor func results() async throws -> [String] { SoundZeroStore.shared.outputDevices.map(\.name) }
}

struct AppOptions: DynamicOptionsProvider {
    @MainActor func results() async throws -> [String] { SoundZeroStore.shared.apps.map(\.name) }
}

struct ToggleSoundZeroBypassIntent: AppIntent {
    static let title: LocalizedStringResource = "Toggle Sound Zero Bypass"
    static let description = IntentDescription("Toggles global plug-in bypass in Sound Zero.")

    @MainActor
    func perform() async throws -> some IntentResult {
        let store = SoundZeroStore.shared
        try require(store.setGlobalBypass(!store.globalBypass))
        return .result()
    }
}

struct ApplySoundZeroPresetIntent: AppIntent {
    static let title: LocalizedStringResource = "Apply Sound Zero Preset"
    static let description = IntentDescription("Loads a saved preset (device, routing, buffer, and plug-in chains).")

    @Parameter(title: "Preset Name", optionsProvider: PresetOptions())
    var presetName: String

    static var parameterSummary: some ParameterSummary { Summary("Apply preset \(\.$presetName)") }

    @MainActor
    func perform() async throws -> some IntentResult {
        let store = SoundZeroStore.shared
        if presetName.caseInsensitiveCompare("Default") == .orderedSame {
            try require(store.applyDefaultPreset())
        } else {
            let preset = try named(presetName, in: store.state?.presets ?? [], what: "preset", \.name)
            try require(store.applyPreset(name: preset.name))
        }
        return .result()
    }
}

struct BypassOutputIntent: AppIntent {
    static let title: LocalizedStringResource = "Bypass Plug-ins"
    static let description = IntentDescription("Turns the plug-ins of one output, or all plug-ins, off or on.")

    @Parameter(title: "Bypass", default: .toggle)
    var change: SwitchAction

    @Parameter(title: "Output", description: "Empty means every plug-in.", optionsProvider: RowOptions())
    var output: String?

    static var parameterSummary: some ParameterSummary {
        Summary("Set bypass \(\.$change) for \(\.$output)")
    }

    @MainActor
    func perform() async throws -> some IntentResult {
        let store = SoundZeroStore.shared
        if let output {
            let row = try named(output, in: store.state?.outputs ?? [], what: "output", \.displayName)
            try require(store.setChainBypass(.output(row.id), bypassed: change.applied(to: row.bypassed)))
        } else {
            try require(store.setGlobalBypass(change.applied(to: store.globalBypass)))
        }
        return .result()
    }
}

struct MuteMainIntent: AppIntent {
    static let title: LocalizedStringResource = "Mute Main Output"
    static let description = IntentDescription("Mutes or unmutes the device that Main plays on.")

    @Parameter(title: "Mute", default: .toggle)
    var change: SwitchAction

    static var parameterSummary: some ParameterSummary { Summary("Set Main mute \(\.$change)") }

    @MainActor
    func perform() async throws -> some IntentResult {
        let store = SoundZeroStore.shared
        guard let muted = store.deviceMuted else {
            throw SoundZeroIntentError(text: "This output has no mute control of its own.")
        }
        try require(store.setDeviceMuted(change.applied(to: muted)))
        return .result()
    }
}

struct SwitchInputIntent: AppIntent {
    static let title: LocalizedStringResource = "Turn Input On or Off"
    static let description = IntentDescription("Turns a hardware input on or off. An input that is off is silent everywhere.")

    @Parameter(title: "Change", default: .toggle)
    var change: SwitchAction

    @Parameter(title: "Input", optionsProvider: InputOptions())
    var input: String

    static var parameterSummary: some ParameterSummary { Summary("Turn \(\.$input) \(\.$change)") }

    @MainActor
    func perform() async throws -> some IntentResult {
        let store = SoundZeroStore.shared
        let row = try named(input, in: store.hardwareInputs, what: "input", \.name)
        try require(store.setInputArmed(inputId: row.id, armed: change.applied(to: store.isInputArmed(row))))
        return .result()
    }
}

struct SetMainVolumeIntent: AppIntent {
    static let title: LocalizedStringResource = "Set Main Volume"
    static let description = IntentDescription("Sets the volume of the device that Main plays on.")

    @Parameter(title: "Volume", description: "Percent", inclusiveRange: (0, 100))
    var percent: Int

    static var parameterSummary: some ParameterSummary { Summary("Set Main volume to \(\.$percent)%") }

    @MainActor
    func perform() async throws -> some IntentResult {
        let store = SoundZeroStore.shared
        guard store.activeDevice?.has_volume == true else {
            throw SoundZeroIntentError(text: "This output has no volume control of its own.")
        }
        try require(store.setDeviceVolume(Float(percent) / 100))
        return .result()
    }
}

struct ChooseOutputIntent: AppIntent {
    static let title: LocalizedStringResource = "Choose Output Device"
    static let description = IntentDescription("Moves Main to another connected output device.")

    @Parameter(title: "Device", optionsProvider: DeviceOptions())
    var device: String

    static var parameterSummary: some ParameterSummary { Summary("Play Main on \(\.$device)") }

    @MainActor
    func perform() async throws -> some IntentResult {
        let store = SoundZeroStore.shared
        let target = try named(device, in: store.outputDevices, what: "connected output", \.name)
        try require(store.selectDevice(target.uid))
        return .result()
    }
}

struct SetAppVolumeIntent: AppIntent {
    static let title: LocalizedStringResource = "Set App Volume"
    static let description = IntentDescription("Sets the volume of one app that is playing or starred.")

    @Parameter(title: "App", optionsProvider: AppOptions())
    var app: String

    @Parameter(title: "Volume", description: "Percent", inclusiveRange: (0, 100))
    var percent: Int

    static var parameterSummary: some ParameterSummary { Summary("Set \(\.$app) volume to \(\.$percent)%") }

    @MainActor
    func perform() async throws -> some IntentResult {
        let store = SoundZeroStore.shared
        let row = try named(app, in: store.apps, what: "app in its list", \.name)
        try require(store.setAppVolume(appId: row.id, volume: Float(percent) / 100))
        return .result()
    }
}

struct MuteAppIntent: AppIntent {
    static let title: LocalizedStringResource = "Mute App"
    static let description = IntentDescription("Mutes or unmutes one app that is playing or starred.")

    @Parameter(title: "Mute", default: .toggle)
    var change: SwitchAction

    @Parameter(title: "App", optionsProvider: AppOptions())
    var app: String

    static var parameterSummary: some ParameterSummary { Summary("Set mute \(\.$change) for \(\.$app)") }

    @MainActor
    func perform() async throws -> some IntentResult {
        let store = SoundZeroStore.shared
        let row = try named(app, in: store.apps, what: "app in its list", \.name)
        try require(store.setAppMuted(appId: row.id, muted: change.applied(to: row.muted)))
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
            shortTitle: "Apply Preset",
            systemImageName: "slider.horizontal.3"
        )
    }
}
