import Foundation

/// How an input reaches the Sound Zero input device (D56). The engine leaves it out for an input
/// that passes straight through on its own channel numbers.
struct InputSendModel: Codable, Equatable {
    /// `nil` keeps the input's own channel numbers.
    var channels: UInt16?
    /// `nil` = not connected.
    var gain: RouteGainModel?

    static let passthrough = InputSendModel(channels: nil, gain: .unity)
    static let deviceChannels: UInt16 = 16
    /// Left channel of every pair the device has.
    static let pairs: [UInt16] = Array(stride(from: 0, to: deviceChannels, by: 2))
}

extension InputNodeModel {
    var activeSend: InputSendModel { send ?? .passthrough }
    var activeMonitorMode: MonitorModeModel { monitor_mode ?? .stereo }

    /// `nil` for System, and for an input numbered past the device's last channel until the user
    /// picks a pair.
    var sendLeft: UInt16? {
        guard let own = hardwareChannels else { return nil }
        let left = activeSend.channels ?? own
        return left + 2 <= InputSendModel.deviceChannels ? left : nil
    }

    var displayName: String { id == "system" ? "System" : name }
}

extension OutputNodeModel {
    var displayName: String { is_primary ? "Main" : name }
}

/// Where an input can go: one of the outputs, or the Sound Zero input device that other apps
/// record from (D56). Each is a Matrix column.
enum MixTarget: Identifiable, Equatable {
    case output(OutputNodeModel)
    case inputDevice

    static let inputDeviceId = "sound-zero-input"

    var id: String {
        switch self {
        case .output(let out): out.id
        case .inputDevice: Self.inputDeviceId
        }
    }

    var name: String {
        switch self {
        case .output(let out): out.displayName
        case .inputDevice: "Sound Zero"
        }
    }

    /// Why `input` has no route of its own to set here.
    func locked(_ input: InputNodeModel) -> String? {
        switch self {
        case .output(let out): out.mirrorsPrimary ? "Mirrors Main" : nil
        case .inputDevice: input.hardwareChannels == nil ? "Not sent, so callers never hear themselves" : nil
        }
    }

    /// `nil` = not connected.
    func gain(_ input: InputNodeModel) -> RouteGainModel? {
        guard locked(input) == nil else { return nil }
        switch self {
        case .output(let out): return out.routeGain(for: input.id)
        case .inputDevice: return input.activeSend.gain
        }
    }

    /// What an input's Rack row says it feeds.
    static func summary(_ input: InputNodeModel, outputs: [OutputNodeModel]) -> String {
        var names: [String] = []
        if let gain = input.activeSend.gain {
            let place = input.sendLeft.map { " \($0 + 1)/\($0 + 2)" } ?? " (no channels)"
            names.append("Sound Zero\(place)\(gain.isMuted ? " (muted)" : "")")
        }
        names += outputs.compactMap { out in
            out.routeGain(for: input.id).map { $0.isMuted ? "\(out.displayName) (muted)" : out.displayName }
        }
        return names.isEmpty ? "Goes nowhere" : "To " + names.joined(separator: " + ")
    }
}
