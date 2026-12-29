import Foundation

/// Which devices load which preset (D52).
enum DevicePresetPolicy {
    struct Choice: Identifiable, Equatable {
        let uid: String
        let name: String
        let preset: DevicePresetModel?
        var id: String { uid }
    }

    /// Connected outputs, then the assigned devices that are away.
    static func choices(
        connected: [(uid: String, name: String)], assigned: [String: DeviceAssignmentModel]
    ) -> [Choice] {
        let here = connected.map { Choice(uid: $0.uid, name: $0.name, preset: assigned[$0.uid]?.preset) }
        let uids = Set(connected.map(\.uid))
        let away = assigned.filter { !uids.contains($0.key) }
            .map { Choice(uid: $0.key, name: $0.value.device_name, preset: $0.value.preset) }
            .sorted { ($0.name, $0.uid) < ($1.name, $1.uid) }
        return here + away
    }

    static func summary(_ choices: [Choice], preset: DevicePresetModel) -> String {
        let mine = choices.filter { $0.preset == preset }
        return mine.count > 1 ? "\(mine.count) devices" : mine.first?.name ?? "No device"
    }

    /// The preset assigned to the device that audio is on.
    static func assigned(_ state: AppStateModel) -> DevicePresetModel? {
        state.last_device.flatMap { state.device_presets?[$0]?.preset }
    }
}
