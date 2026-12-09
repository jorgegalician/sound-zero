import AppKit
import CSoundZeroFFI
import Foundation
import Observation

struct DeviceModel: Codable, Identifiable, Hashable {
    let uid: String
    let name: String
    let output_channels: UInt32
    let input_channels: UInt32
    let output_pair_names: [String]
    let input_pair_names: [String]
    let nominal_sample_rate: Double
    let is_default_output: Bool
    let is_built_in: Bool
    var id: String { uid }

    func outputPairLabel(leftChannel: UInt16) -> String {
        let idx = Int(leftChannel / 2)
        if idx < output_pair_names.count {
            return output_pair_names[idx]
        }
        return "Outs \(leftChannel + 1)/\(leftChannel + 2)"
    }

    func inputPairLabel(leftChannel: UInt16) -> String {
        let idx = Int(leftChannel / 2)
        if idx < input_pair_names.count {
            return input_pair_names[idx]
        }
        return "In \(leftChannel + 1)/\(leftChannel + 2)"
    }
}

struct MeterModel: Codable, Identifiable {
    let left_channel: UInt16
    let right_channel: UInt16
    let peak_dbfs: Float
    let lufs_short: Float
    var id: UInt16 { left_channel }
}

struct TelemetryModel: Codable {
    let sample_rate: Double
    let buffer_frames: UInt32
    let applied_safety_frames: UInt32
    let callbacks: UInt64
    let late_callbacks: UInt64
    let driver_holding: Bool
    let driver_io_running: Bool

    static let empty = TelemetryModel(
        sample_rate: 48_000, buffer_frames: 64, applied_safety_frames: 96,
        callbacks: 0, late_callbacks: 0, driver_holding: false, driver_io_running: false
    )

    var addedLatencyMs: Double {
        guard sample_rate > 0 else { return 0 }
        return Double(buffer_frames + applied_safety_frames) * 1000.0 / sample_rate
    }
}

struct PluginSlotModel: Codable, Identifiable {
    let plugin_id: String
    let display_name: String
    let format: String
    let status: String
    let bundle_path: String?
    let state_b64: String?
    var id: String { "\(plugin_id)-\(display_name)" }
}

struct InputNodeModel: Codable, Identifiable {
    let id: String
    let name: String
    let kind: InputKindModel
    let chain: [PluginSlotModel]
}

enum InputKindModel: Codable {
    case system
    case hardware(channels: UInt16)

    enum CodingKeys: String, CodingKey { case Hardware }
    enum HwKeys: String, CodingKey { case channels }

    init(from decoder: Decoder) throws {
        if let single = try? decoder.singleValueContainer(),
           let str = try? single.decode(String.self), str == "System" {
            self = .system
            return
        }
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let hw = try container.nestedContainer(keyedBy: HwKeys.self, forKey: .Hardware)
        self = .hardware(channels: try hw.decode(UInt16.self, forKey: .channels))
    }

    func encode(to encoder: Encoder) throws {
        switch self {
        case .system:
            var c = encoder.singleValueContainer()
            try c.encode("System")
        case .hardware(let channels):
            var c = encoder.container(keyedBy: CodingKeys.self)
            var hw = c.nestedContainer(keyedBy: HwKeys.self, forKey: .Hardware)
            try hw.encode(channels, forKey: .channels)
        }
    }
}

struct OutputNodeModel: Codable, Identifiable {
    let id: String
    let name: String
    let channels: UInt16
    let is_primary: Bool
    let bypassed: Bool
    let sources: [String]
    let chain: [PluginSlotModel]
}

struct ChainPresetModel: Codable, Identifiable {
    let name: String
    let slots: [PluginSlotModel]
    var id: String { name }
}

struct AppStateModel: Codable {
    let schema_version: UInt32
    let consent: String
    let selected_device_uid: String?
    let fallback_device_uid: String?
    let sample_rate: UInt32
    let buffer_frames: UInt32
    let global_bypass: Bool
    let inputs: [InputNodeModel]
    let outputs: [OutputNodeModel]
    let presets: [ChainPresetModel]
    let blocked_plugin_ids: [String]
}

struct TickPayloadModel: Codable {
    let state: AppStateModel
    let active_device_uid: String?
    let devices: [DeviceModel]
    let telemetry: TelemetryModel
    let meters: [MeterModel]
    let recovery_events: [String]
    let last_error: String?
}

struct PluginCatalogItem: Codable, Identifiable {
    let id: String
    let name: String
    let vendor: String
    let format: String
    let bundle_path: String
}

@MainActor
@Observable
final class SoundZeroStore {
    static let shared = SoundZeroStore()

    var state: AppStateModel?
    var activeDeviceUid: String?
    var devices: [DeviceModel] = []
    var telemetry: TelemetryModel = .empty
    var meters: [MeterModel] = []
    var pluginCatalog: [PluginCatalogItem] = []
    var lastStatusNote: String?
    var lastError: String?

    private var handle: OpaquePointer?
    private var timer: Timer?

    private init() {
        handle = sz_app_new()
        tick()
        timer = Timer.scheduledTimer(withTimeInterval: 0.05, repeats: true) { [weak self] _ in
            Task { @MainActor in
                self?.tick()
            }
        }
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
            state = payload.state
            activeDeviceUid = payload.active_device_uid
            devices = payload.devices
            telemetry = payload.telemetry
            meters = payload.meters
            lastError = payload.last_error
            if let ev = payload.recovery_events.last {
                lastStatusNote = ev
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

    func searchPlugins(filter: String) {
        let ptr = filter.withCString { sz_app_list_plugins_json($0) }
        guard let ptr else { return }
        defer { sz_string_free(ptr) }
        let json = String(cString: ptr)
        if let data = json.data(using: .utf8),
           let items = try? JSONDecoder().decode([PluginCatalogItem].self, from: data) {
            pluginCatalog = items
        }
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
}
