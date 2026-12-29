import Foundation

/// The microphone or interface an input comes from when it is not simply the playing one (D58).
struct InputDeviceModel: Codable, Equatable, Hashable {
    let uid: String
    /// Shown while the device is not connected.
    let name: String

    var json: [String: String] { ["uid": uid, "name": name] }
}

struct DisarmedMicModel: Codable, Equatable {
    let device_uid: String
    let channels: UInt16
}

/// `sz_coreaudio::controller::mics::MicStatus` on the wire.
enum MicStatusModel: String, Codable {
    case live, starting, idle, off, disconnected
    case keptClosed = "kept_closed"
    case failed

    /// What the Rack says in place of where the input goes; about 20 characters fit. `nil` when it simply works.
    var note: String? {
        switch self {
        case .live, .off: nil
        case .starting: "Starting…"
        case .idle: "Waiting for an app"
        case .disconnected: "Not connected"
        case .keptClosed: "Off for high quality"
        case .failed: "Trying again…"
        }
    }
}

struct MicModel: Codable, Equatable {
    let input_id: String
    let status: MicStatusModel
    /// Delay added because the microphone runs on its own clock.
    let latency_us: UInt32
}
