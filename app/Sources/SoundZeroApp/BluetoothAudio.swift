import Foundation
import IOBluetooth

enum BluetoothConnectAttemptResult: Sendable {
    case connected
    case alreadyConnected
    case failed
}

/// Thin wrapper over macOS `IOBluetooth` for listing paired audio outputs (such as AirPods
/// that are paired and nearby but not yet connected to CoreAudio) and connecting them on demand.
enum BluetoothAudioBridge {
    /// macOS TCC terminates any process touching `IOBluetooth` without `NSBluetoothAlwaysUsageDescription`.
    /// Checking the bundle Info.plist keeps unbundled CLI/snapshot harnesses safe.
    private static var isBluetoothUsageDeclared: Bool {
        Bundle.main.object(forInfoDictionaryKey: "NSBluetoothAlwaysUsageDescription") != nil
    }

    nonisolated static func pairedAudioOutputs() -> [PairedBluetoothDevice] {
        guard isBluetoothUsageDeclared else { return [] }
        guard let paired = IOBluetoothDevice.pairedDevices() as? [IOBluetoothDevice] else { return [] }
        let a2dpUuid = IOBluetoothSDPUUID(uuid16: BluetoothSDPUUID16(kBluetoothSDPUUID16ServiceClassAudioSink.rawValue))
        let candidates: [BluetoothDeviceCandidate] = paired.map { d in
            let hasA2dp = a2dpUuid.flatMap { d.getServiceRecord(for: $0) } != nil
            return BluetoothDeviceCandidate(
                address: d.addressString ?? "",
                name: d.name ?? "",
                majorClass: UInt32(d.deviceClassMajor),
                minorClass: UInt32(d.deviceClassMinor),
                hasA2DPSink: hasA2dp
            )
        }
        return BluetoothAudioPolicy.pairedAudioOutputs(from: candidates)
    }

    nonisolated static func connect(address: String) -> BluetoothConnectAttemptResult {
        guard isBluetoothUsageDeclared else { return .failed }
        guard let device = IOBluetoothDevice(addressString: address) else { return .failed }
        if device.isConnected() { return .alreadyConnected }
        let status = device.openConnection(
            nil,
            withPageTimeout: 0x2000, // ~5.12 s standard HCI page timeout
            authenticationRequired: false
        )
        if status == kIOReturnSuccess || device.isConnected() {
            return .connected
        }
        return .failed
    }
}

extension SoundZeroStore {
    func refreshBluetoothDevices() {
        guard hasLiveHandle else { return }
        bluetoothRefreshTask?.cancel()
        bluetoothRefreshTask = Task { [weak self] in
            let paired = await Task.detached(priority: .utility) {
                BluetoothAudioBridge.pairedAudioOutputs()
            }.value
            guard let self, !Task.isCancelled else { return }
            if self.pairedBluetoothDevices != paired {
                self.pairedBluetoothDevices = paired
            }
        }
    }

    func cancelBluetoothConnect() {
        bluetoothConnectTask?.cancel()
        bluetoothConnectTask = nil
        if connectingBluetooth != nil {
            connectingBluetooth = nil
            reschedule()
        }
        if bluetoothError != nil {
            bluetoothError = nil
        }
    }

    /// Connects a paired Bluetooth audio output (such as AirPods) via `IOBluetooth` and switches
    /// to it as soon as CoreAudio mounts its output endpoint. Never claims system output before
    /// user consent (Invariant I5).
    func connectBluetoothDevice(_ device: PairedBluetoothDevice) {
        if let mounted = BluetoothAudioPolicy.matchingConnectedDevice(
            address: device.address,
            in: outputDevices
        ) {
            cancelBluetoothConnect()
            lastConnectedBluetoothUid = mounted.uid
            if isConsentGranted { selectDevice(mounted.uid) }
            return
        }
        bluetoothConnectTask?.cancel()
        bluetoothError = nil
        let pending = PendingBluetoothConnect(
            address: device.address,
            name: device.name,
            startedAt: Date()
        )
        connectingBluetooth = pending
        reschedule()
        bluetoothConnectTask = Task { [weak self] in
            let result = await Task.detached(priority: .userInitiated) {
                BluetoothAudioBridge.connect(address: device.address)
            }.value
            guard let self, !Task.isCancelled, self.connectingBluetooth == pending else { return }
            if result == .failed {
                self.connectingBluetooth = nil
                self.bluetoothError = BluetoothConnectPolicy.failureMessage(for: device.name)
                self.reschedule()
            } else {
                self.tick()
            }
        }
    }

    func checkPendingBluetoothConnect(now: Date) {
        guard let pending = connectingBluetooth else { return }
        switch BluetoothConnectPolicy.resolve(
            pending: pending,
            outputDevices: outputDevices,
            now: now
        ) {
        case .connected(let uid):
            bluetoothConnectTask?.cancel()
            bluetoothConnectTask = nil
            connectingBluetooth = nil
            bluetoothError = nil
            lastConnectedBluetoothUid = uid
            if isConsentGranted {
                selectDevice(uid)
            }
        case .timedOut(let message):
            bluetoothConnectTask?.cancel()
            bluetoothConnectTask = nil
            connectingBluetooth = nil
            bluetoothError = message
        case .waiting:
            break
        }
    }
}
