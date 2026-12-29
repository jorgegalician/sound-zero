import Foundation

/// `sz_model::ChainOwner` on the wire.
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

    @discardableResult
    func selectDevice(_ uid: String) -> Bool {
        cancelBluetoothConnect()
        return dispatch(["cmd": "SelectDevice", "device_uid": uid])
    }

    func setBufferFrames(_ frames: UInt32) {
        dispatch(["cmd": "SetBufferFrames", "frames": frames])
    }

    @discardableResult
    func setDeviceVolume(_ scalar: Float) -> Bool {
        dispatch(["cmd": "SetDeviceVolume", "scalar": min(max(scalar, 0), 1)])
    }

    @discardableResult
    func setDeviceMuted(_ muted: Bool) -> Bool {
        dispatch(["cmd": "SetDeviceMute", "muted": muted])
    }

    @discardableResult
    func setGlobalBypass(_ bypassed: Bool) -> Bool {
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
    func addHardwareInput(
        id: String = "in-\(UUID().uuidString.prefix(8).lowercased())", leftChannel: UInt16, name: String,
        device: InputDeviceModel? = nil
    ) -> String? {
        let added = dispatch([
            "cmd": "AddHardwareInput", "id": id, "left_channel": leftChannel, "name": name,
            "device": device?.json ?? NSNull(),
        ])
        if added {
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

    /// Moves an input to a pair of another device and names it after that one.
    @discardableResult
    func setInputDevice(inputId: String, to choice: InputChoice) -> Bool {
        dispatch([
            "cmd": "SetInputDevice", "input_id": inputId, "name": choice.inputName,
            "left_channel": choice.left, "device": choice.device?.json ?? NSNull(),
        ])
    }

    /// An input that is not armed is silent everywhere, whatever preset loads (D51).
    @discardableResult
    func setInputArmed(inputId: String, armed: Bool) -> Bool {
        dispatch(["cmd": "SetInputArm", "input_id": inputId, "armed": armed])
    }

    func setInputSendChannels(inputId: String, leftChannel: UInt16) {
        dispatch(["cmd": "SetInputSendChannels", "input_id": inputId, "left_channel": leftChannel])
    }

    func setInputMonitorMode(inputId: String, mode: MonitorModeModel) {
        dispatch(["cmd": "SetInputMonitorMode", "input_id": inputId, "mode": mode.rawValue])
    }

    /// `nil` disconnects the input from that target.
    func setGain(_ target: MixTarget, inputId: String, gain: RouteGainModel?) {
        switch (target, gain) {
        case (.inputDevice, _):
            dispatch(["cmd": "SetInputSendGain", "input_id": inputId, "gain": gain?.jsonValue ?? NSNull()])
        case (.output(let out), let gain?):
            setRouteGain(outputId: out.id, inputId: inputId, gain: gain)
        case (.output(let out), nil):
            setOutputSource(outputId: out.id, inputId: inputId, enabled: false)
        }
    }

    /// The row Chain power icon: skips that node's own plug-ins.
    @discardableResult
    func setChainBypass(_ chain: ChainRef, bypassed: Bool) -> Bool {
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

    /// A blank name goes back to the plug-in's own.
    func renamePlugin(_ chain: ChainRef, index: Int, nickname: String) {
        dispatch([
            "cmd": "RenamePluginSlot", "chain": chain.json, "slot_index": index, "nickname": nickname,
        ])
    }

    func setPluginFavorite(_ pluginId: String, favorite: Bool) {
        dispatch(["cmd": "SetPluginFavorite", "plugin_id": pluginId, "favorite": favorite])
    }

    func openPluginEditor(_ chain: ChainRef, index: Int) {
        dispatch(["cmd": "OpenPluginEditor", "chain": chain.json, "slot_index": index])
    }

    @discardableResult
    func setAppVolume(appId: String, volume: Float) -> Bool {
        dispatch(["cmd": "SetAppVolume", "app_id": appId, "volume": min(max(volume, 0), 1)])
    }

    @discardableResult
    func setAppMuted(appId: String, muted: Bool) -> Bool {
        dispatch(["cmd": "SetAppMuted", "app_id": appId, "muted": muted])
    }

    func setAppFavorite(appId: String, favorite: Bool) {
        dispatch(["cmd": "SetAppFavorite", "app_id": appId, "favorite": favorite])
    }

    func unblockPlugin(_ pluginId: String) {
        dispatch(["cmd": "UnblockPlugin", "plugin_id": pluginId])
    }

    func setKeepHeadphonesHq(_ keep: Bool) {
        dispatch(["cmd": "SetKeepHeadphonesHq", "keep": keep])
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

    // MARK: - Presets (full audio/routing config + legacy chain presets + protected Default)

    /// Applies the built-in protected Default (clears Main's plug-in chain and chain bypass only).
    @discardableResult
    func applyDefaultPreset() -> Bool {
        guard dispatch(["cmd": "ClearOutputChain", "output_id": "primary"]) else { return false }
        selectedPreset = Self.defaultPresetSentinel
        return true
    }

    /// The preset that loads by itself when audio moves to this device; `nil` for none (D52).
    func setDevicePreset(uid: String, name: String, preset: DevicePresetModel?) {
        dispatch([
            "cmd": "SetDevicePreset", "device_uid": uid, "device_name": name,
            "preset": preset?.jsonValue ?? NSNull(),
        ])
    }

    @discardableResult
    func applyPreset(name: String) -> Bool {
        let targetPreset = state?.presets.first(where: { $0.name == name })
        guard dispatch(["cmd": "ApplyChainPreset", "name": name, "output_id": "primary"]) else {
            return false
        }
        selectedPreset = name
        // If the preset targets a paired-but-unconnected Bluetooth output, initiate connection.
        if isConsentGranted,
           let savedUid = targetPreset?.config?.selected_device_uid,
           state?.selected_device_uid != savedUid,
           let addr = BluetoothAudioPolicy.coreAudioBluetoothAddress(uid: savedUid),
           let bt = connectableBluetoothDevices.first(where: { $0.address == addr }) {
            connectBluetoothDevice(bt)
        }
        return true
    }

    /// Saves the full live audio & routing configuration (with plug-in states) under `name`,
    /// replacing any existing preset of that name.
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

    /// Re-syncs the active preset marker when `szctl` / Stream Deck switches presets externally.
    func syncSelectedPresetForExternalChange(_ next: AppStateModel) {
        let connected = Set(outputDevices.map(\.uid))
        if let sel = selectedPreset, sel != Self.defaultPresetSentinel,
           let current = next.presets.first(where: { $0.name == sel }),
           PresetMatchPolicy.matches(current, state: next, connectedDeviceUids: connected, ignoreMissingDevice: true) {
            return
        }
        if DevicePresetPolicy.assigned(next) == .standard,
           next.outputs.first(where: \.is_primary)?.chain.isEmpty == true {
            selectedPreset = Self.defaultPresetSentinel
            return
        }
        if let matched = next.presets.first(where: {
            PresetMatchPolicy.matches($0, state: next, connectedDeviceUids: connected, ignoreMissingDevice: false)
        }) {
            selectedPreset = matched.name
        }
    }

    var isDefaultPresetSelected: Bool {
        if selectedPreset == Self.defaultPresetSentinel { return true }
        guard let state else { return true }
        let chain = state.outputs.first(where: \.is_primary)?.chain ?? []
        if let sel = selectedPreset, state.presets.contains(where: { $0.name == sel }) {
            return false
        }
        let connected = Set(outputDevices.map(\.uid))
        return chain.isEmpty && !state.presets.contains(where: {
            PresetMatchPolicy.matches($0, state: state, connectedDeviceUids: connected, ignoreMissingDevice: false)
        })
    }

    /// `nil` when Default or Unsaved is active.
    var currentPreset: String? {
        guard let state else { return nil }
        if selectedPreset == Self.defaultPresetSentinel { return nil }
        if let sel = selectedPreset, state.presets.contains(where: { $0.name == sel }) {
            return sel
        }
        let connected = Set(outputDevices.map(\.uid))
        return state.presets.first(where: {
            PresetMatchPolicy.matches($0, state: state, connectedDeviceUids: connected, ignoreMissingDevice: false)
        })?.name
    }

    /// Display label in the footer (`Default`, saved preset name, or `Unsaved`).
    var presetDisplayName: String {
        if let currentPreset { return currentPreset }
        if isDefaultPresetSelected { return "Default" }
        return "Unsaved"
    }

    /// Live state no longer matches the selected preset (or Default with non-empty Main chain).
    var presetHasChanges: Bool {
        guard let state else { return false }
        let connected = Set(outputDevices.map(\.uid))
        if let name = currentPreset,
           let preset = state.presets.first(where: { $0.name == name }) {
            return !PresetMatchPolicy.matches(
                preset,
                state: state,
                connectedDeviceUids: connected,
                ignoreMissingDevice: true
            )
        }
        let chain = state.outputs.first(where: \.is_primary)?.chain ?? []
        return !chain.isEmpty
    }
}
