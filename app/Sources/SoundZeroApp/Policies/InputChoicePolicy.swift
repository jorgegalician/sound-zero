import Foundation

/// One pair of channels an input can use.
struct InputChoice: Identifiable, Equatable {
    /// `nil` = the interface that is playing, whichever it is.
    let device: InputDeviceModel?
    let left: UInt16
    let title: String
    /// What the input is called once it uses this pair.
    let inputName: String

    var id: String { "\(device?.uid ?? "")#\(left)" }
}

struct InputChoiceGroup: Identifiable, Equatable {
    let id: String
    let title: String
    let choices: [InputChoice]
}

/// Which microphones and interface inputs the Rack offers (D58).
enum InputChoicePolicy {
    static let maxInputs = 4
    private static let maxPairs = 16

    /// The playing interface first, then every other device with a microphone. Pairs in use are
    /// left out, except the one of `editing`.
    static func groups(
        devices: [DeviceModel], activeUid: String?, inputs: [InputNodeModel],
        editing: InputNodeModel? = nil
    ) -> [InputChoiceGroup] {
        let used = Set(inputs.filter { $0.id != editing?.id }.compactMap(socket))
        let ordered = devices.filter { $0.uid == activeUid }
            + devices.filter { $0.uid != activeUid }.sorted { $0.name < $1.name }
        return ordered.compactMap { device in
            let playing = device.uid == activeUid
            let source = playing ? nil : InputDeviceModel(uid: device.uid, name: device.name)
            let pairs = min((Int(device.input_channels) + (playing ? 0 : 1)) / 2, maxPairs)
            let choices = (0..<pairs).map { UInt16($0 * 2) }
                .filter { left in
                    !used.contains(Socket(uid: source?.uid, left: left))
                        && !(playing && used.contains(Socket(uid: device.uid, left: left)))
                }
                .map { left in
                    let title = pairTitle(device, left)
                    let whole = !playing && device.input_channels <= 2
                    return InputChoice(
                        device: source, left: left, title: title, inputName: whole ? device.name : title
                    )
                }
            return choices.isEmpty ? nil : InputChoiceGroup(id: device.uid, title: device.name, choices: choices)
        }
    }

    /// What the menu on an input's row reads.
    static func label(_ input: InputNodeModel, devices: [DeviceModel]) -> String {
        let left = input.hardwareChannels ?? 0
        guard let source = input.device else { return "In \(left + 1)/\(left + 2)" }
        guard let device = devices.first(where: { $0.uid == source.uid }), device.input_channels > 2 else {
            return source.name
        }
        return "\(source.name) \(left + 1)/\(left + 2)"
    }

    /// An input that follows the playing interface is hidden while that interface lacks its pair.
    static func isShown(_ input: InputNodeModel, active: DeviceModel?) -> Bool {
        input.hardwareChannels == nil || input.device != nil || (active?.input_channels ?? 0) >= 2
    }

    private static func pairTitle(_ device: DeviceModel, _ left: UInt16) -> String {
        if device.input_channels == 1 { return "Microphone" }
        if UInt32(left) + 1 == device.input_channels { return "In \(left + 1)" }
        return device.inputPairLabel(leftChannel: left)
    }

    private struct Socket: Hashable {
        let uid: String?
        let left: UInt16
    }

    private static func socket(_ input: InputNodeModel) -> Socket? {
        input.hardwareChannels.map { Socket(uid: input.device?.uid, left: $0) }
    }
}
