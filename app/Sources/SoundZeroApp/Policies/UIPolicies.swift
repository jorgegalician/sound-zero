import CoreGraphics
import Foundation

/// Pure UI rules, kept free of SwiftUI/AppKit so `tools/verify/gate/test_app_policies.sh` can compile
/// and test them with `swiftc` alone (with `SoundZeroModels.swift`).

/// Stable accessibility identifiers used across Rack, Matrix, Manage presets, Settings, and
/// automated verification journeys (`docs/UI-VERIFICATION.md`).
enum AccessibilityID {
    static let headerPin = "sz.header.pin"
    static let headerStatus = "sz.header.status"
    static let viewRack = "sz.header.view.rack"
    static let viewMatrix = "sz.header.view.matrix"
    static let headerSettings = "sz.header.settings"

    static let rackAddOutput = "sz.rack.add.output"
    static let rackAddInput = "sz.rack.add.input"
    static let rackAddApp = "sz.rack.add.app"
    static let appSearch = "sz.apps.search"
    static func appCandidate(_ id: String) -> String { "sz.apps.add.\(id)" }
    static let mainMute = "sz.main.mute"
    static let rackSystemToggle = "sz.rack.system.toggle"

    static func rackRow(_ id: String) -> String { "sz.rack.row.\(id)" }
    static func rackToggle(_ id: String) -> String { "sz.rack.row.\(id).toggle" }
    static func rackDevice(_ id: String) -> String { "sz.rack.row.\(id).device" }
    static func rackPair(_ id: String) -> String { "sz.rack.row.\(id).pair" }
    static func rackMirror(_ id: String) -> String { "sz.rack.row.\(id).mirror" }
    static func rackSource(_ outId: String, _ inId: String) -> String { "sz.rack.source.\(outId).\(inId)" }
    static func rackGainLink(_ outId: String) -> String { "sz.rack.gain.\(outId)" }
    static func rackRemove(_ id: String) -> String { "sz.rack.remove.\(id)" }

    static func appSlider(_ bundleId: String) -> String { "sz.app.\(bundleId).slider" }
    static func appMute(_ bundleId: String) -> String { "sz.app.\(bundleId).mute" }
    static func appStar(_ bundleId: String) -> String { "sz.app.\(bundleId).star" }
    static func meter(_ nodeId: String) -> String { "sz.meter.\(nodeId)" }

    static func chainBypass(_ ownerId: String) -> String { "sz.chain.\(ownerId).bypass" }
    static func chainAdd(_ ownerId: String) -> String { "sz.chain.\(ownerId).add" }
    static func chainSearch(_ ownerId: String) -> String { "sz.chain.\(ownerId).search" }
    static func chainSlot(_ ownerId: String, _ index: Int) -> String { "sz.chain.\(ownerId).slot.\(index)" }

    static let matrixDevice = "sz.matrix.device"
    static let matrixMainMute = "sz.matrix.main.mute"
    static func matrixCol(_ outId: String) -> String { "sz.matrix.col.\(outId)" }
    static func matrixCell(_ outId: String, _ inId: String) -> String { "sz.matrix.cell.\(outId).\(inId)" }
    static let matrixGainSlider = "sz.matrix.gain.slider"
    static let matrixGainDisconnect = "sz.matrix.gain.disconnect"
    static let matrixGainConnect = "sz.matrix.gain.connect"

    static func monitorMode(_ outId: String, _ mode: MonitorModeModel) -> String {
        "sz.monitor.\(outId).\(mode.rawValue)"
    }

    static let footerPreset = "sz.footer.preset"
    static let footerBypass = "sz.footer.bypass"
    static let presetMenuDefault = "sz.preset.menu.default"
    static let presetMenuManage = "sz.preset.menu.manage"
    static func presetMenuItem(_ name: String) -> String { "sz.preset.menu.\(name)" }

    static let presetsNewName = "sz.presets.newname"
    static let presetsSaveAs = "sz.presets.saveas"
    static let presetsSaveChanges = "sz.presets.savechanges"
    static func presetsRow(_ name: String) -> String { "sz.presets.row.\(name)" }

    static let settingsBuffer = "sz.settings.buffer"
    static let settingsLogin = "sz.settings.login"
    static let settingsDriver = "sz.settings.driver"
    static let settingsUpdates = "sz.settings.updates"
    static let settingsExport = "sz.settings.export"
    static let settingsUnblockAll = "sz.settings.unblock"
    static let settingsUninstall = "sz.settings.uninstall"
    static let settingsQuit = "sz.settings.quit"
}

/// Matrix cell gain interaction rules (1 dB per arrow step or 4 px vertical drag, -60..0 + Mute).
enum RouteGainPolicy {
    static let minSlider = -61
    static let maxSlider = 0
    static let dragPixelsPerDb: CGFloat = 4

    static func step(from current: RouteGainModel, delta: Int) -> RouteGainModel {
        let next = min(maxSlider, max(minSlider, current.sliderInt + delta))
        return RouteGainModel.fromSliderInt(next)
    }

    /// Vertical drag: dragging UP (`translationY < 0`) increases gain (+1 dB per 4 pt).
    static func dragged(from start: RouteGainModel, translationY: CGFloat) -> RouteGainModel {
        let steps = Int((-translationY / dragPixelsPerDb).rounded(.towardZero))
        return step(from: start, delta: steps)
    }
}

/// Layered Escape dismissal rule: the innermost open layer closes first (D23).
enum EscapeAction: Equatable {
    case closePresetMenu
    case closePluginSearch
    case closeSubPage
    case hideTransientPanel
    case collapseRackDrawer
    case none
}

enum EscapePolicy {
    static func resolve(
        presetMenuOpen: Bool,
        searchOpen: Bool,
        subPageOpen: Bool,
        pinned: Bool,
        drawerOpen: Bool
    ) -> EscapeAction {
        if presetMenuOpen { return .closePresetMenu }
        if searchOpen { return .closePluginSearch }
        if subPageOpen { return .closeSubPage }
        if !pinned { return .hideTransientPanel }
        if drawerOpen { return .collapseRackDrawer }
        return .none
    }
}

/// Preset name validation for Save As (Default is protected; duplicates rejected case-insensitively).
enum PresetValidationPolicy {
    static func validateNewName(_ raw: String, existing: [String]) -> String? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty {
            return "Choose a preset name."
        }
        if trimmed.lowercased() == "default" {
            return "Default is a built-in preset. Choose another name."
        }
        if let taken = existing.first(where: { $0.lowercased() == trimmed.lowercased() }) {
            return "A preset named “\(taken)” already exists. Choose another name."
        }
        return nil
    }

    static func uniqueCopyName(from base: String, existing: [String]) -> String {
        let lower = Set(existing.map { $0.lowercased() })
        var candidate = "\(base) copy"
        while lower.contains(candidate.lowercased()) {
            candidate += " copy"
        }
        return candidate
    }
}

/// Pure comparison rules for matching a saved preset (legacy chain-only or full-config)
/// against live `AppStateModel` to drive the footer label and modified (`*`) indicator.
enum PresetMatchPolicy {
    static func sameChain(_ a: [PluginSlotModel], _ b: [PluginSlotModel]) -> Bool {
        a.count == b.count && zip(a, b).allSatisfy { x, y in
            x.plugin_id == y.plugin_id && x.format == y.format
                && (x.status == "Bypassed") == (y.status == "Bypassed")
        }
    }

    private static func sameInputs(_ a: [InputNodeModel], _ b: [InputNodeModel]) -> Bool {
        a.count == b.count && zip(a, b).allSatisfy { x, y in
            x.id == y.id && x.name == y.name && x.kind == y.kind
                && x.isBypassed == y.isBypassed && sameChain(x.chain, y.chain)
        }
    }

    private static func normalizedGains(_ out: OutputNodeModel) -> [String: RouteGainModel] {
        var result: [String: RouteGainModel] = [:]
        for src in out.sources {
            let g = out.source_gains?[src] ?? .unity
            if g != .unity { result[src] = g }
        }
        return result
    }

    private static func sameOutputs(_ a: [OutputNodeModel], _ b: [OutputNodeModel]) -> Bool {
        a.count == b.count && zip(a, b).allSatisfy { x, y in
            x.id == y.id && x.name == y.name && x.channels == y.channels
                && x.is_primary == y.is_primary && x.bypassed == y.bypassed
                && x.sources == y.sources && normalizedGains(x) == normalizedGains(y)
                && x.mirrorsPrimary == y.mirrorsPrimary
                && x.activeMonitorMode == y.activeMonitorMode
                && sameChain(x.chain, y.chain)
        }
    }

    /// Returns `true` when `state` matches `preset`.
    /// When `ignoreMissingDevice` is true (used for the modified `*` indicator on an active
    /// preset), a saved device that is currently disconnected does not mark the preset dirty.
    static func matches(
        _ preset: ChainPresetModel,
        state: AppStateModel,
        connectedDeviceUids: Set<String>,
        ignoreMissingDevice: Bool
    ) -> Bool {
        guard let cfg = preset.config else {
            let primaryChain = state.outputs.first(where: \.is_primary)?.chain ?? []
            return sameChain(preset.primarySlots, primaryChain)
        }
        guard cfg.buffer_frames == state.buffer_frames,
              cfg.isGlobalBypass == state.global_bypass,
              sameInputs(cfg.inputs, state.inputs),
              sameOutputs(cfg.outputs, state.outputs) else {
            return false
        }
        guard state.consent == "Granted" else { return true }
        if cfg.selected_device_uid == state.selected_device_uid { return true }
        if ignoreMissingDevice, let savedUid = cfg.selected_device_uid,
           !connectedDeviceUids.contains(savedUid) {
            return true
        }
        return false
    }
}

/// Where the menu-bar panel's window goes. The frame depends only on the status item and the
/// screen, never on the panel's content height (D16).
enum PanelGeometryPolicy {
    static let gapBelowStatusItem: CGFloat = 6
    static let screenMargin: CGFloat = 8
    static let minHeight: CGFloat = 200

    static func frame(statusItem: CGRect, screen: CGRect, width: CGFloat) -> CGRect {
        var x = statusItem.midX - width / 2
        x = max(screen.minX + screenMargin, min(x, screen.maxX - width - screenMargin))
        let top = statusItem.minY - gapBelowStatusItem
        let height = max(top - screen.minY - screenMargin, minHeight)
        return CGRect(x: x, y: top - height, width: width, height: height)
    }
}

/// What the menu-bar meter shows for each side: instant attack, 26 dB/s release, -60...0 dBFS, red
/// for 1.5 s after a peak above 0 dBFS. It moves once per engine tick (20 Hz while sound plays): a
/// falling bar covers a third of a point in that time, so drawing more often shows nothing new.
struct MenuBarMeterPolicy {
    static let height = 14
    static let floorDb: Float = -60
    static let releaseDbPerSec: Float = 26
    static let clipHold: TimeInterval = 1.5

    struct Bar: Equatable {
        var points = 0
        var clipped = false
    }

    private var levels: [Float] = [-120, -120]
    private var clipUntil: [TimeInterval] = [0, 0]
    private var last: TimeInterval = 0

    static func isOverFullScale(_ peakDbFS: Float) -> Bool {
        peakDbFS > 0
    }

    /// Takes the peaks since the previous call at `now` (monotonic seconds).
    mutating func bars(peaks: [Float], now: TimeInterval) -> [Bar] {
        let fall = Self.releaseDbPerSec * Float(max(0, now - last))
        last = now
        return (0..<2).map { i in
            levels[i] = max(peaks[i], levels[i] - fall)
            if Self.isOverFullScale(peaks[i]) { clipUntil[i] = now + Self.clipHold }
            let fraction = max(0, min(1, (levels[i] - Self.floorDb) / -Self.floorDb))
            return Bar(points: Int((fraction * Float(Self.height)).rounded()), clipped: clipUntil[i] > now)
        }
    }
}

/// UI-side drop counter baseline so clicking the header drop count resets the displayed
/// count to 0 without altering engine diagnostic totals.
enum DropCounterPolicy {
    static func displayed(total: UInt64, baseline: UInt64) -> UInt64 {
        total >= baseline ? total - baseline : total
    }

    static func nextBaseline(total: UInt64, baseline: UInt64) -> UInt64 {
        total < baseline ? 0 : baseline
    }
}

enum TickPolicy {
    static let visibleInterval: TimeInterval = 0.05
    static let closedInterval: TimeInterval = 0.5
    static let appVolumeInterval: TimeInterval = 0.1
    static let boostDuration: TimeInterval = 3
    /// Long enough for the menu-bar bars to fall from above full scale to empty.
    static let meterHoldDuration: TimeInterval = 3
    static let audibleDb: Float = -80

    static func interval(
        panelVisible: Bool, now: Date, boostUntil: Date, appVolumesSet: Bool = false,
        meterActive: Bool = false, connectingBluetooth: Bool = false
    ) -> TimeInterval {
        if panelVisible || meterActive || connectingBluetooth || now < boostUntil { return visibleInterval }
        return appVolumesSet ? appVolumeInterval : closedInterval
    }

    static func boostUntil(
        previous: Date, now: Date, lateBefore: UInt64, lateNow: UInt64
    ) -> Date {
        lateNow > lateBefore ? now.addingTimeInterval(boostDuration) : previous
    }

    static func meterActiveUntil(previous: Date, now: Date, mainPeakDb: Float) -> Date {
        mainPeakDb > audibleDb ? now.addingTimeInterval(meterHoldDuration) : previous
    }
}

/// SF Symbol for the active output device in the menu bar (D19).
enum DeviceIconPolicy {
    static let fallback = "speaker.wave.2"
    static let noDevice = "speaker.slash"

    static func symbol(for device: DeviceModel?) -> String {
        guard let d = device else { return noDevice }
        return symbol(name: d.name, transport: d.transport, headphones: d.headphones)
    }

    static func symbol(name: String, transport: String, headphones: Bool) -> String {
        let n = name.lowercased()
        let byName: [(String, String)] = [
            ("airpods max", "airpodsmax"), ("airpods pro", "airpodspro"), ("airpods", "airpods"),
            ("homepod mini", "homepodmini"), ("homepod", "homepod"), ("beats", "beats.headphones"),
        ]
        if let hit = byName.first(where: { n.contains($0.0) }) { return hit.1 }
        if headphones || n.contains("headphone") || n.contains("headset") { return "headphones" }
        switch transport {
        case "builtin":
            let macs: [(String, String)] = [
                ("macbook", "laptopcomputer"), ("mac mini", "macmini"), ("imac", "desktopcomputer"),
                ("mac studio", "macstudio"), ("mac pro", "macpro.gen3"),
            ]
            return macs.first(where: { n.contains($0.0) })?.1 ?? fallback
        case "bluetooth":
            return n.contains("speaker") ? "hifispeaker" : "headphones"
        case "airplay":
            return n.contains("tv") ? "appletv" : "airplayaudio"
        case "hdmi", "displayport":
            return n.contains("tv") ? "tv" : "display"
        case "usb", "thunderbolt", "pci", "firewire", "avb":
            return n.contains("display") ? "display" : "hifireceiver"
        case "aggregate":
            return "rectangle.stack"
        case "virtual":
            return "waveform"
        default:
            return fallback
        }
    }
}

/// The note beside the Buffer menu. The menu shows the saved preference; when the running device
/// declined that size, the note says what it runs at instead.
enum BufferNotePolicy {
    static func note(
        wireless: Bool, audioRunning: Bool, preferred: UInt32, running: UInt32, safetyFrames: UInt32
    ) -> String {
        if wireless { return "Set by wireless output" }
        if audioRunning && running != preferred { return "This device runs at \(running) samples" }
        guard safetyFrames > 0 else { return "Safety offset shows once audio is running" }
        return "Safety offset \(safetyFrames) frames"
    }
}

/// The short header label for an error; the band below shows the full message.
/// The core starts every settings-file message with "Settings".
enum HeaderErrorPolicy {
    static func label(_ error: String) -> String {
        if error.hasPrefix("Settings") { return "Settings problem" }
        return error.lowercased().contains("busy") ? "Driver busy" : "Audio error"
    }
}

/// Plug-in search (⌘K) ranking and the Return rule.
enum PluginSearchPolicy {
    static func rank(_ catalog: [PluginCatalogItem], query raw: String) -> [PluginCatalogItem] {
        let q = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !q.isEmpty else { return catalog }
        let ranked = catalog.enumerated().compactMap { i, item -> (Int, Int, PluginCatalogItem)? in
            let name = item.name.lowercased()
            if name.hasPrefix(q) { return (0, i, item) }
            let words = name.split(whereSeparator: { !$0.isLetter && !$0.isNumber })
            if words.contains(where: { $0.hasPrefix(q) }) { return (1, i, item) }
            if name.contains(q) || item.vendor.lowercased().contains(q) { return (2, i, item) }
            return nil
        }
        return ranked.sorted { ($0.0, $0.1) < ($1.0, $1.1) }.map(\.2)
    }

    /// What an empty result list means: still scanning, nothing installed, or nothing matching.
    static func emptyMessage(loading: Bool, installedCount: Int) -> String {
        if loading { return "Loading plug-ins…" }
        return installedCount == 0 ? "No plug-ins installed" : "No matching plug-ins"
    }

    static func pickOnReturn(
        query: String, usedArrows: Bool, highlighted: Int, resultCount: Int
    ) -> Int? {
        let typed = !query.trimmingCharacters(in: .whitespaces).isEmpty
        guard typed || usedArrows, highlighted >= 0, highlighted < resultCount else { return nil }
        return highlighted
    }
}
