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
    /// 20 Hz while the panel is on screen (meters), ~2 Hz while it is closed.
    static let visibleInterval: TimeInterval = 0.05
    static let closedInterval: TimeInterval = 0.5
    /// Closed rate once any app is turned down: the tick is what applies an app's volume to a
    /// client that just connected, so it starts at full level for at most this long.
    static let appVolumeInterval: TimeInterval = 0.1
    /// After a dropout the closed tick runs at full rate for this long: the safety tuner raises the
    /// offset one step per tick that saw late callbacks, so at 2 Hz it would recover 10× slower.
    static let boostDuration: TimeInterval = 3

    static func interval(
        panelVisible: Bool, now: Date, boostUntil: Date, appVolumesSet: Bool = false
    ) -> TimeInterval {
        if panelVisible || now < boostUntil { return visibleInterval }
        return appVolumesSet ? appVolumeInterval : closedInterval
    }

    /// New boost deadline after a tick: extended only when the dropout count went up.
    static func boostUntil(
        previous: Date, now: Date, lateBefore: UInt64, lateNow: UInt64
    ) -> Date {
        lateNow > lateBefore ? now.addingTimeInterval(boostDuration) : previous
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
