import AppKit
import Observation
import SwiftUI

enum MixView: Equatable {
    case rack
    case matrix
}

/// UI-only panel state shared between `PanelController` and the SwiftUI views.
/// Transient navigation lives here; audio mix state lives in `SoundZeroStore` / `sz-model`.
@MainActor
@Observable
final class PanelState {
    var pinned = false
    var view: MixView = .rack
    /// Manage presets covers the Rack or Matrix while it is open.
    var managingPresets = false
    /// Single open Rack signal drawer (Outputs or hardware Inputs), independent of `appsExpanded`.
    var openNodeId: String? = nil
    /// Independent System app-list disclosure in Rack.
    var appsExpanded = true
    var appPickerOpen = false
    /// Selected output column and source row in Matrix (also targeted by Rack's `Gain…` and `⌘K`).
    var selectedOutputId: String = "primary"
    var selectedSourceId: String = "system"
    /// Node whose inline plug-in search (`⌘K`) is open, if any.
    var searchNodeId: String? = nil
    var presetPickerOpen = false
    /// Preserved across repeated in-place preset recalls inside Manage presets.
    var presetDraftName = ""
    /// Optional inline validation message in Manage presets.
    var presetValidationMessage: String? = nil
    /// Version of an update Sparkle found by itself and the user has not seen yet.
    var availableUpdate: String? = nil
    var appVersion = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? ""

    /// Attached by `PanelController` after the first draw. Views call the methods below: a view that
    /// kept one of these closures would keep the empty one.
    @ObservationIgnored fileprivate var onTogglePin: () -> Void = {}
    @ObservationIgnored fileprivate var onContentHeight: (CGFloat) -> Void = { _ in }
    @ObservationIgnored fileprivate var onDismiss: () -> Void = {}
    @ObservationIgnored fileprivate var onOpenSettings: () -> Void = {}
    @ObservationIgnored fileprivate var onCheckForUpdates: () -> Void = {}

    func togglePin() { onTogglePin() }
    func contentHeightChanged(_ height: CGFloat) { onContentHeight(height) }
    func openSettings() { onOpenSettings() }
    func checkForUpdates() { onCheckForUpdates() }

    func toggleDrawer(_ nodeId: String, selectOutput: Bool = false) {
        searchNodeId = nil
        if openNodeId == nodeId {
            openNodeId = nil
        } else {
            openNodeId = nodeId
            if selectOutput { selectedOutputId = nodeId }
        }
    }

    func switchView(_ next: MixView) {
        view = next
        managingPresets = false
        searchNodeId = nil
        appPickerOpen = false
        presetPickerOpen = false
    }

    func openMatrixForOutput(_ outputId: String, preferredSourceId: String?) {
        selectedOutputId = outputId
        if let src = preferredSourceId {
            selectedSourceId = src
        }
        view = .matrix
        managingPresets = false
        searchNodeId = nil
        appPickerOpen = false
        presetPickerOpen = false
    }

    /// Executes layered Escape dismissal (`EscapePolicy`). Returns `true` if handled locally.
    @discardableResult
    func handleEscape() -> Bool {
        if appPickerOpen && !presetPickerOpen {
            appPickerOpen = false
            return true
        }
        switch EscapePolicy.resolve(
            presetMenuOpen: presetPickerOpen,
            searchOpen: searchNodeId != nil,
            subPageOpen: managingPresets,
            pinned: pinned,
            drawerOpen: openNodeId != nil
        ) {
        case .closePresetMenu:
            presetPickerOpen = false
            return true
        case .closePluginSearch:
            searchNodeId = nil
            return true
        case .closeSubPage:
            managingPresets = false
            return true
        case .hideTransientPanel:
            onDismiss()
            return true
        case .collapseRackDrawer:
            openNodeId = nil
            return true
        case .none:
            return false
        }
    }
}

/// Borderless panel that can take keyboard focus without activating the app, like a menu-bar popover.
final class SZPanel: NSPanel {
    var onCancel: () -> Void = {}
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }
    override func cancelOperation(_ sender: Any?) { onCancel() }
}

/// Owns the status item and the 620 pt Rack + Matrix panel.
@MainActor
final class PanelController: NSObject {
    private let store: SoundZeroStore
    private let ui = PanelState()
    private let statusItem = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
    private let status: MenuBarStatus
    private let panel: SZPanel
    private let hosting: NSHostingView<AnyView>
    private lazy var settings = SettingsWindow(store: store, ui: ui)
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
        status = MenuBarStatus(item: statusItem)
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
        panel.onCancel = { [weak self] in self?.ui.handleEscape() }

        ui.onTogglePin = { [weak self] in self?.setPinned(!(self?.ui.pinned ?? false)) }
        ui.onContentHeight = { [weak self] h in self?.contentHeightChanged(to: h) }
        ui.onDismiss = { [weak self] in self?.hide() }
        ui.onOpenSettings = { [weak self] in self?.showSettings() }

        if let button = statusItem.button {
            button.target = self
            button.action = #selector(statusItemClicked)
            button.sendAction(on: [.leftMouseUp, .rightMouseUp])
        }
        store.onMainPeaks = { [status] l, r in status.ingest(left: l, right: r) }
        observeStatusIcon()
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
        store.persistLiveState()
        ui.appPickerOpen = false
        ui.searchNodeId = nil
        ui.presetPickerOpen = false
        statusItem.button?.highlight(false)
    }

    func showSettings() {
        hideIfTransient()
        settings.show()
    }

    func showAvailableUpdate(_ version: String?) { ui.availableUpdate = version }

    /// The panel floats above ordinary windows, so an unpinned one makes room for Sparkle's.
    func onCheckForUpdates(_ check: @escaping () -> Void) {
        ui.onCheckForUpdates = { [weak self] in
            self?.hideIfTransient()
            check()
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

    private func contentHeightChanged(to height: CGFloat) {
        let h = ceil(height)
        guard abs(h - contentHeight) > 0.5 else { return }
        contentHeight = h
        shadowTicksLeft = 24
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
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.hideIfTransient() }
        }
        localMonitor = NSEvent.addLocalMonitorForEvents(
            matching: [.leftMouseDown, .rightMouseDown]
        ) { [weak self] event in
            MainActor.assumeIsolated {
                self?.clickInApp(window: event.window)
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

    fileprivate func clickInApp(window: NSWindow?) {
        guard let window, window !== panel, window !== statusItem.button?.window,
              !(window.className.contains("Menu")) else { return }
        hideIfTransient()
    }

    private func observeStatusIcon() {
        withObservationTracking {
            status.update(
                device: store.activeDevice, muted: store.deviceMuted == true, bypassed: store.globalBypass
            )
        } onChange: { [weak self] in
            Task { @MainActor in self?.observeStatusIcon() }
        }
    }
}
