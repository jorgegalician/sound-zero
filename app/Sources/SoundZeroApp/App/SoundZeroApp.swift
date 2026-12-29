import AppKit
import SwiftUI

final class SoundZeroAppDelegate: NSObject, NSApplicationDelegate {
    private var sleepObserver: NSObjectProtocol?
    private var wakeObserver: NSObjectProtocol?
    private var activityToken: NSObjectProtocol?
    private var updates: AppUpdates?

    func applicationDidFinishLaunching(_ notification: Notification) {
        _ = notification
        // Enforce single-instance execution across bundle paths (D27): if another instance
        // already holds `control.sock.lock`, `sz_app_new()` returns NULL without touching state,
        // crash sentinels, or CoreAudio, and this duplicate exits immediately without creating a
        // second menu-bar item.
        let isPrimary = MainActor.assumeIsolated { SoundZeroStore.shared.hasLiveHandle }
        guard isPrimary else {
            fputs("Sound Zero is already running; exiting duplicate instance.\n", stderr)
            NSApp.terminate(nil)
            return
        }
        // Prevent macOS App Nap from throttling background timers and dispatch queues while the
        // popover is closed, so volume keys and audio control stay immediate while still allowing
        // idle system sleep.
        activityToken = ProcessInfo.processInfo.beginActivity(
            options: [.userInitiatedAllowingIdleSystemSleep, .latencyCritical],
            reason: "Real-time audio routing and immediate hardware volume control"
        )
        let ws = NSWorkspace.shared.notificationCenter
        sleepObserver = ws.addObserver(
            forName: NSWorkspace.willSleepNotification, object: nil, queue: .main
        ) { _ in
            MainActor.assumeIsolated { SoundZeroStore.shared.handleSleep() }
        }
        wakeObserver = ws.addObserver(
            forName: NSWorkspace.didWakeNotification, object: nil, queue: .main
        ) { _ in
            MainActor.assumeIsolated { SoundZeroStore.shared.handleWake() }
        }
        MainActor.assumeIsolated {
            let panel = PanelController(store: SoundZeroStore.shared)
            SoundZeroApp.panel = panel
            let updates = AppUpdates { [weak panel] in panel?.showAvailableUpdate($0) }
            self.updates = updates
            panel.onCheckForUpdates { updates.check() }
            updates.start()
        }
    }

    func applicationWillTerminate(_ notification: Notification) {
        _ = notification
        let ws = NSWorkspace.shared.notificationCenter
        if let o = sleepObserver { ws.removeObserver(o) }
        if let o = wakeObserver { ws.removeObserver(o) }
        if let token = activityToken {
            ProcessInfo.processInfo.endActivity(token)
            activityToken = nil
        }
        MainActor.assumeIsolated {
            guard SoundZeroStore.shared.hasLiveHandle else { return }
            SoundZeroStore.shared.persistLiveState()
            SoundZeroStore.shared.shutdown()
        }
    }
}

/// Menu-bar app (`LSUIElement`): the status item and its panel are the whole UI
/// (`PanelController`). The empty `Settings` scene only satisfies `App`'s scene requirement.
@main
struct SoundZeroApp: App {
    @NSApplicationDelegateAdaptor(SoundZeroAppDelegate.self) private var appDelegate
    @MainActor static var panel: PanelController?

    var body: some Scene {
        Settings {
            EmptyView()
        }
        .commands {
            CommandGroup(replacing: .appSettings) {
                Button("Settings…") { SoundZeroApp.panel?.showSettings() }.keyboardShortcut(",")
            }
        }
    }
}
