import Foundation

/// Per-connection route attenuation (`-60...0 dB`) or `muted` (D21).
enum RouteGainModel: Codable, Equatable, Hashable {
    case db(Int)
    case muted

    static let unity = RouteGainModel.db(0)

    enum CodingKeys: String, CodingKey { case db }

    init(from decoder: Decoder) throws {
        if let single = try? decoder.singleValueContainer(),
           let str = try? single.decode(String.self), str == "muted" {
            self = .muted
            return
        }
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let db = try container.decode(Int.self, forKey: .db)
        self = .db(min(0, max(-60, db)))
    }

    func encode(to encoder: Encoder) throws {
        switch self {
        case .muted:
            var c = encoder.singleValueContainer()
            try c.encode("muted")
        case .db(let db):
            var c = encoder.container(keyedBy: CodingKeys.self)
            try c.encode(db, forKey: .db)
        }
    }

    var isMuted: Bool { self == .muted }

    /// Integer slider position `-61...0` where `-61` maps to `.muted`.
    var sliderInt: Int {
        switch self {
        case .muted: -61
        case .db(let v): min(0, max(-60, v))
        }
    }

    static func fromSliderInt(_ value: Int) -> RouteGainModel {
        value <= -61 ? .muted : .db(min(0, max(-60, value)))
    }

    var displayText: String {
        switch self {
        case .muted: "Mute"
        case .db(0): "0 dB"
        case .db(let v): "−\(abs(v)) dB"
        }
    }

    var spokenText: String {
        switch self {
        case .muted: "Muted"
        case .db(0): "0 decibels"
        case .db(let v): "minus \(abs(v)) decibels"
        }
    }

    var fraction: Double {
        Double(sliderInt + 61) / 61.0
    }

    var jsonValue: Any {
        switch self {
        case .muted: "muted"
        case .db(let v): ["db": v]
        }
    }
}

/// Per-output stereo audition monitoring mode (D22).
enum MonitorModeModel: String, Codable, CaseIterable, Equatable, Hashable, Identifiable {
    case stereo
    case mono
    case left
    case right
    case side

    var id: String { rawValue }

    var displayName: String {
        switch self {
        case .stereo: "Stereo"
        case .mono: "Mono"
        case .left: "Left"
        case .right: "Right"
        case .side: "Side"
        }
    }
}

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
        return "Out \(leftChannel + 1)/\(leftChannel + 2)"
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
    let id: String
    let peak_dbfs: Float
    let peak_left_dbfs: Float
    let peak_right_dbfs: Float
}

/// One app playing through Sound Zero (or starred), keyed by bundle id.
struct AppLevelModel: Codable, Identifiable, Equatable {
    let id: String
    let name: String
    let bundle_path: String?
    let peak_left_dbfs: Float
    let peak_right_dbfs: Float
    let volume: Float
    let muted: Bool
    let playing: Bool
    let favorite: Bool
}

/// An APPS row without its levels.
struct AppRowModel: Identifiable, Equatable {
    let id: String
    let name: String
    let bundlePath: String?
    let volume: Float
    let muted: Bool
    let playing: Bool
    let favorite: Bool

    init(_ m: AppLevelModel) {
        id = m.id
        name = m.name
        bundlePath = m.bundle_path
        volume = m.volume
        muted = m.muted
        playing = m.playing
        favorite = m.favorite
    }

    init(
        id: String, name: String, bundlePath: String?, volume: Float, muted: Bool = false,
        playing: Bool, favorite: Bool
    ) {
        self.id = id
        self.name = name
        self.bundlePath = bundlePath
        self.volume = volume
        self.muted = muted
        self.playing = playing
        self.favorite = favorite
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

struct PluginSlotModel: Codable, Identifiable, Equatable {
    let plugin_id: String
    let display_name: String
    let format: String
    let status: String
    let bundle_path: String?
    let state_b64: String?
    /// The user's own name for this slot.
    var nickname: String? = nil
    var id: String { "\(plugin_id)-\(display_name)" }
    var title: String { nickname ?? display_name }
}

struct InputNodeModel: Codable, Identifiable, Equatable {
    let id: String
    let name: String
    let kind: InputKindModel
    let chain: [PluginSlotModel]
    /// Omitted by the engine when false.
    let bypassed: Bool?
    var send: InputSendModel? = nil
    /// Omitted by the engine when Stereo.
    var monitor_mode: MonitorModeModel? = nil
    /// `nil` = the interface that is playing.
    var device: InputDeviceModel? = nil
    var isBypassed: Bool { bypassed ?? false }
    var hardwareChannels: UInt16? {
        if case .hardware(let channels) = kind { return channels }
        return nil
    }
}

enum InputKindModel: Codable, Equatable {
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

struct OutputNodeModel: Codable, Identifiable, Equatable {
    let id: String
    let name: String
    let channels: UInt16
    let is_primary: Bool
    let bypassed: Bool
    let sources: [String]
    /// Per-source attenuation/mute (`nil` or missing key means unity 0 dB for connected sources).
    let source_gains: [String: RouteGainModel]?
    let chain: [PluginSlotModel]
    /// Plays Main's post-chain signal instead of `sources`. Omitted by the engine when false.
    let mirror_primary: Bool?
    /// Per-output stereo audition mode (omitted when Stereo).
    let monitor_mode: MonitorModeModel?

    var mirrorsPrimary: Bool { mirror_primary ?? false }
    var activeMonitorMode: MonitorModeModel { monitor_mode ?? .stereo }

    func routeGain(for inputId: String) -> RouteGainModel? {
        guard !mirrorsPrimary, sources.contains(inputId) else { return nil }
        return source_gains?[inputId] ?? .unity
    }
}

struct PresetConfigModel: Codable, Equatable {
    let selected_device_uid: String?
    let buffer_frames: UInt32
    let global_bypass: Bool?
    let inputs: [InputNodeModel]
    let outputs: [OutputNodeModel]

    var isGlobalBypass: Bool { global_bypass ?? false }
}

struct ChainPresetModel: Codable, Identifiable, Equatable {
    let name: String
    /// Legacy chain-only preset slots (`nil` on full-config presets).
    let slots: [PluginSlotModel]?
    /// Full session routing, device, buffer, and plug-in configuration (`nil` on legacy presets).
    let config: PresetConfigModel?
    var id: String { name }

    init(name: String, slots: [PluginSlotModel], config: PresetConfigModel? = nil) {
        self.name = name
        self.slots = config == nil ? slots : nil
        self.config = config
    }

    init(name: String, config: PresetConfigModel) {
        self.name = name
        self.slots = nil
        self.config = config
    }

    var primarySlots: [PluginSlotModel] {
        if let config {
            return config.outputs.first(where: \.is_primary)?.chain ?? []
        }
        return slots ?? []
    }
}

struct AppStateModel: Codable, Equatable {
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
    /// Left channels of the hardware pairs that are not armed (D51).
    var disarmed_inputs: [UInt16]? = nil
    var disarmed_mics: [DisarmedMicModel]? = nil
    var favorite_plugins: [String]? = nil
    var keep_headphones_hq: Bool? = nil
    var device_presets: [String: DeviceAssignmentModel]? = nil
    /// The device that audio last moved to, which may stand in for the selected one.
    var last_device: String? = nil
}

struct SlotLatencyModel: Codable, Equatable {
    let owner_id: String
    let slot_index: Int
    let frames: UInt32
}

/// `state` and `devices` are `nil` when unchanged since the previous tick (delta encoding in
/// `sz-ffi/src/tick/mod.rs`); keep the last received value.
struct TickPayloadModel: Codable {
    let control_protocol_version: UInt32?
    let revision: UInt64?
    let app_version: String?
    let state: AppStateModel?
    let active_device_uid: String?
    let devices: [DeviceModel]?
    /// The active device's own volume (0...1); `nil` when it has none.
    let device_volume: Float?
    /// The active device's hardware mute state; `nil` when inactive or unsupported.
    let device_muted: Bool?
    let telemetry: TelemetryModel
    let meters: [MeterModel]
    let apps: [AppLevelModel]
    let slot_latency: [SlotLatencyModel]
    let mics: [MicModel]
    let recovery_events: [String]
    let last_error: String?
    let driver_installed: Bool
    let quit_requested: Bool?
}

struct PluginCatalogItem: Codable, Identifiable, Equatable {
    let id: String
    let name: String
    let vendor: String
    let format: String
    let bundle_path: String
}
