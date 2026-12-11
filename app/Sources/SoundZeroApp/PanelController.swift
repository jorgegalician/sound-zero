import AppKit
import Observation
import SwiftUI

/// UI-only panel state shared between the controller and the SwiftUI content.
@MainActor
@Observable
final class PanelState {
    var pinned = false
    var settingsOpen = false
    var expanded: Set<String> = []
    /// Input or output whose chain shows the plug-in search (⌘K), if any.
    var searchNodeId: String?
    @ObservationIgnored var onTogglePin: () -> Void = {}
    @ObservationIgnored var onContentHeight: (CGFloat) -> Void = { _ in }
    @ObservationIgnored var onDismiss: () -> Void = {}

    func toggle(_ rowId: String) {
        if expanded.contains(rowId) {
            expanded.remove(rowId)
            if searchNodeId == rowId { searchNodeId = nil }
        } else {
            expanded.insert(rowId)
        }
    }
}

/// Borderless panel that can take keyboard focus (search field, preset name) without
/// activating the app, like a menu-bar popover.
final class SZPanel: NSPanel {
    var onCancel: () -> Void = {}
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }
    override func cancelOperation(_ sender: Any?) { onCancel() }
}

/// Owns the status item and the 620 pt panel. Unpinned it behaves like a popover (anchored under
/// the status item, closes on an outside click or Esc); pinned it is a floating window that stays
/// put and can be dragged by its header.
@MainActor
final class PanelController: NSObject {
    private let store: SoundZeroStore
    private let ui = PanelState()
    private let statusItem = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
    private let panel: SZPanel
    private let hosting: NSHostingView<AnyView>
    private var globalMonitor: Any?
    private var localMonitor: Any?
    private var contentHeight: CGFloat = 300
    private var shadowTimer: Timer?
    private var shadowTicksLeft = 0

    init(store: SoundZeroStore) {
        self.store = store
        panel = SZPanel(
            contentRect: NSRect(x: 0, y: 0, width: PopoverView.width, height: 300),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered, defer: true
        )
        hosting = NSHostingView(rootView: AnyView(PopoverView(store: store, ui: ui)))
        super.init()

        hosting.sizingOptions = []
        panel.contentView = hosting
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = true
        panel.level = .statusBar
        panel.isMovable = false
        panel.hidesOnDeactivate = false
        panel.isReleasedWhenClosed = false
        panel.animationBehavior = .utilityWindow
        panel.collectionBehavior = [.moveToActiveSpace, .fullScreenAuxiliary]
        panel.appearance = NSAppearance(named: .darkAqua)
        panel.onCancel = { [weak self] in self?.escape() }

        ui.onTogglePin = { [weak self] in self?.setPinned(!(self?.ui.pinned ?? false)) }
        ui.onContentHeight = { [weak self] h in self?.contentHeightChanged(to: h) }
        ui.onDismiss = { [weak self] in self?.hide() }

        if let button = statusItem.button {
            button.target = self
            button.action = #selector(statusItemClicked)
            button.sendAction(on: [.leftMouseUp, .rightMouseUp])
            button.setAccessibilityLabel("Sound Zero")
        }
        observeBypassIcon()
    }

    var isVisible: Bool { panel.isVisible }

    @objc private func statusItemClicked() {
        if panel.isVisible { hide() } else { show() }
    }

    func show() {
        if !ui.pinned { anchorUnderStatusItem() }
        panel.orderFrontRegardless()
        panel.makeKey()
        installMonitors()
        MeterClock.shared.start(on: hosting)
        store.setPanelVisible(true)
        statusItem.button?.highlight(true)
    }

    func hide() {
        panel.orderOut(nil)
        removeMonitors()
        MeterClock.shared.stop()
        store.setPanelVisible(false)
        // Capture plug-in editor tweaks to disk, as the old window did on resign-active.
        store.persistLiveState()
        ui.searchNodeId = nil
        statusItem.button?.highlight(false)
    }

    private func escape() {
        if ui.searchNodeId != nil {
            ui.searchNodeId = nil
        } else if !ui.pinned {
            hide()
        }
    }

    private func setPinned(_ pinned: Bool) {
        ui.pinned = pinned
        panel.isMovable = pinned
        panel.level = pinned ? .floating : .statusBar
        if pinned {
            removeMonitors()
        } else {
            anchorUnderStatusItem()
            installMonitors()
        }
    }

    private func anchorUnderStatusItem() {
        guard let buttonWindow = statusItem.button?.window else { return }
        let item = buttonWindow.frame
        let screen = buttonWindow.screen?.visibleFrame ?? NSScreen.main?.visibleFrame ?? item
        panel.setFrame(
            PanelGeometryPolicy.frame(statusItem: item, screen: screen, width: PopoverView.width),
            display: true
        )
    }

    /// The panel grew or shrank (a row opening, settings). The window keeps its size: resizing it
    /// mid-animation makes NSHostingView re-place the content outside the animation, so the top
    /// edge jumped down by half the growth and slid back. Only the window-server shadow, which
    /// follows the drawn shape, needs refreshing while SwiftUI animates.
    private func contentHeightChanged(to height: CGFloat) {
        let h = ceil(height)
        guard abs(h - contentHeight) > 0.5 else { return }
        contentHeight = h
        shadowTicksLeft = 24  // ~0.4 s at 60 Hz, longer than the 0.18-0.2 s row/settings animations
        guard shadowTimer == nil else { return }
        shadowTimer = Timer.scheduledTimer(withTimeInterval: 1.0 / 60, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.shadowTick() }
        }
    }

    private func shadowTick() {
        panel.invalidateShadow()
        shadowTicksLeft -= 1
        if shadowTicksLeft <= 0 {
            shadowTimer?.invalidate()
            shadowTimer = nil
        }
    }

    private func installMonitors() {
        guard !ui.pinned, globalMonitor == nil else { return }
        globalMonitor = NSEvent.addGlobalMonitorForEvents(
            matching: [.leftMouseDown, .rightMouseDown]
        ) { _ in
            MainActor.assumeIsolated { SoundZeroApp.panel?.hideIfTransient() }
        }
        localMonitor = NSEvent.addLocalMonitorForEvents(
            matching: [.leftMouseDown, .rightMouseDown]
        ) { event in
            MainActor.assumeIsolated {
                SoundZeroApp.panel?.clickInApp(window: event.window)
            }
            return event
        }
    }

    private func removeMonitors() {
        if let m = globalMonitor { NSEvent.removeMonitor(m) }
        if let m = localMonitor { NSEvent.removeMonitor(m) }
        globalMonitor = nil
        localMonitor = nil
    }

    fileprivate func hideIfTransient() {
        if !ui.pinned && panel.isVisible { hide() }
    }

    /// A click in another of our windows (a plug-in editor) closes the unpinned popover; clicks
    /// in the panel itself, its menus, or the status item do not.
    fileprivate func clickInApp(window: NSWindow?) {
        guard let window, window !== panel, window !== statusItem.button?.window,
              !(window.className.contains("Menu")) else { return }
        hideIfTransient()
    }

    /// Status item glyph: three static bars (the board's menu-bar meter), dimmed when bypassed.
    private func observeBypassIcon() {
        withObservationTracking {
            statusItem.button?.image = Self.statusImage(bypassed: store.globalBypass)
        } onChange: {
            Task { @MainActor [weak self] in self?.observeBypassIcon() }
        }
    }

    private static func statusImage(bypassed: Bool) -> NSImage {
        let img = NSImage(size: NSSize(width: 18, height: 16), flipped: false) { _ in
            NSColor.black.withAlphaComponent(bypassed ? 0.35 : 1).setFill()
            for (i, h) in [7.0, 12.0, 9.0].enumerated() {
                NSBezierPath(rect: NSRect(x: 4.5 + Double(i) * 3.5, y: 2, width: 2.5, height: h)).fill()
            }
            return true
        }
        img.isTemplate = true
        img.accessibilityDescription = bypassed ? "Sound Zero, bypassed" : "Sound Zero"
        return img
    }
}
