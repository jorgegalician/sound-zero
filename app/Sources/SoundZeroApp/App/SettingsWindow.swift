import AppKit
import SwiftUI

/// Settings in a window of its own (D57). Made on first use and kept, so it reopens where it was.
@MainActor
final class SettingsWindow {
    private let store: SoundZeroStore
    private let ui: PanelState
    private var window: NSWindow?

    init(store: SoundZeroStore, ui: PanelState) {
        self.store = store
        self.ui = ui
    }

    /// A pinned panel floats above ordinary windows, so Settings floats with it.
    func show() {
        let window = window ?? make()
        self.window = window
        window.level = ui.pinned ? .floating : .normal
        NSApp.activate()
        window.makeKeyAndOrderFront(nil)
    }

    private func make() -> NSWindow {
        let content = NSHostingController(
            rootView: SettingsSection(store: store, ui: ui, onClose: { [weak self] in self?.window?.close() })
        )
        content.sizingOptions = .preferredContentSize
        let window = NSWindow(contentViewController: content)
        window.styleMask = [.titled, .closable]
        window.title = "Sound Zero Settings"
        window.appearance = NSAppearance(named: .darkAqua)
        window.backgroundColor = NSColor(hex: 0x111111)
        window.titlebarAppearsTransparent = true
        window.isReleasedWhenClosed = false
        window.collectionBehavior = [.moveToActiveSpace, .fullScreenAuxiliary]
        window.center()
        return window
    }
}
