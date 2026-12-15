import Foundation

// Compiled by tools/verify/test_app_policies.sh together with UIPolicies.swift and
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

// Menu-bar meter: full rate while apps play into Sound Zero or Main was heard in the last 2 s.
check(TickPolicy.interval(panelVisible: false, now: t0, boostUntil: .distantPast, meterActive: true) == 0.05,
      "closed but metering → 20 Hz")
let heard = TickPolicy.meterActiveUntil(previous: .distantPast, now: t0, mainPeakDb: -30)
check(heard == t0.addingTimeInterval(2), "an audible Main peak holds the fast rate for 2 s")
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
check(PresetValidationPolicy.validateNewName("NEARFIELD", existing: ["Nearfield"]) != nil, "case-insensitive duplicate rejected")
check(PresetValidationPolicy.validateNewName("Mastering", existing: ["Nearfield"]) == nil, "unique name accepted")
check(PresetValidationPolicy.uniqueCopyName(from: "Nearfield", existing: ["Nearfield", "Nearfield copy"]) == "Nearfield copy copy",
      "duplicate name appends copy cleanly")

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

if failures > 0 {
    print("\(failures) app policy check(s) failed")
    exit(1)
}
print("App policy checks passed.")
