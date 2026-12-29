import Foundation

// Compiled by tools/verify/gate/test_app_policies.sh together with UIPolicies.swift and
// SoundZeroModels.swift (no SwiftUI/AppKit), so the app's pure rules run in the gate.

var failures = 0
func check(_ ok: Bool, _ what: String, line: Int = #line) {
    if !ok {
        failures += 1
        print("FAIL line \(line): \(what)")
    }
}

check(!MenuBarMeterPolicy.isOverFullScale(-0.1), "near-full-scale peaks stay neutral")
check(!MenuBarMeterPolicy.isOverFullScale(0), "0 dBFS must not trigger or extend the red hold")
check(MenuBarMeterPolicy.isOverFullScale(0.000001), "even a small peak above 0 dBFS triggers red")
do {
    typealias Bar = MenuBarMeterPolicy.Bar
    var meter = MenuBarMeterPolicy()
    let silent: [Float] = [-120, -120]
    check(meter.bars(peaks: silent, now: 10) == [Bar(), Bar()], "silence shows empty bars")
    check(meter.bars(peaks: [0, -30], now: 10.05) == [Bar(points: 14), Bar(points: 7)], "attack is instant")
    var now = 10.05, changes = 0
    var shown = [Bar(points: 14), Bar(points: 7)]
    while now < 12.4 {
        now += 0.05
        let next = meter.bars(peaks: silent, now: now)
        check(zip(next, shown).allSatisfy { $0.points <= $1.points && $1.points - $0.points <= 1 },
              "a 20 Hz release never jumps by more than one point")
        if next != shown { changes += 1 }
        shown = next
    }
    check(shown == [Bar(), Bar()], "the bars empty before the fast tick ends")
    check(changes <= 21, "a release redraws once per visible step, not once per frame")
    let clip = meter.bars(peaks: [1, -120], now: 20)
    check(clip == [Bar(points: 14, clipped: true), Bar()], "above full scale turns that bar red")
    check(meter.bars(peaks: silent, now: 21.4)[0].clipped, "red holds for 1.5 s")
    check(!meter.bars(peaks: silent, now: 21.6)[0].clipped, "then clears")
}

func item(_ name: String, _ vendor: String = "Vendor") -> PluginCatalogItem {
    PluginCatalogItem(id: name, name: name, vendor: vendor, format: "AudioUnit", bundle_path: "")
}

// MARK: - Plug-in search: Return never inserts an arbitrary plug-in.

check(PluginSearchPolicy.pickOnReturn(query: "", usedArrows: false, highlighted: 0, resultCount: 9) == nil,
      "empty query + no arrows must not insert the first catalog item (the 3348 TAPE regression)")
check(PluginSearchPolicy.pickOnReturn(query: "   ", usedArrows: false, highlighted: 0, resultCount: 9) == nil,
      "whitespace-only query counts as empty")
check(PluginSearchPolicy.pickOnReturn(query: "", usedArrows: true, highlighted: 2, resultCount: 9) == 2,
      "an arrow-picked result inserts")
check(PluginSearchPolicy.pickOnReturn(query: "pro", usedArrows: false, highlighted: 0, resultCount: 3) == 0,
      "a typed query inserts the highlighted result")
check(PluginSearchPolicy.pickOnReturn(query: "pro", usedArrows: false, highlighted: 0, resultCount: 0) == nil,
      "no results: nothing to insert")
check(PluginSearchPolicy.pickOnReturn(query: "pro", usedArrows: true, highlighted: 5, resultCount: 3) == nil,
      "stale highlight beyond the results is ignored")

// MARK: - Plug-in search ranking.

let catalog = [item("3348 TAPE"), item("AUDynamicsProcessor", "Apple"), item("Clarity Vx Pro"),
               item("Pro-Q 4", "FabFilter"), item("EQuilibrium", "DMG Audio"), item("Pro-L 2", "FabFilter")]
check(PluginSearchPolicy.rank(catalog, query: "").map(\.name) == catalog.map(\.name),
      "empty query keeps the catalog order")
check(PluginSearchPolicy.rank(catalog, query: "pro").map(\.name)
      == ["Pro-Q 4", "Pro-L 2", "Clarity Vx Pro", "AUDynamicsProcessor"],
      "name prefix, then word prefix, then substring")
check(PluginSearchPolicy.rank(catalog, query: "  PRO ").first?.name == "Pro-Q 4",
      "query is trimmed and case-insensitive")
check(PluginSearchPolicy.rank(catalog, query: "fabfilter").map(\.name) == ["Pro-Q 4", "Pro-L 2"],
      "vendor matches")
check(PluginSearchPolicy.rank(catalog, query: "zzz").isEmpty, "no match → empty")
check(PluginSearchPolicy.emptyMessage(loading: true, installedCount: 0) == "Loading plug-ins…",
      "typing during the first scan still reads as loading")
check(PluginSearchPolicy.emptyMessage(loading: false, installedCount: 0) == "No plug-ins installed",
      "a finished scan that found nothing stops loading")
check(PluginSearchPolicy.emptyMessage(loading: false, installedCount: 3) == "No matching plug-ins",
      "no match among installed plug-ins")

// MARK: - Tick rate: 2 Hz closed, 20 Hz open, 20 Hz for 3 s after new dropouts.

let t0 = Date(timeIntervalSince1970: 1_000)
check(TickPolicy.interval(panelVisible: true, now: t0, boostUntil: .distantPast) == 0.05, "open → 20 Hz")
check(TickPolicy.interval(panelVisible: false, now: t0, boostUntil: .distantPast) == 0.5, "closed → 2 Hz")
check(TickPolicy.interval(panelVisible: false, now: t0, boostUntil: .distantPast, appVolumesSet: true) == 0.1,
      "closed with an app turned down → 10 Hz, for app meter updates")
check(TickPolicy.interval(panelVisible: true, now: t0, boostUntil: .distantPast, appVolumesSet: true) == 0.05,
      "open stays 20 Hz")
let boosted = TickPolicy.boostUntil(previous: .distantPast, now: t0, lateBefore: 4, lateNow: 5)
check(boosted == t0.addingTimeInterval(3), "a new dropout boosts for 3 s")
check(TickPolicy.interval(panelVisible: false, now: t0.addingTimeInterval(2.9), boostUntil: boosted) == 0.05,
      "closed but boosted → 20 Hz")
check(TickPolicy.interval(panelVisible: false, now: t0.addingTimeInterval(3.1), boostUntil: boosted) == 0.5,
      "boost expires → back to 2 Hz")
check(TickPolicy.boostUntil(previous: boosted, now: t0.addingTimeInterval(1), lateBefore: 5, lateNow: 5) == boosted,
      "no new dropouts → deadline unchanged")
check(TickPolicy.boostUntil(previous: .distantPast, now: t0, lateBefore: 9, lateNow: 0) == .distantPast,
      "counter reset (new session) is not a dropout")

// MARK: - Panel window: fixed while open, top pinned under the status item.

let screen = CGRect(x: 0, y: 0, width: 1920, height: 1055)       // visible frame under the menu bar
let item = CGRect(x: 1500, y: 1055, width: 30, height: 24)
let f = PanelGeometryPolicy.frame(statusItem: item, screen: screen, width: 620)
check(f.maxY == item.minY - 6, "panel top sits 6 pt under the status item")
check(f.minY == screen.minY + 8, "window reaches down to the screen bottom (content never resizes it)")
check(f.width == 620 && f.midX == item.midX, "centred under the status item")
let edge = PanelGeometryPolicy.frame(statusItem: CGRect(x: 1900, y: 1055, width: 30, height: 24),
                                     screen: screen, width: 620)
check(edge.maxX == screen.maxX - 8, "clamped inside the screen's right edge")
let tiny = PanelGeometryPolicy.frame(statusItem: item, screen: CGRect(x: 0, y: 1000, width: 1920, height: 55),
                                     width: 620)
check(tiny.height == 200, "never smaller than the minimum height")

// Menu-bar meter: full rate while apps play into Sound Zero, and for 3 s after Main was heard.
check(TickPolicy.interval(panelVisible: false, now: t0, boostUntil: .distantPast, meterActive: true) == 0.05,
      "closed but metering → 20 Hz")
let heard = TickPolicy.meterActiveUntil(previous: .distantPast, now: t0, mainPeakDb: -30)
check(heard == t0.addingTimeInterval(3), "an audible Main peak holds the fast rate for 3 s")
check(TickPolicy.meterActiveUntil(previous: heard, now: t0.addingTimeInterval(1), mainPeakDb: -120) == heard,
      "silence keeps the previous deadline")
check(TickPolicy.meterActiveUntil(previous: .distantPast, now: t0, mainPeakDb: -80) == .distantPast,
      "-80 dBFS counts as silence")

// Menu-bar device icon.
func icon(_ name: String, _ transport: String, headphones: Bool = false) -> String {
    DeviceIconPolicy.symbol(name: name, transport: transport, headphones: headphones)
}
check(icon("Mac mini Speakers", "builtin") == "macmini", "Mac mini speakers")
check(icon("MacBook Pro Speakers", "builtin") == "laptopcomputer", "MacBook speakers")
check(icon("External Headphones", "builtin") == "headphones", "Apple-silicon jack device")
check(icon("Built-in Output", "builtin", headphones: true) == "headphones", "Intel jack data source")
check(icon("Jorge's AirPods Pro", "bluetooth") == "airpodspro", "AirPods Pro by name")
check(icon("AirPods Max", "bluetooth") == "airpodsmax", "AirPods Max before plain AirPods")
check(icon("WH-1000XM5", "bluetooth") == "headphones", "unknown Bluetooth → headphones")
check(icon("JBL Flip Speaker", "bluetooth") == "hifispeaker", "Bluetooth speaker by name")
check(icon("Living Room", "airplay") == "airplayaudio", "AirPlay")
check(icon("Kitchen HomePod mini", "airplay") == "homepodmini", "HomePod mini before HomePod")
check(icon("Q27G4", "hdmi") == "display", "HDMI monitor")
check(icon("LG TV", "hdmi") == "tv", "HDMI TV")
check(icon("Studio Display Speakers", "usb") == "display", "Studio Display over USB")
check(icon("Babyface Pro", "usb") == "hifireceiver", "USB interface")
check(icon("Thing", "unknown") == DeviceIconPolicy.fallback, "unknown transport → speaker")
check(DeviceIconPolicy.symbol(for: nil) == DeviceIconPolicy.noDevice, "no device → speaker.slash")

// MARK: - Rack + Matrix policies: RouteGain, MonitorMode, Escape layering, Preset validation, Accessibility IDs.

check(RouteGainModel.unity.displayText == "0 dB", "unity formats as 0 dB")
check(RouteGainModel.db(-6).displayText == "−6 dB", "negative dB uses minus sign")
check(RouteGainModel.muted.displayText == "Mute", "muted formats as Mute")
check(RouteGainModel.muted.sliderInt == -61, "mute sits at far-left slider position -61")
check(RouteGainModel.fromSliderInt(-61) == .muted, "-61 maps to muted")
check(RouteGainModel.fromSliderInt(-60) == .db(-60), "-60 maps to audible -60 dB")
check(RouteGainModel.fromSliderInt(5) == .db(0), "clamped above 0 dB")
check(RouteGainPolicy.step(from: .db(-6), delta: 1) == .db(-5), "arrow up steps +1 dB")
check(RouteGainPolicy.step(from: .db(-60), delta: -1) == .muted, "step below -60 enters Mute")
check(RouteGainPolicy.step(from: .muted, delta: 1) == .db(-60), "step up from Mute reaches -60 dB")
check(RouteGainPolicy.dragged(from: .db(-6), translationY: -12) == .db(-3), "drag up 12 pt = +3 dB")
check(RouteGainPolicy.dragged(from: .db(-6), translationY: 8) == .db(-8), "drag down 8 pt = -2 dB")

check(EscapePolicy.resolve(presetMenuOpen: true, searchOpen: true, subPageOpen: true, pinned: false, drawerOpen: true) == .closePresetMenu,
      "Escape closes preset menu first")
check(EscapePolicy.resolve(presetMenuOpen: false, searchOpen: true, subPageOpen: true, pinned: false, drawerOpen: true) == .closePluginSearch,
      "Escape closes plugin search before subpanel")
check(EscapePolicy.resolve(presetMenuOpen: false, searchOpen: false, subPageOpen: true, pinned: false, drawerOpen: true) == .closeSubPage,
      "Escape returns from subpanel to mix")
check(EscapePolicy.resolve(presetMenuOpen: false, searchOpen: false, subPageOpen: false, pinned: false, drawerOpen: true) == .hideTransientPanel,
      "Unpinned Escape preserves native transient dismissal")
check(EscapePolicy.resolve(presetMenuOpen: false, searchOpen: false, subPageOpen: false, pinned: true, drawerOpen: true) == .collapseRackDrawer,
      "Pinned Escape collapses open Rack drawer")

check(PresetValidationPolicy.validateNewName("", existing: []) != nil, "empty preset name rejected")
check(PresetValidationPolicy.validateNewName("default", existing: []) != nil, "Default is reserved")
check(PresetValidationPolicy.validateNewName("NEARFIELD", existing: ["Nearfield"])?.contains("“Nearfield” already exists") == true,
      "case-insensitive duplicate rejected, naming the preset it clashes with")
check(PresetValidationPolicy.validateNewName("Mastering", existing: ["Nearfield"]) == nil, "unique name accepted")
check(PresetValidationPolicy.uniqueCopyName(from: "Nearfield", existing: ["Nearfield", "Nearfield copy"]) == "Nearfield copy copy",
      "duplicate name appends copy cleanly")

// MARK: - Full-config & legacy preset matching policy.

let sysIn = InputNodeModel(id: "system", name: "System Audio", kind: .system, chain: [], bypassed: false)
let micIn = InputNodeModel(id: "in-mic", name: "Mic", kind: .hardware(channels: 0), chain: [], bypassed: false)
let eqSlot = PluginSlotModel(plugin_id: "au:eq", display_name: "EQ", format: "AudioUnit", status: "Healthy", bundle_path: nil, state_b64: nil)
let mainOut = OutputNodeModel(
    id: "primary", name: "Primary", channels: 0, is_primary: true, bypassed: false,
    sources: ["system", "in-mic"], source_gains: ["in-mic": .db(-6)], chain: [eqSlot],
    mirror_primary: false, monitor_mode: .stereo
)
let analyzerOut = OutputNodeModel(
    id: "out-analyzer", name: "Analyzer", channels: 4, is_primary: false, bypassed: false,
    sources: ["system"], source_gains: nil, chain: [], mirror_primary: false, monitor_mode: .stereo
)
let bfConfig = PresetConfigModel(
    selected_device_uid: "BabyfaceProFS", buffer_frames: 64, global_bypass: false,
    inputs: [sysIn, micIn], outputs: [mainOut, analyzerOut]
)
let bfPreset = ChainPresetModel(name: "Babyface HD 650", config: bfConfig)
let legacyPreset = ChainPresetModel(name: "HD650", slots: [eqSlot])
let bfLiveState = AppStateModel(
    schema_version: 1, consent: "Granted", selected_device_uid: "BabyfaceProFS",
    fallback_device_uid: nil, sample_rate: 48_000, buffer_frames: 64, global_bypass: false,
    inputs: [sysIn, micIn], outputs: [mainOut, analyzerOut], presets: [bfPreset, legacyPreset],
    blocked_plugin_ids: [], learned_safety_offsets: nil, app_volumes: nil, favorite_apps: nil
)
check(PresetMatchPolicy.matches(bfPreset, state: bfLiveState, connectedDeviceUids: ["BabyfaceProFS", "Speakers"], ignoreMissingDevice: true),
      "identical full-config preset matches live state")
let speakersOnlyState = AppStateModel(
    schema_version: 1, consent: "Granted", selected_device_uid: "Speakers",
    fallback_device_uid: nil, sample_rate: 48_000, buffer_frames: 64, global_bypass: false,
    inputs: [sysIn, micIn], outputs: [mainOut, analyzerOut], presets: [bfPreset, legacyPreset],
    blocked_plugin_ids: [], learned_safety_offsets: nil, app_volumes: nil, favorite_apps: nil
)
check(!PresetMatchPolicy.matches(bfPreset, state: speakersOnlyState, connectedDeviceUids: ["BabyfaceProFS", "Speakers"], ignoreMissingDevice: true),
      "switching away from a connected saved device marks preset dirty")
check(PresetMatchPolicy.matches(bfPreset, state: speakersOnlyState, connectedDeviceUids: ["Speakers"], ignoreMissingDevice: true),
      "loading a preset whose saved device is disconnected does not falsely mark it dirty")
check(!PresetMatchPolicy.matches(bfPreset, state: speakersOnlyState, connectedDeviceUids: ["Speakers"], ignoreMissingDevice: false),
      "auto-detection on startup still requires matching device when consent is granted")
let bufferChangedState = AppStateModel(
    schema_version: 1, consent: "Granted", selected_device_uid: "BabyfaceProFS",
    fallback_device_uid: nil, sample_rate: 48_000, buffer_frames: 128, global_bypass: false,
    inputs: [sysIn, micIn], outputs: [mainOut, analyzerOut], presets: [bfPreset, legacyPreset],
    blocked_plugin_ids: [], learned_safety_offsets: nil, app_volumes: nil, favorite_apps: nil
)
check(!PresetMatchPolicy.matches(bfPreset, state: bufferChangedState, connectedDeviceUids: ["BabyfaceProFS"], ignoreMissingDevice: true),
      "changing buffer size marks full-config preset dirty")
let analyzerRemovedState = AppStateModel(
    schema_version: 1, consent: "Granted", selected_device_uid: "BabyfaceProFS",
    fallback_device_uid: nil, sample_rate: 48_000, buffer_frames: 64, global_bypass: false,
    inputs: [sysIn, micIn], outputs: [mainOut], presets: [bfPreset, legacyPreset],
    blocked_plugin_ids: [], learned_safety_offsets: nil, app_volumes: nil, favorite_apps: nil
)
check(!PresetMatchPolicy.matches(bfPreset, state: analyzerRemovedState, connectedDeviceUids: ["BabyfaceProFS"], ignoreMissingDevice: true),
      "removing a secondary output marks full-config preset dirty")
check(PresetMatchPolicy.matches(legacyPreset, state: analyzerRemovedState, connectedDeviceUids: ["BabyfaceProFS"], ignoreMissingDevice: true),
      "legacy chain-only preset still matches by Primary chain regardless of secondary outputs")

check(AccessibilityID.matrixCell("primary", "in-synth") == "sz.matrix.cell.primary.in-synth",
      "matrix cell ID encodes both ends of the route")
check(AccessibilityID.monitorMode("primary", .side) == "sz.monitor.primary.side",
      "monitor mode ID encodes output and mode")

// MARK: - Header drop counter reset policy.

check(DropCounterPolicy.displayed(total: 5, baseline: 0) == 5, "unreset shows full drop count")
check(DropCounterPolicy.displayed(total: 5, baseline: 5) == 0, "clicking reset zeroes displayed count")
check(DropCounterPolicy.displayed(total: 8, baseline: 5) == 3, "new drops after reset count from 0")
check(DropCounterPolicy.displayed(total: 2, baseline: 5) == 2, "lower total after session restart never underflows")
check(DropCounterPolicy.nextBaseline(total: 2, baseline: 5) == 0, "lower total resets stale baseline")
check(DropCounterPolicy.nextBaseline(total: 8, baseline: 5) == 5, "monotonic total preserves baseline")

// MARK: - Paired Bluetooth audio discovery & on-demand connect policy (D26).

check(TickPolicy.interval(panelVisible: false, now: t0, boostUntil: .distantPast, connectingBluetooth: true) == 0.05,
      "connecting a Bluetooth output holds 20 Hz polling even when the panel closes")

check(BluetoothAudioPolicy.normalizeAddress("20:52:1d:09:6a:73") == "20-52-1D-09-6A-73",
      "colons and lowercase normalize to uppercase hyphenated MAC")
check(BluetoothAudioPolicy.normalizeAddress("not-a-mac") == nil, "invalid MAC rejected")
check(BluetoothAudioPolicy.coreAudioBluetoothAddress(uid: "20-52-1D-09-6A-73:output") == "20-52-1D-09-6A-73",
      "extracts MAC prefix from CoreAudio Bluetooth UID")
check(BluetoothAudioPolicy.coreAudioBluetoothAddress(uid: "BuiltInSpeakerDevice") == nil,
      "non-Bluetooth CoreAudio UID returns nil")

check(BluetoothAudioPolicy.isAudioOutput(majorClass: 0x04, minorClass: 0x06, hasA2DPSink: false),
      "AirPods/Headphones CoD recognized as audio output")
check(BluetoothAudioPolicy.isAudioOutput(majorClass: 0x04, minorClass: 0x01, hasA2DPSink: false),
      "Bluetooth headset CoD recognized as audio output")
check(!BluetoothAudioPolicy.isAudioOutput(majorClass: 0x04, minorClass: 0x04, hasA2DPSink: false),
      "pure Bluetooth microphone excluded from output list")
check(!BluetoothAudioPolicy.isAudioOutput(majorClass: 0x05, minorClass: 0x10, hasA2DPSink: false),
      "Bluetooth keyboard excluded from output list")
check(BluetoothAudioPolicy.isAudioOutput(majorClass: 0x00, minorClass: 0x00, hasA2DPSink: true),
      "explicit A2DP Audio Sink SDP record qualifies even with unclassified CoD")

let rawBt = [
    BluetoothDeviceCandidate(address: "20-52-1d-09-6a-73", name: "Jorge's AirPods Pro", majorClass: 4, minorClass: 6, hasA2DPSink: true),
    BluetoothDeviceCandidate(address: "68-f2-1f-62-92-8e", name: "Bose QC Ultra 2 HP", majorClass: 4, minorClass: 1, hasA2DPSink: false),
    BluetoothDeviceCandidate(address: "68:F2:1F:62:92:8E", name: "Bose QC Ultra 2 HP", majorClass: 4, minorClass: 1, hasA2DPSink: false),
    BluetoothDeviceCandidate(address: "1c-57-dc-90-9c-d7", name: "Magic Keyboard", majorClass: 5, minorClass: 16, hasA2DPSink: false),
    BluetoothDeviceCandidate(address: "48-18-8d-9d-88-9d", name: "DualSense Controller", majorClass: 5, minorClass: 2, hasA2DPSink: false),
    BluetoothDeviceCandidate(address: "50-f3-51-cb-53-a1", name: "", majorClass: 4, minorClass: 6, hasA2DPSink: true),
]
let pairedBt = BluetoothAudioPolicy.pairedAudioOutputs(from: rawBt)
check(pairedBt.map(\.name) == ["Bose QC Ultra 2 HP", "Jorge's AirPods Pro"],
      "filters to audio outputs, collapses Classic+LE duplicates, drops unnamed, sorts by name")

func btCoreAudioDevice(_ uid: String, _ name: String, outCh: UInt32 = 2) -> DeviceModel {
    DeviceModel(
        uid: uid, name: name, output_channels: outCh, input_channels: 0,
        output_pair_names: ["Out 1/2"], input_pair_names: [], nominal_sample_rate: 48_000,
        is_default_output: false, is_built_in: false, transport: "bluetooth",
        headphones: false, has_volume: true
    )
}
let connectedSpeakers = [btCoreAudioDevice("BuiltInSpeakerDevice", "MacBook Pro Speakers")]
let connectedAirPods = [
    btCoreAudioDevice("BuiltInSpeakerDevice", "MacBook Pro Speakers"),
    btCoreAudioDevice("20-52-1D-09-6A-73:output", "Jorge's AirPods Pro"),
]
check(BluetoothAudioPolicy.connectableDevices(paired: pairedBt, connected: connectedSpeakers).map(\.name)
      == ["Bose QC Ultra 2 HP", "Jorge's AirPods Pro"],
      "unconnected AirPods appear as connectable before CoreAudio mounts them")
check(BluetoothAudioPolicy.connectableDevices(paired: pairedBt, connected: connectedAirPods).map(\.name)
      == ["Bose QC Ultra 2 HP"],
      "once CoreAudio mounts AirPods they disappear from the connectable Bluetooth section (no duplicates)")

let monoHeadset = btCoreAudioDevice("20-52-1D-09-6A-73:output", "Headset", outCh: 1)
check(!BluetoothAudioPolicy.selectableOutput(monoHeadset, consentGranted: false),
      "setup requires stereo")
check(BluetoothAudioPolicy.selectableOutput(monoHeadset, consentGranted: true),
      "a mounted mono headset remains selectable during a call")
check(BluetoothAudioPolicy.matchingConnectedDevice(address: "20-52-1D-09-6A-73", in: [monoHeadset])?.uid == monoHeadset.uid,
      "a mounted mono headset does not need another Bluetooth connection")
let pendingAirPods = PendingBluetoothConnect(address: "20-52-1D-09-6A-73", name: "Jorge's AirPods Pro", startedAt: t0)
check(BluetoothConnectPolicy.resolve(pending: pendingAirPods, outputDevices: connectedSpeakers, now: t0.addingTimeInterval(3)) == .waiting,
      "keeps waiting while AirPods have not yet appeared in CoreAudio")
check(BluetoothConnectPolicy.resolve(pending: pendingAirPods, outputDevices: connectedAirPods, now: t0.addingTimeInterval(2))
      == .connected(uid: "20-52-1D-09-6A-73:output"),
      "resolves with the CoreAudio UID as soon as AirPods mount")
check(BluetoothConnectPolicy.resolve(pending: pendingAirPods, outputDevices: [btCoreAudioDevice("20-52-1D-09-6A-73:input", "Jorge's AirPods Pro", outCh: 0)], now: t0.addingTimeInterval(2)) == .waiting,
      "ignores input-only Bluetooth HFP endpoint until the stereo output endpoint mounts")
if case .timedOut(let msg) = BluetoothConnectPolicy.resolve(
    pending: pendingAirPods, outputDevices: connectedSpeakers, now: t0.addingTimeInterval(12)
) {
    check(msg.contains("Jorge's AirPods Pro"), "timeout error names the device")
} else {
    check(false, "pending Bluetooth connect must time out after 12 s")
}

// MARK: Header error label (D34)
check(HeaderErrorPolicy.label("Settings file was damaged.") == "Settings problem", "settings are not an audio error")
check(HeaderErrorPolicy.label("Settings could not be saved: Resource busy") == "Settings problem", "settings win over busy")
check(HeaderErrorPolicy.label("DriverBusy") == "Driver busy", "busy driver keeps its label")
check(HeaderErrorPolicy.label("StartFailed(-14)") == "Audio error", "other errors are audio errors")

// MARK: Buffer note (D33)
func bufferNote(wireless: Bool = false, on: Bool = true, running: UInt32, safety: UInt32 = 96) -> String {
    BufferNotePolicy.note(
        wireless: wireless, audioRunning: on, preferred: 64, running: running, safetyFrames: safety)
}
check(bufferNote(running: 512) == "This device runs at 512 samples", "a declined buffer size is shown")
check(bufferNote(running: 64) == "Safety offset 96 frames", "a granted buffer size shows the safety offset")
check(bufferNote(on: false, running: 0, safety: 0).hasPrefix("Safety offset shows"), "no device size while stopped")
check(bufferNote(wireless: true, running: 512) == "Set by wireless output", "wireless keeps its own note")

// MARK: Plug-in favorites and delay (D55)
do {
    let catalog = [item("Alpha EQ"), item("Beta EQ"), item("EQ One")]
    func names(_ q: String) -> [String] {
        PluginSearchPolicy.rank(catalog, query: q, favorites: ["Beta EQ"]).map(\.name)
    }
    check(names("") == ["Beta EQ", "Alpha EQ", "EQ One"], "favorites open the list")
    check(names("eq") == ["EQ One", "Beta EQ", "Alpha EQ"], "a better match still beats a favorite")
    func detail(_ frames: UInt32) -> String {
        PluginLabelPolicy.detail(format: "AudioUnit", delayFrames: frames, sampleRate: 48_000)
    }
    check(detail(0) == "AU" && detail(64) == "AU · 1.3 ms" && detail(1) == "AU · <0.1 ms", "slot delay")
}

// MARK: Which microphones an input can use (D58)
do {
    func dev(_ uid: String, _ channels: UInt32, _ names: [String] = []) -> DeviceModel {
        DeviceModel(
            uid: uid, name: uid, output_channels: 2, input_channels: channels, output_pair_names: [],
            input_pair_names: names, nominal_sample_rate: 48_000, is_default_output: false,
            is_built_in: false, transport: "usb", headphones: false, has_volume: false
        )
    }
    func input(_ id: String, _ left: UInt16, _ uid: String?) -> InputNodeModel {
        InputNodeModel(
            id: id, name: id, kind: .hardware(channels: left), chain: [], bypassed: false,
            device: uid.map { InputDeviceModel(uid: $0, name: $0) }
        )
    }
    let devices = [dev("Speakers", 0), dev("AirPods", 1), dev("Babyface", 4, ["In 1/2", "In 3/4"]), dev("Cam", 3)]
    let own = input("own", 0, nil), airpods = input("air", 0, "AirPods")
    func offered(_ inputs: [InputNodeModel], editing: InputNodeModel? = nil) -> [String] {
        InputChoicePolicy.groups(devices: devices, activeUid: "Babyface", inputs: inputs, editing: editing)
            .flatMap(\.choices).map(\.id)
    }
    check(offered([]) == ["#0", "#2", "AirPods#0", "Cam#0", "Cam#2"], "every device with a microphone, the playing one first")
    check(offered([own, airpods]) == ["#2", "Cam#0", "Cam#2"], "pairs in use are left out")
    check(offered([own, airpods], editing: airpods).contains("AirPods#0"), "but an input can keep its own")
    check(!offered([input("x", 0, "Babyface")]).contains("#0"), "a pair taken by name is not offered twice")
    check(InputChoicePolicy.label(own, devices: devices) == "In 1/2"
        && InputChoicePolicy.label(airpods, devices: []) == "AirPods"
        && InputChoicePolicy.label(input("c", 2, "Cam"), devices: devices) == "Cam 3/4", "the row says which one it uses")
    check(InputChoicePolicy.isShown(airpods, active: devices[0]) && !InputChoicePolicy.isShown(own, active: devices[0]),
          "only inputs of the playing interface hide with it")
    check(TickPolicy.interval(panelVisible: false, now: Date(), boostUntil: .distantPast, microphoneWaiting: true) == 0.1,
          "a waiting microphone is watched closely")
}

// MARK: Where an input goes (D56)
do {
    func input(_ kind: InputKindModel, _ send: InputSendModel? = nil) -> InputNodeModel {
        InputNodeModel(id: "in", name: "Mic", kind: kind, chain: [], bypassed: false, send: send)
    }
    let mic = input(.hardware(channels: 2))
    check(mic.sendLeft == 2 && MixTarget.inputDevice.gain(mic) == .unity, "an input passes straight through")
    check(input(.hardware(channels: 16)).sendLeft == nil, "a pair past the last channel needs choosing")
    check(input(.hardware(channels: 16), InputSendModel(channels: 4, gain: .unity)).sendLeft == 4, "and can be chosen")
    check(MixTarget.inputDevice.locked(input(.system)) != nil, "system audio never goes to the input device")
    check(MixTarget.summary(mic, outputs: []) == "To Sound Zero 3/4", "the row says where it goes")
    let off = input(.hardware(channels: 2), InputSendModel(channels: nil, gain: nil))
    check(MixTarget.summary(off, outputs: []) == "Goes nowhere", "a disconnected input says so")
    let decoded = try? JSONDecoder().decode(InputSendModel.self, from: Data(#"{"channels":null,"gain":null}"#.utf8))
    check(decoded == InputSendModel(channels: nil, gain: nil), "null gain means not connected")
}

// MARK: Preset per device (D52)
do {
    let assigned = [
        "a": DeviceAssignmentModel(preset: .saved("Cans"), device_name: "AirPods"),
        "b": DeviceAssignmentModel(preset: .saved("Cans"), device_name: "Babyface"),
    ]
    let choices = DevicePresetPolicy.choices(connected: [("b", "Babyface"), ("c", "Speakers")], assigned: assigned)
    check(choices.map(\.name) == ["Babyface", "Speakers", "AirPods"], "a device that is away stays in the list")
    check(DevicePresetPolicy.summary(choices, preset: .saved("Cans")) == "2 devices", "several devices are counted")
    check(DevicePresetPolicy.summary(choices, preset: .standard) == "No device", "none says so")
    for json in [#"["Default"]"#, #"[{"Saved":"Cans"}]"#] {
        let decoded = try? JSONDecoder().decode([DevicePresetModel].self, from: Data(json.utf8))
        let back = decoded.flatMap { try? JSONEncoder().encode($0) }.flatMap { String(data: $0, encoding: .utf8) }
        check(back == json, "\(json) reads and writes like the engine's")
    }
    check(PresetValidationPolicy.validateNewName("before device change", existing: []) != nil, "reserved name")
}

if failures > 0 {
    print("\(failures) app policy check(s) failed")
    exit(1)
}
print("App policy checks passed.")
