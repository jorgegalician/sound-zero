import Foundation

/// What a chain slot shows for its plug-in.
enum PluginLabelPolicy {
    /// `AU · 1.3 ms`. A plug-in that adds no delay shows only its format.
    static func detail(format: String, delayFrames: UInt32, sampleRate: Double) -> String {
        let kind = format == "AudioUnit" ? "AU" : "VST3"
        guard delayFrames > 0, sampleRate > 0 else { return kind }
        let ms = Double(delayFrames) * 1000 / sampleRate
        return "\(kind) · \(ms < 0.1 ? "<0.1" : String(format: ms < 100 ? "%.1f" : "%.0f", ms)) ms"
    }
}

/// Plug-in search (⌘K) ranking and the Return rule.
enum PluginSearchPolicy {
    /// Favorites come first among equally good matches.
    static func rank(
        _ catalog: [PluginCatalogItem], query raw: String, favorites: Set<String> = []
    ) -> [PluginCatalogItem] {
        let q = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let ranked = catalog.enumerated().compactMap { i, item -> (Int, Int, Int, PluginCatalogItem)? in
            guard let match = q.isEmpty ? 0 : matchRank(item, query: q) else { return nil }
            return (match, favorites.contains(item.id) ? 0 : 1, i, item)
        }
        return ranked.sorted { ($0.0, $0.1, $0.2) < ($1.0, $1.1, $1.2) }.map(\.3)
    }

    private static func matchRank(_ item: PluginCatalogItem, query q: String) -> Int? {
        let name = item.name.lowercased()
        if name.hasPrefix(q) { return 0 }
        let words = name.split(whereSeparator: { !$0.isLetter && !$0.isNumber })
        if words.contains(where: { $0.hasPrefix(q) }) { return 1 }
        return name.contains(q) || item.vendor.lowercased().contains(q) ? 2 : nil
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
