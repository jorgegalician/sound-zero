import Foundation

struct InstalledApp: Identifiable, Sendable {
    let id: String
    let name: String
    let path: String

    /// Scan only on demand, off the main actor. Never descend into an app's bundled helpers.
    static func discover(in roots: [URL] = FileManager.default.urls(
        for: .applicationDirectory, in: [.userDomainMask, .localDomainMask, .systemDomainMask]
    )) async -> [InstalledApp] {
        let files = FileManager.default
        var byID: [String: InstalledApp] = [:]
        for root in roots {
            guard let entries = files.enumerator(
                at: root, includingPropertiesForKeys: nil,
                options: [.skipsHiddenFiles, .skipsPackageDescendants]
            ) else { continue }
            while let url = entries.nextObject() as? URL {
                if Task.isCancelled { return [] }
                guard url.pathExtension.lowercased() == "app" else { continue }
                entries.skipDescendants()
                guard let bundle = Bundle(url: url), let id = bundle.bundleIdentifier,
                      !id.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                      id != "com.soundzero.app", byID[id] == nil else { continue }
                let name = bundle.object(forInfoDictionaryKey: "CFBundleDisplayName") as? String
                    ?? bundle.object(forInfoDictionaryKey: "CFBundleName") as? String
                    ?? url.deletingPathExtension().lastPathComponent
                byID[id] = InstalledApp(id: id, name: name, path: url.path)
            }
        }
        return byID.values.sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
    }

    static func matches(_ catalog: [InstalledApp], query: String, excluding rows: [AppRowModel]) -> [InstalledApp] {
        let visible = Set(rows.map(\.id))
        let term = query.trimmingCharacters(in: .whitespacesAndNewlines)
        return catalog.filter {
            !visible.contains($0.id) && (term.isEmpty || $0.name.localizedStandardContains(term)
                || $0.id.localizedStandardContains(term))
        }
    }
}
