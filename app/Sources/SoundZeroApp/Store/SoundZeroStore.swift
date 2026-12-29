import AppKit
import CSoundZeroFFI
import Foundation
import Observation

/// Header/settings view of the session telemetry. Excludes the callback counter so it only
/// changes (and invalidates views) when something a person can see changes.
struct HealthModel: Equatable {
    var sampleRate: Double = 48_000
    var bufferFrames: UInt32 = 64
    var safetyFrames: UInt32 = 96
    var pluginFrames: UInt64 = 0
    var missedDeadlines: UInt64 = 0
    var lateCallbacks: UInt64 = 0
    var driverHolding = false
    var isWireless = false

    init() {}

    init(_ t: TelemetryModel) {
        sampleRate = t.sample_rate
        bufferFrames = t.buffer_frames
        safetyFrames = t.applied_safety_frames
        pluginFrames = t.main_latency_frames
        missedDeadlines = t.total_deadline_misses
        lateCallbacks = t.total_invalid_blocks
        driverHolding = t.driver_holding
        isWireless = t.is_wireless ?? false
    }

    /// Main path includes safety and active plug-in latency.
    var addedLatencyMs: Double {
        sampleRate > 0 ? (Double(safetyFrames) + Double(pluginFrames)) * 1000 / sampleRate : 0
    }
}

/// Single Main-thread owner of the FFI handle. Views observe narrow slices: `state` and `devices`
/// change only on model/device deltas, `health` only when a visible figure changes. Meter levels
/// bypass Observation entirely (`MeterFeed`), so a meter tick never re-renders SwiftUI.
@MainActor
@Observable
final class SoundZeroStore {
    static let shared = SoundZeroStore()

    private(set) var state: AppStateModel?
    private(set) var activeDeviceUid: String?
    private(set) var devices: [DeviceModel] = []
    var pairedBluetoothDevices: [PairedBluetoothDevice] = []
    var connectingBluetooth: PendingBluetoothConnect?
    var lastConnectedBluetoothUid: String?
    var bluetoothError: String?
    private(set) var deviceVolume: Float?
    private(set) var deviceMuted: Bool?
    private(set) var health = HealthModel()
    private(set) var dropCountBaseline: UInt64 = 0
    private(set) var lastError: String?
    private(set) var driverInstalled = true
    private(set) var pluginCatalog: [PluginCatalogItem] = []
    private(set) var pluginCatalogLoading = false
    private(set) var slotLatency: [SlotLatencyModel] = []
    /// Status by input id, for inputs that are not on the playing device.
    private(set) var micStatus: [String: MicStatusModel] = [:]
    /// The APPS list without its levels (those go to `meters`), so it changes only when an app
    /// starts, stops, or its volume or star changes.
    private(set) var apps: [AppRowModel] = []
    /// Built-in protected Default selection sentinel (distinct from a legacy saved preset named "Default").
    static let defaultPresetSentinel = "__sz_default__"

    /// Last chain preset applied or saved on Main this session (or `defaultPresetSentinel`).
    var selectedPreset: String?
    /// Optional local dispatcher used exclusively by offline verification harnesses (nil in live app).
    @ObservationIgnored var testDispatcher: (([String: Any]) -> Bool)?

    @ObservationIgnored let meters = MeterFeed()
    /// Main's post-chain peaks (dBFS) after every tick, open panel or not: the menu-bar meter.
    @ObservationIgnored var onMainPeaks: ((Float, Float) -> Void)?
    @ObservationIgnored private var handle: OpaquePointer?
    @ObservationIgnored private var timer: Timer?
    @ObservationIgnored private var timerInterval: TimeInterval = 0
    @ObservationIgnored private var panelVisible = false
    @ObservationIgnored private var boostUntil = Date.distantPast
    @ObservationIgnored private var meterActiveUntil = Date.distantPast
    @ObservationIgnored private var driverIoRunning = false
    @ObservationIgnored private var fullPluginCatalog: [PluginCatalogItem] = []
    @ObservationIgnored private var pluginQuery = ""
    @ObservationIgnored private var catalogLoad: Task<Void, Never>?
    @ObservationIgnored var bluetoothRefreshTask: Task<Void, Never>?
    @ObservationIgnored var bluetoothConnectTask: Task<Void, Never>?
    @ObservationIgnored private var isDispatching = false

    private init() {
        handle = sz_app_new()
        tick()
        reschedule()
    }

    /// Offline initializer used exclusively by visual/UI verification harnesses (never invoked by the shipping app).
    init(
        fixtureState: AppStateModel,
        devices: [DeviceModel],
        activeDeviceUid: String?,
        deviceVolume: Float?,
        deviceMuted: Bool? = nil,
        health: HealthModel,
        apps: [AppLevelModel] = [],
        meters meterSnapshots: [MeterModel] = [],
        driverInstalled: Bool = true,
        lastError: String? = nil,
        selectedPreset: String? = nil,
        pluginCatalog: [PluginCatalogItem] = [],
        slotLatency: [SlotLatencyModel] = [],
        micStatus: [String: MicStatusModel] = [:]
    ) {
        self.handle = nil
        self.state = fixtureState
        self.devices = devices
        self.activeDeviceUid = activeDeviceUid
        self.deviceVolume = deviceVolume
        self.deviceMuted = deviceMuted
        self.health = health
        self.apps = apps.map(AppRowModel.init)
        self.driverInstalled = driverInstalled
        self.lastError = lastError
        self.selectedPreset = selectedPreset
        self.fullPluginCatalog = pluginCatalog
        self.pluginCatalog = pluginCatalog
        self.slotLatency = slotLatency
        self.micStatus = micStatus
        self.meters.ingest(meterSnapshots, apps: apps)
    }

    func shutdown() {
        bluetoothRefreshTask?.cancel()
        bluetoothRefreshTask = nil
        bluetoothConnectTask?.cancel()
        bluetoothConnectTask = nil
        timer?.invalidate()
        timer = nil
        if let h = handle {
            sz_app_free(h)
            handle = nil
        }
    }

    /// Called by the panel controller when the popover/floating window appears or goes away.
    func setPanelVisible(_ visible: Bool) {
        guard visible != panelVisible else { return }
        panelVisible = visible
        if visible {
            tick()
            refreshBluetoothDevices()
        }
        reschedule()
    }

    var hasLiveHandle: Bool { handle != nil }

    func reschedule() {
        guard handle != nil else { return }
        let wanted = TickPolicy.interval(
            panelVisible: panelVisible, now: Date(), boostUntil: boostUntil,
            appVolumesSet: !(state?.app_volumes ?? [:]).isEmpty,
            meterActive: onMainPeaks != nil && (driverIoRunning || Date() < meterActiveUntil),
            connectingBluetooth: connectingBluetooth != nil,
            microphoneWaiting: micStatus.values.contains(.idle)
        )
        guard wanted != timerInterval || timer == nil else { return }
        timer?.invalidate()
        timerInterval = wanted
        let t = Timer(timeInterval: wanted, repeats: true) { _ in
            MainActor.assumeIsolated { SoundZeroStore.shared.tick() }
        }
        t.tolerance = wanted * 0.1
        RunLoop.main.add(t, forMode: .common)
        timer = t
    }

    func tick() {
        guard let h = handle, let ptr = sz_app_tick_json(h) else { return }
        defer { sz_string_free(ptr) }
        let data = Data(bytes: ptr, count: strlen(ptr))
        let payload: TickPayloadModel
        do {
            payload = try JSONDecoder().decode(TickPayloadModel.self, from: data)
        } catch {
            lastError = "State decode error: \(error.localizedDescription)"
            return
        }
        // Only assign what changed: every @Observable write invalidates dependent views.
        if let newState = payload.state {
            // Choosing a device can load that device's preset, even from this app.
            let externalChange = state != nil && state != newState
                && (!isDispatching || state?.last_device != newState.last_device)
            state = newState
            if externalChange {
                syncSelectedPresetForExternalChange(newState)
            }
        }
        if let newDevices = payload.devices {
            devices = newDevices
            if panelVisible { refreshBluetoothDevices() }
        }
        if deviceVolume != payload.device_volume { deviceVolume = payload.device_volume }
        if deviceMuted != payload.device_muted { deviceMuted = payload.device_muted }
        if activeDeviceUid != payload.active_device_uid { activeDeviceUid = payload.active_device_uid }
        if lastError != payload.last_error { lastError = payload.last_error }
        if driverInstalled != payload.driver_installed { driverInstalled = payload.driver_installed }
        checkPendingBluetoothConnect(now: Date())
        if slotLatency != payload.slot_latency { slotLatency = payload.slot_latency }
        let newMics = Dictionary(payload.mics.map { ($0.input_id, $0.status) }) { first, _ in first }
        if micStatus != newMics { micStatus = newMics }
        let newHealth = HealthModel(payload.telemetry)
        let nextBaseline = DropCounterPolicy.nextBaseline(
            total: newHealth.lateCallbacks, baseline: dropCountBaseline
        )
        if nextBaseline != dropCountBaseline { dropCountBaseline = nextBaseline }
        boostUntil = TickPolicy.boostUntil(
            previous: boostUntil, now: Date(),
            lateBefore: health.lateCallbacks, lateNow: newHealth.lateCallbacks
        )
        if newHealth != health { health = newHealth }
        let newApps = payload.apps.map(AppRowModel.init)
        if newApps != apps { apps = newApps }
        if panelVisible { meters.ingest(payload.meters, apps: payload.apps) }
        feedMenuBarMeter(payload)
        reschedule()
        if payload.quit_requested == true {
            shutdown()
            NSApp.terminate(nil)
        }
    }

    /// Apps playing into Sound Zero (driver IO running) or Main heard in the last 3 s keep the
    /// closed tick at 20 Hz for the menu-bar meter; otherwise it idles at the closed rate.
    private func feedMenuBarMeter(_ payload: TickPayloadModel) {
        guard let onMainPeaks else { return }
        let mainId = state?.outputs.first(where: \.is_primary)?.id
        let main = payload.meters.first { $0.id == mainId }
        let left = main?.peak_left_dbfs ?? -120
        let right = main?.peak_right_dbfs ?? -120
        driverIoRunning = payload.telemetry.driver_io_running
        meterActiveUntil = TickPolicy.meterActiveUntil(
            previous: meterActiveUntil, now: Date(), mainPeakDb: max(left, right)
        )
        onMainPeaks(left, right)
    }

    @discardableResult
    func dispatch(_ payload: [String: Any]) -> Bool {
        if let testDispatcher {
            return testDispatcher(payload)
        }
        guard let h = handle,
              let data = try? JSONSerialization.data(withJSONObject: payload),
              let str = String(data: data, encoding: .utf8) else {
            return false
        }
        isDispatching = true
        defer { isDispatching = false }
        let rc = str.withCString { sz_app_dispatch_json(h, $0) }
        tick()
        return rc == 0
    }

    /// Scans installed AU/VST3 plug-ins once per search opening, off the Main thread.
    func refreshPluginCatalog() {
        pluginQuery = ""
        pluginCatalogLoading = true
        catalogLoad?.cancel()
        catalogLoad = Task { [weak self] in
            let items = await Task.detached(priority: .userInitiated) {
                Self.loadPluginCatalog()
            }.value
            guard let self, !Task.isCancelled else { return }
            self.fullPluginCatalog = items
            self.pluginCatalogLoading = false
            self.applyPluginFilter()
        }
    }

    /// In-memory filter over the cached catalog (no disk scan per keystroke). Synchronous, so the
    /// list Return picks from always matches the text in the field.
    func searchPlugins(filter: String) {
        pluginQuery = filter
        applyPluginFilter()
    }

    var installedPluginCount: Int { fullPluginCatalog.count }

    private func applyPluginFilter() {
        pluginCatalog = PluginSearchPolicy.rank(
            fullPluginCatalog, query: pluginQuery, favorites: Set(state?.favorite_plugins ?? [])
        )
    }

    private nonisolated static func loadPluginCatalog() -> [PluginCatalogItem] {
        guard let ptr = sz_app_list_plugins_json(nil) else { return [] }
        defer { sz_string_free(ptr) }
        let data = Data(bytes: ptr, count: strlen(ptr))
        return (try? JSONDecoder().decode([PluginCatalogItem].self, from: data)) ?? []
    }

    var displayedDropCount: UInt64 {
        DropCounterPolicy.displayed(total: health.lateCallbacks, baseline: dropCountBaseline)
    }

    func resetDropCount() {
        dropCountBaseline = health.lateCallbacks
    }

    func exportDiagnosticsJson() -> String? {
        guard let h = handle, let ptr = sz_app_diagnostics_json(h) else { return nil }
        defer { sz_string_free(ptr) }
        return String(cString: ptr)
    }

    // MARK: - Derived

    var outputDevices: [DeviceModel] {
        devices.filter { BluetoothAudioPolicy.selectableOutput($0, consentGranted: isConsentGranted) }
    }

    var connectableBluetoothDevices: [PairedBluetoothDevice] {
        BluetoothAudioPolicy.connectableDevices(
            paired: pairedBluetoothDevices,
            connected: outputDevices
        )
    }

    var effectiveError: String? {
        lastError ?? bluetoothError
    }

    var activeDevice: DeviceModel? {
        devices.first(where: { $0.uid == (activeDeviceUid ?? state?.selected_device_uid) })
    }

    func isInputArmed(_ input: InputNodeModel) -> Bool {
        guard let left = input.hardwareChannels else { return true }
        if let uid = input.device?.uid {
            return !(state?.disarmed_mics ?? []).contains { $0.device_uid == uid && $0.channels == left }
        }
        return !(state?.disarmed_inputs?.contains(left) ?? false)
    }

    func isPluginFavorite(_ pluginId: String) -> Bool {
        state?.favorite_plugins?.contains(pluginId) ?? false
    }

    func delayFrames(_ chain: ChainRef, index: Int) -> UInt32 {
        slotLatency.first { $0.owner_id == chain.id && $0.slot_index == index }?.frames ?? 0
    }

    var isConsentGranted: Bool {
        state?.consent == "Granted"
    }

    var globalBypass: Bool {
        state?.global_bypass ?? false
    }

    var hardwareInputs: [InputNodeModel] {
        state?.inputs.filter { $0.hardwareChannels != nil } ?? []
    }

    /// System, and the inputs there is something to do with while this device plays.
    var visibleInputs: [InputNodeModel] {
        state?.inputs.filter { InputChoicePolicy.isShown($0, active: activeDevice) } ?? []
    }
}
