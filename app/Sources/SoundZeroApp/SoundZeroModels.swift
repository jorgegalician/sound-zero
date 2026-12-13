import Foundation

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
    /// "builtin", "usb", "bluetooth", "airplay", "hdmi", ... (`sz_coreaudio::transport`).
    let transport: String
    /// The built-in headphone jack is the selected output.
    let headphones: Bool
    /// `false` for audio interfaces: their level lives on the hardware, so the slider is disabled.
    let has_volume: Bool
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

/// Levels of one input or output node, keyed by the node's id.
struct MeterModel: Codable, Identifiable {
    let id: String
    let peak_dbfs: Float
    let peak_left_dbfs: Float
    let peak_right_dbfs: Float
    let lufs_short: Float
}

/// One app playing through Sound Zero (or starred), keyed by bundle id.
struct AppLevelModel: Codable, Identifiable, Equatable {
    let id: String
    let name: String
    let bundle_path: String?
    let peak_left_dbfs: Float
    let peak_right_dbfs: Float
    let volume: Float
    let playing: Bool
    let favorite: Bool
}

/// An APPS row without its levels.
struct AppRowModel: Identifiable, Equatable {
    let id: String
    let name: String
    let bundlePath: String?
    let volume: Float
    let playing: Bool
    let favorite: Bool

    init(_ m: AppLevelModel) {
        id = m.id
        name = m.name
        bundlePath = m.bundle_path
        volume = m.volume
        playing = m.playing
        favorite = m.favorite
    }
}

struct TelemetryModel: Codable {
    let sample_rate: Double
    let buffer_frames: UInt32
    let applied_safety_frames: UInt32
    let main_latency_frames: UInt64
    let total_invalid_blocks: UInt64
    let total_deadline_misses: UInt64
    let callbacks: UInt64
    let late_callbacks: UInt64
    let driver_holding: Bool
    let driver_io_running: Bool
    let is_wireless: Bool?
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
    /// Omitted by the engine when false.
    let bypassed: Bool?
    var isBypassed: Bool { bypassed ?? false }
    var hardwareChannels: UInt16? {
        if case .hardware(let channels) = kind { return channels }
        return nil
    }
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
    /// Plays Main's post-chain signal instead of `sources`. Omitted by the engine when false.
    let mirror_primary: Bool?
    var mirrorsPrimary: Bool { mirror_primary ?? false }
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
    let learned_safety_offsets: [String: UInt32]?
    let app_volumes: [String: UInt16]?
    let favorite_apps: [String]?
}

/// `state` and `devices` are `nil` when unchanged since the previous tick (delta encoding in
/// `sz-ffi/src/tick.rs`); keep the last received value.
struct TickPayloadModel: Codable {
    let state: AppStateModel?
    let active_device_uid: String?
    let devices: [DeviceModel]?
    /// The active device's own volume (0...1); `nil` when it has none.
    let device_volume: Float?
    let telemetry: TelemetryModel
    let meters: [MeterModel]
    let apps: [AppLevelModel]
    let recovery_events: [String]
    let last_error: String?
    let driver_installed: Bool
    let quit_requested: Bool?
}

struct PluginCatalogItem: Codable, Identifiable {
    let id: String
    let name: String
    let vendor: String
    let format: String
    let bundle_path: String
}
