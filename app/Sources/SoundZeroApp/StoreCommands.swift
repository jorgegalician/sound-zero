import Foundation

/// Which node owns a plug-in chain (`sz_model::ChainOwner` on the wire).
enum ChainRef: Equatable {
    case output(String)
    case input(String)

    var id: String {
        switch self {
        case .output(let id), .input(let id): id
        }
    }

    var json: [String: String] {
        switch self {
        case .output(let id): ["Output": id]
        case .input(let id): ["Input": id]
        }
    }
}

/// Typed wrappers over `sz_app_dispatch_json` (`crates/sz-ffi/src/schema.rs` `UiCommand`).
extension SoundZeroStore {
    func grantConsentAndStart(deviceUid: String) {
        cancelBluetoothConnect()
        dispatch([
            "cmd": "GrantConsentAndStart", "device_uid": deviceUid, "claim_system_output": true,
        ])
    }

    func selectDevice(_ uid: String) {
        cancelBluetoothConnect()
        dispatch(["cmd": "SelectDevice", "device_uid": uid])
    }

    func setBufferFrames(_ frames: UInt32) {
        dispatch(["cmd": "SetBufferFrames", "frames": frames])
    }

    func setDeviceVolume(_ scalar: Float) {
        dispatch(["cmd": "SetDeviceVolume", "scalar": min(max(scalar, 0), 1)])
    }

    func setGlobalBypass(_ bypassed: Bool) {
        dispatch(["cmd": "SetGlobalBypass", "bypassed": bypassed])
    }

    func setOutputChannels(outputId: String, leftChannel: UInt16) {
        dispatch(["cmd": "SetOutputChannels", "output_id": outputId, "left_channel": leftChannel])
    }

    /// New secondary outputs start with Mirror main checked (D13 / Rack + Matrix).
    @discardableResult
    func addSecondaryOutput(id: String, leftChannel: UInt16, name: String) -> Bool {
        dispatch([
            "cmd": "AddSecondaryOutput", "id": id, "left_channel": leftChannel, "name": name,
            "mirror_primary": true,
        ])
    }

    func removeSecondaryOutput(id: String) {
        dispatch(["cmd": "RemoveSecondaryOutput", "id": id])
    }

    func setOutputSource(outputId: String, inputId: String, enabled: Bool) {
        dispatch([
            "cmd": "SetOutputSource", "output_id": outputId, "input_id": inputId,
            "enabled": enabled,
        ])
    }

    func setOutputMirror(outputId: String, mirror: Bool) {
        dispatch(["cmd": "SetOutputMirror", "output_id": outputId, "mirror_primary": mirror])
    }

    func setRouteGain(outputId: String, inputId: String, gain: RouteGainModel) {
        dispatch([
            "cmd": "SetRouteGain", "output_id": outputId, "input_id": inputId,
            "gain": gain.jsonValue,
        ])
    }

    func setOutputMonitorMode(outputId: String, mode: MonitorModeModel) {
        dispatch([
            "cmd": "SetOutputMonitorMode", "output_id": outputId, "mode": mode.rawValue,
        ])
    }

    @discardableResult
    func addHardwareInput(id: String = "in-\(UUID().uuidString.prefix(8).lowercased())", leftChannel: UInt16, name: String) -> String? {
        if dispatch(["cmd": "AddHardwareInput", "id": id, "left_channel": leftChannel, "name": name]) {
            return id
        }
        return nil
    }

    func removeInput(id: String) {
        dispatch(["cmd": "RemoveInput", "id": id])
    }

    func setInputChannels(inputId: String, leftChannel: UInt16) {
        dispatch(["cmd": "SetInputChannels", "input_id": inputId, "left_channel": leftChannel])
    }

    /// The row Chain power icon: skips that node's own plug-ins.
    func setChainBypass(_ chain: ChainRef, bypassed: Bool) {
        switch chain {
        case .output(let id): dispatch(["cmd": "SetOutputBypass", "output_id": id, "bypassed": bypassed])
        case .input(let id): dispatch(["cmd": "SetInputBypass", "input_id": id, "bypassed": bypassed])
        }
    }

    func addPlugin(_ chain: ChainRef, item: PluginCatalogItem) {
        var cmd: [String: Any] = [
            "cmd": "AddPluginSlot", "chain": chain.json, "plugin_id": item.id,
            "display_name": item.name, "format": item.format,
        ]
        if !item.bundle_path.isEmpty {
            cmd["bundle_path"] = item.bundle_path
        }
        dispatch(cmd)
    }

    func removePlugin(_ chain: ChainRef, index: Int) {
        dispatch(["cmd": "RemovePluginSlot", "chain": chain.json, "slot_index": index])
    }

    func togglePluginBypass(_ chain: ChainRef, index: Int) {
        dispatch(["cmd": "TogglePluginSlotBypass", "chain": chain.json, "slot_index": index])
    }

    func movePlugin(_ chain: ChainRef, from: Int, to: Int) {
        dispatch([
            "cmd": "MovePluginSlot", "chain": chain.json, "from_index": from, "to_index": to,
        ])
    }

    func openPluginEditor(_ chain: ChainRef, index: Int) {
        dispatch(["cmd": "OpenPluginEditor", "chain": chain.json, "slot_index": index])
    }

    func setAppVolume(appId: String, volume: Float) {
        dispatch(["cmd": "SetAppVolume", "app_id": appId, "volume": min(max(volume, 0), 1)])
    }

    func setAppMuted(appId: String, muted: Bool) {
        dispatch(["cmd": "SetAppMuted", "app_id": appId, "muted": muted])
    }

    func setAppFavorite(appId: String, favorite: Bool) {
        dispatch(["cmd": "SetAppFavorite", "app_id": appId, "favorite": favorite])
    }

    func unblockPlugin(_ pluginId: String) {
        dispatch(["cmd": "UnblockPlugin", "plugin_id": pluginId])
    }

    func handleSleep() {
        dispatch(["cmd": "HandleSleep"])
    }

    func handleWake() {
        dispatch(["cmd": "HandleWake"])
    }

    func persistLiveState() {
        dispatch(["cmd": "PersistLiveState"])
    }

    // MARK: - Presets (chain presets on Main + protected Default)

    /// Applies the built-in protected Default (clears Main's plug-in chain and chain bypass only).
    func applyDefaultPreset() {
        if dispatch(["cmd": "ClearOutputChain", "output_id": "primary"]) {
            selectedPreset = Self.defaultPresetSentinel
        }
    }

    func applyPreset(name: String) {
        if dispatch(["cmd": "ApplyChainPreset", "name": name, "output_id": "primary"]) {
            selectedPreset = name
        }
    }

    /// Saves Main's live chain (with plug-in state) under `name`, replacing a preset of that name.
    @discardableResult
    func savePreset(name: String) -> Bool {
        if dispatch(["cmd": "SaveChainPreset", "name": name, "output_id": "primary"]) {
            selectedPreset = name
            return true
        }
        return false
    }

    func deletePreset(name: String) {
        if dispatch(["cmd": "DeleteChainPreset", "name": name]), selectedPreset == name {
            selectedPreset = nil
        }
    }

    func duplicatePreset(sourceName: String, newName: String) {
        dispatch(["cmd": "DuplicateChainPreset", "source_name": sourceName, "new_name": newName])
    }

    var isDefaultPresetSelected: Bool {
        if selectedPreset == Self.defaultPresetSentinel { return true }
        guard let state else { return true }
        let chain = state.outputs.first(where: \.is_primary)?.chain ?? []
        if let sel = selectedPreset, state.presets.contains(where: { $0.name == sel }) {
            return false
        }
        return chain.isEmpty && !state.presets.contains(where: { $0.slots.isEmpty })
    }

    /// The active saved preset name, or `nil` when Default or Unsaved is active.
    var currentPreset: String? {
        guard let state else { return nil }
        if selectedPreset == Self.defaultPresetSentinel { return nil }
        if let sel = selectedPreset, state.presets.contains(where: { $0.name == sel }) {
            return sel
        }
        let chain = state.outputs.first(where: \.is_primary)?.chain ?? []
        return state.presets.first(where: { Self.sameChain($0.slots, chain) })?.name
    }

    /// Display label in the footer (`Default`, saved preset name, or `Unsaved`).
    var presetDisplayName: String {
        if let currentPreset { return currentPreset }
        if isDefaultPresetSelected { return "Default" }
        return "Unsaved"
    }

    /// Main's chain no longer matches the selected preset (or Default with non-empty chain).
    var presetHasChanges: Bool {
        guard let state else { return false }
        let chain = state.outputs.first(where: \.is_primary)?.chain ?? []
        if let name = currentPreset,
           let preset = state.presets.first(where: { $0.name == name }) {
            return !Self.sameChain(preset.slots, chain)
        }
        return !chain.isEmpty
    }

    private static func sameChain(_ a: [PluginSlotModel], _ b: [PluginSlotModel]) -> Bool {
        a.count == b.count && zip(a, b).allSatisfy { x, y in
            x.plugin_id == y.plugin_id && x.format == y.format
                && (x.status == "Bypassed") == (y.status == "Bypassed")
        }
    }
}
