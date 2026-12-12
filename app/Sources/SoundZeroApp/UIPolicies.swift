import CoreGraphics
import Foundation

/// Pure UI rules, kept free of SwiftUI/AppKit so `tools/verify/test_app_policies.sh` can compile
/// and test them with `swiftc` alone (with `SoundZeroModels.swift`).

/// Where the menu-bar panel's window goes. The frame depends only on the status item and the
/// screen, never on the panel's content height: resizing the window while SwiftUI animates a row
/// or the settings opening made NSHostingView re-place the content outside the animation, so the
/// panel's top edge jumped down and slid back. The window stays this size while open and the
/// panel is drawn at its top (the rest is transparent, so clicks fall through).
enum PanelGeometryPolicy {
    static let gapBelowStatusItem: CGFloat = 6
    static let screenMargin: CGFloat = 8
    static let minHeight: CGFloat = 200

    /// `statusItem` and `screen` (the visible frame) in AppKit screen coordinates (origin bottom-left).
    static func frame(statusItem: CGRect, screen: CGRect, width: CGFloat) -> CGRect {
        var x = statusItem.midX - width / 2
        x = max(screen.minX + screenMargin, min(x, screen.maxX - width - screenMargin))
        let top = statusItem.minY - gapBelowStatusItem
        let height = max(top - screen.minY - screenMargin, minHeight)
        return CGRect(x: x, y: top - height, width: width, height: height)
    }
}

/// How often the store polls the engine.
enum TickPolicy {
    /// 20 Hz while the panel is on screen or the menu-bar meter has something to show.
    static let visibleInterval: TimeInterval = 0.05
    /// ~2 Hz while closed and quiet.
    static let closedInterval: TimeInterval = 0.5
    /// Closed rate once any app is turned down: the tick is what applies an app's volume to a
    /// client that just connected, so it starts at full level for at most this long.
    static let appVolumeInterval: TimeInterval = 0.1
    /// After a dropout the closed tick runs at full rate for this long: the safety tuner raises the
    /// offset one step per tick that saw late callbacks, so at 2 Hz it would recover 10× slower.
    static let boostDuration: TimeInterval = 3
    /// The menu-bar meter keeps the full rate this long after Main was last heard, so its bars
    /// fall back to the floor smoothly before the tick slows down.
    static let meterHoldDuration: TimeInterval = 2
    /// Main peaks at or below this read as silence (the meter's floor is -60 dBFS).
    static let audibleDb: Float = -80

    /// `meterActive`: apps are playing into Sound Zero or Main was heard recently
    /// (`meterActiveUntil`), so the menu-bar meter needs the full rate.
    static func interval(
        panelVisible: Bool, now: Date, boostUntil: Date, appVolumesSet: Bool = false,
        meterActive: Bool = false
    ) -> TimeInterval {
        if panelVisible || meterActive || now < boostUntil { return visibleInterval }
        return appVolumesSet ? appVolumeInterval : closedInterval
    }

    /// New boost deadline after a tick: extended only when the dropout count went up.
    static func boostUntil(
        previous: Date, now: Date, lateBefore: UInt64, lateNow: UInt64
    ) -> Date {
        lateNow > lateBefore ? now.addingTimeInterval(boostDuration) : previous
    }

    /// New menu-bar meter deadline after a tick that read Main's peak `mainPeakDb`.
    static func meterActiveUntil(previous: Date, now: Date, mainPeakDb: Float) -> Date {
        mainPeakDb > audibleDb ? now.addingTimeInterval(meterHoldDuration) : previous
    }
}

/// SF Symbol for the active output device in the menu bar: the product when the name says it
/// (AirPods, HomePod, the Mac's own speakers), else what the transport implies.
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
            // Studio Display and other monitors with speakers arrive over USB/Thunderbolt.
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

/// Plug-in search (⌘K) ranking and the Return rule.
enum PluginSearchPolicy {
    /// Name prefix first ("pro" → Pro-Q 4), then a word prefix, then any substring or vendor;
    /// catalog order within each rank. Empty query keeps the whole catalog.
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

    /// Return inserts only once the list was narrowed by typing or a result was picked with the
    /// arrows, so a stray Return never drops the alphabetically first plug-in into a chain.
    static func pickOnReturn(
        query: String, usedArrows: Bool, highlighted: Int, resultCount: Int
    ) -> Int? {
        let typed = !query.trimmingCharacters(in: .whitespaces).isEmpty
        guard typed || usedArrows, highlighted >= 0, highlighted < resultCount else { return nil }
        return highlighted
    }
}
