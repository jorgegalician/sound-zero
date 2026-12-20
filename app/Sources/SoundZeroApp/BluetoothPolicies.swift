import Foundation

/// A paired Bluetooth audio output discovered via `IOBluetooth` that may not yet be mounted in CoreAudio.
struct PairedBluetoothDevice: Identifiable, Equatable, Hashable, Sendable {
    /// Normalized uppercase hyphen-separated MAC address (`XX-XX-XX-XX-XX-XX`).
    let address: String
    let name: String
    var id: String { address }
}

/// Raw snapshot of one `IOBluetoothDevice` record before filtering and Classic+LE deduplication.
struct BluetoothDeviceCandidate: Equatable, Sendable {
    let address: String
    let name: String
    let majorClass: UInt32
    let minorClass: UInt32
    let hasA2DPSink: Bool
}

/// In-flight connection attempt to a paired Bluetooth audio output.
struct PendingBluetoothConnect: Equatable, Sendable {
    let address: String
    let name: String
    let startedAt: Date
}

enum BluetoothConnectResolution: Equatable, Sendable {
    case connected(uid: String)
    case timedOut(message: String)
    case waiting
}

/// Pure rules for filtering, deduplicating, and matching paired Bluetooth audio outputs against CoreAudio.
/// Kept free of `IOBluetooth` and SwiftUI so `tools/verify/test_app_policies.sh` tests it directly.
enum BluetoothAudioPolicy {
    /// Bluetooth CoD major class: Audio/Video (`kBluetoothDeviceClassMajorAudio`).
    static let majorClassAudio: UInt32 = 0x04

    /// Bluetooth CoD minor classes under `majorClassAudio` that represent audio output devices.
    /// Excludes pure microphones (`0x04`), cameras/displays/set-top boxes/gaming toys, and unclassified (`0x00`).
    static let outputMinorClasses: Set<UInt32> = [
        0x01, // Headset
        0x02, // Hands-free
        0x05, // Loudspeaker
        0x06, // Headphones
        0x07, // Portable Audio
        0x08, // Car Audio
        0x0A, // HiFi Audio
        0x0F, // Video Display and Loudspeaker
    ]

    /// Normalizes a Bluetooth MAC address (`aa:bb:cc:dd:ee:ff` or `AA-BB-CC-DD-EE-FF`) to `AA-BB-CC-DD-EE-FF`.
    static func normalizeAddress(_ raw: String) -> String? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            .uppercased()
            .replacingOccurrences(of: ":", with: "-")
        let parts = trimmed.split(separator: "-", omittingEmptySubsequences: false)
        guard parts.count == 6,
              parts.allSatisfy({ $0.count == 2 && $0.allSatisfy(\.isHexDigit) }) else {
            return nil
        }
        return trimmed
    }

    /// Extracts the normalized Bluetooth MAC address from a CoreAudio device UID such as
    /// `"20-52-1D-09-6A-73:output"` or `"20-52-1D-09-6A-73"`.
    static func coreAudioBluetoothAddress(uid: String) -> String? {
        let trimmed = uid.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmed.count >= 17 else { return nil }
        let idx = trimmed.index(trimmed.startIndex, offsetBy: 17)
        let prefix = String(trimmed[..<idx])
        guard let normalized = normalizeAddress(prefix) else { return nil }
        if idx == trimmed.endIndex { return normalized }
        let sep = trimmed[idx]
        guard sep == ":" || sep == "-" else { return nil }
        return normalized
    }

    /// Returns true if a paired Bluetooth device can act as an audio output (headphones, AirPods, speakers).
    static func isAudioOutput(majorClass: UInt32, minorClass: UInt32, hasA2DPSink: Bool) -> Bool {
        if hasA2DPSink { return true }
        return majorClass == majorClassAudio && outputMinorClasses.contains(minorClass)
    }

    /// Filters raw paired Bluetooth records to audio outputs and collapses duplicate Classic+LE entries
    /// sharing the same MAC address, sorted deterministically by name.
    static func pairedAudioOutputs(from candidates: [BluetoothDeviceCandidate]) -> [PairedBluetoothDevice] {
        var merged: [String: (name: String, isAudio: Bool)] = [:]
        for c in candidates {
            guard let addr = normalizeAddress(c.address) else { continue }
            let trimmedName = c.name.trimmingCharacters(in: .whitespacesAndNewlines)
            let audio = isAudioOutput(
                majorClass: c.majorClass,
                minorClass: c.minorClass,
                hasA2DPSink: c.hasA2DPSink
            )
            if let existing = merged[addr] {
                let bestName = existing.name.isEmpty ? trimmedName : existing.name
                merged[addr] = (name: bestName, isAudio: existing.isAudio || audio)
            } else {
                merged[addr] = (name: trimmedName, isAudio: audio)
            }
        }
        return merged.compactMap { addr, info in
            guard info.isAudio, !info.name.isEmpty else { return nil }
            return PairedBluetoothDevice(address: addr, name: info.name)
        }.sorted {
            let cmp = $0.name.localizedCaseInsensitiveCompare($1.name)
            return cmp == .orderedSame ? $0.address < $1.address : cmp == .orderedAscending
        }
    }

    // After setup a mounted headset can be selected while the fallback plays.
    // Initial setup still requires an output that can play stereo immediately.
    static func selectableOutput(_ device: DeviceModel, consentGranted: Bool) -> Bool {
        device.output_channels >= 2 ||
            (consentGranted && device.transport == "bluetooth" && device.output_channels == 1)
    }

    /// Returns the connected CoreAudio output device matching `address`, if mounted.
    static func matchingConnectedDevice(address: String, in outputDevices: [DeviceModel]) -> DeviceModel? {
        guard let target = normalizeAddress(address) else { return nil }
        return outputDevices.first {
            $0.output_channels > 0 && coreAudioBluetoothAddress(uid: $0.uid) == target
        }
    }

    /// Paired Bluetooth audio outputs not already mounted in CoreAudio's output list.
    static func connectableDevices(
        paired: [PairedBluetoothDevice],
        connected outputDevices: [DeviceModel]
    ) -> [PairedBluetoothDevice] {
        let connectedAddrs = Set(outputDevices.compactMap { coreAudioBluetoothAddress(uid: $0.uid) })
        return paired.filter { !connectedAddrs.contains($0.address) }
    }
}

/// Pure timeout/arrival state machine for an in-flight Bluetooth audio connection.
enum BluetoothConnectPolicy {
    static let connectTimeout: TimeInterval = 12

    static func failureMessage(for name: String) -> String {
        "Could not connect to \(name). Make sure it is on and nearby."
    }

    static func resolve(
        pending: PendingBluetoothConnect,
        outputDevices: [DeviceModel],
        now: Date
    ) -> BluetoothConnectResolution {
        if let matched = BluetoothAudioPolicy.matchingConnectedDevice(
            address: pending.address,
            in: outputDevices
        ) {
            return .connected(uid: matched.uid)
        }
        if now.timeIntervalSince(pending.startedAt) >= connectTimeout {
            return .timedOut(message: failureMessage(for: pending.name))
        }
        return .waiting
    }
}
