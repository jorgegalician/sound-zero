import AppKit
import CSoundZeroFFI
import Foundation
import Observation

@MainActor
@Observable
final class SoundZeroStore {
    static let shared = SoundZeroStore()

    var state: AppStateModel?
    var activeDeviceUid: String?
    var devices: [DeviceModel] = []
    var deviceVolume: Float?
    var telemetry: TelemetryModel = .empty
    var meters: [MeterModel] = []
    var pluginCatalog: [PluginCatalogItem] = []
    var lastStatusNote: String?
    var lastError: String?
    var driverInstalled: Bool = true
    var peakHoldDb: [UInt16: Float] = [:]

    private var handle: OpaquePointer?
    private var timer: Timer?
    private var peakHoldTimestamps: [UInt16: Date] = [:]
    private var fullPluginCatalog: [PluginCatalogItem] = []
    private var pluginQuery = ""
    private var catalogLoad: Task<Void, Never>?
    private var searchDebounce: Task<Void, Never>?

    private init() {
        handle = sz_app_new()
        tick()
        timer = Timer.scheduledTimer(withTimeInterval: 0.05, repeats: true) { [weak self] _ in
            Task { @MainActor in
                self?.tick()
            }
        }
        timer?.tolerance = 0.005
    }

    func shutdown() {
        timer?.invalidate()
        timer = nil
        if let h = handle {
            sz_app_free(h)
            handle = nil
        }
    }

    func tick() {
        guard let h = handle, let ptr = sz_app_tick_json(h) else { return }
        defer { sz_string_free(ptr) }
        let json = String(cString: ptr)
        guard let data = json.data(using: .utf8) else { return }
        do {
            let payload = try JSONDecoder().decode(TickPayloadModel.self, from: data)
            // Only assign what changed: every @Observable write invalidates dependent views.
            if let newState = payload.state { state = newState }
            if let newDevices = payload.devices { devices = newDevices }
            if deviceVolume != payload.device_volume { deviceVolume = payload.device_volume }
            if activeDeviceUid != payload.active_device_uid { activeDeviceUid = payload.active_device_uid }
            if lastError != payload.last_error { lastError = payload.last_error }
            if driverInstalled != payload.driver_installed { driverInstalled = payload.driver_installed }
            telemetry = payload.telemetry
            meters = payload.meters
            updatePeakHolds(payload.meters)
            if let ev = payload.recovery_events.last, ev != lastStatusNote {
                lastStatusNote = ev
            }
            if payload.quit_requested == true {
                shutdown()
                NSApp.terminate(nil)
            }
        } catch {
            lastError = "State decode error: \(error.localizedDescription)"
        }
    }

    @discardableResult
    func dispatch(_ payload: [String: Any]) -> Bool {
        guard let h = handle,
              let data = try? JSONSerialization.data(withJSONObject: payload),
              let str = String(data: data, encoding: .utf8) else {
            return false
        }
        let rc = str.withCString { sz_app_dispatch_json(h, $0) }
        tick()
        return rc == 0
    }

    /// Scans installed AU/VST3 plug-ins once per picker opening, off the Main thread.
    func refreshPluginCatalog() {
        pluginQuery = ""
        catalogLoad?.cancel()
        catalogLoad = Task { [weak self] in
            let items = await Task.detached(priority: .userInitiated) {
                Self.loadPluginCatalog()
            }.value
            guard let self, !Task.isCancelled else { return }
            self.fullPluginCatalog = items
            self.applyPluginFilter()
        }
    }

    /// Debounced in-memory filter over the cached catalog (no disk scan per keystroke).
    func searchPlugins(filter: String) {
        pluginQuery = filter
        searchDebounce?.cancel()
        searchDebounce = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(120))
            guard !Task.isCancelled else { return }
            self?.applyPluginFilter()
        }
    }

    private func applyPluginFilter() {
        let q = pluginQuery.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        pluginCatalog = q.isEmpty
            ? fullPluginCatalog
            : fullPluginCatalog.filter {
                $0.name.lowercased().contains(q) || $0.vendor.lowercased().contains(q)
            }
    }

    private nonisolated static func loadPluginCatalog() -> [PluginCatalogItem] {
        guard let ptr = sz_app_list_plugins_json(nil) else { return [] }
        defer { sz_string_free(ptr) }
        let json = String(cString: ptr)
        guard let data = json.data(using: .utf8),
              let items = try? JSONDecoder().decode([PluginCatalogItem].self, from: data)
        else { return [] }
        return items
    }

    func meter(forLeftChannel left: UInt16) -> MeterModel? {
        meters.first(where: { $0.left_channel == left })
    }

    var outputDevices: [DeviceModel] {
        devices.filter { $0.output_channels >= 2 }
    }

    var activeDevice: DeviceModel? {
        devices.first(where: { $0.uid == (activeDeviceUid ?? state?.selected_device_uid) })
    }

    var isConsentGranted: Bool {
        state?.consent == "Granted"
    }

    var globalBypass: Bool {
        state?.global_bypass ?? false
    }

    func grantConsentAndStart(deviceUid: String, claimSystemOutput: Bool = true) {
        dispatch([
            "cmd": "GrantConsentAndStart",
            "device_uid": deviceUid,
            "claim_system_output": claimSystemOutput,
        ])
    }

    func selectDevice(_ uid: String) {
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

    func setOutputBypass(outputId: String, bypassed: Bool) {
        dispatch(["cmd": "SetOutputBypass", "output_id": outputId, "bypassed": bypassed])
    }

    func setSecondaryOutput(enabled: Bool, leftChannel: UInt16, name: String) {
        dispatch([
            "cmd": "SetSecondaryOutput",
            "enabled": enabled,
            "left_channel": leftChannel,
            "name": name,
        ])
    }

    func setHardwareInput(enabled: Bool, leftChannel: UInt16, name: String) {
        dispatch([
            "cmd": "SetHardwareInput",
            "enabled": enabled,
            "left_channel": leftChannel,
            "name": name,
        ])
    }

    func addPlugin(outputId: String, item: PluginCatalogItem) {
        var cmd: [String: Any] = [
            "cmd": "AddPluginSlot",
            "output_id": outputId,
            "plugin_id": item.id,
            "display_name": item.name,
            "format": item.format,
        ]
        if !item.bundle_path.isEmpty {
            cmd["bundle_path"] = item.bundle_path
        }
        dispatch(cmd)
    }

    func removePlugin(outputId: String, index: Int) {
        dispatch(["cmd": "RemovePluginSlot", "output_id": outputId, "slot_index": index])
    }

    func togglePluginBypass(outputId: String, index: Int) {
        dispatch(["cmd": "TogglePluginSlotBypass", "output_id": outputId, "slot_index": index])
    }

    func movePlugin(outputId: String, from: Int, to: Int) {
        dispatch([
            "cmd": "MovePluginSlot", "output_id": outputId, "from_index": from, "to_index": to,
        ])
    }

    func openPluginEditor(outputId: String, index: Int) {
        dispatch(["cmd": "OpenPluginEditor", "output_id": outputId, "slot_index": index])
    }

    func savePreset(name: String, outputId: String = "primary") {
        dispatch(["cmd": "SaveChainPreset", "name": name, "output_id": outputId])
    }

    func applyPreset(name: String, outputId: String = "primary") {
        dispatch(["cmd": "ApplyChainPreset", "name": name, "output_id": outputId])
    }

    func deletePreset(name: String) {
        dispatch(["cmd": "DeleteChainPreset", "name": name])
    }

    func duplicatePreset(sourceName: String, newName: String) {
        dispatch([
            "cmd": "DuplicateChainPreset",
            "source_name": sourceName,
            "new_name": newName,
        ])
    }

    func setOutputChannels(outputId: String, leftChannel: UInt16) {
        dispatch([
            "cmd": "SetOutputChannels",
            "output_id": outputId,
            "left_channel": leftChannel,
        ])
    }

    func addSecondaryOutput(id: String, leftChannel: UInt16, name: String) {
        dispatch([
            "cmd": "AddSecondaryOutput",
            "id": id,
            "left_channel": leftChannel,
            "name": name,
        ])
    }

    func removeSecondaryOutput(id: String) {
        dispatch(["cmd": "RemoveSecondaryOutput", "id": id])
    }

    func setOutputSource(outputId: String, inputId: String, enabled: Bool) {
        dispatch([
            "cmd": "SetOutputSource",
            "output_id": outputId,
            "input_id": inputId,
            "enabled": enabled,
        ])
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

    func exportDiagnosticsJson() -> String? {
        guard let h = handle, let ptr = sz_app_diagnostics_json(h) else { return nil }
        defer { sz_string_free(ptr) }
        return String(cString: ptr)
    }

    func resetPeakHold(leftChannel: UInt16) {
        peakHoldDb[leftChannel] = -120
        peakHoldTimestamps[leftChannel] = Date()
    }

    private func updatePeakHolds(_ readings: [MeterModel]) {
        let now = Date()
        for m in readings {
            let cur = peakHoldDb[m.left_channel] ?? -120
            let ts = peakHoldTimestamps[m.left_channel] ?? .distantPast
            if m.peak_dbfs >= cur {
                peakHoldDb[m.left_channel] = m.peak_dbfs
                peakHoldTimestamps[m.left_channel] = now
            } else if now.timeIntervalSince(ts) > 2.0 {
                peakHoldDb[m.left_channel] = max(m.peak_dbfs, cur - 0.8)
            }
        }
    }
}
