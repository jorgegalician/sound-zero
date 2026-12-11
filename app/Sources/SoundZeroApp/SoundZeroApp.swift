import AppKit
import SwiftUI

final class SoundZeroAppDelegate: NSObject, NSApplicationDelegate {
    private var sleepObserver: NSObjectProtocol?
    private var wakeObserver: NSObjectProtocol?
    private var activityToken: NSObjectProtocol?

    func applicationDidFinishLaunching(_ notification: Notification) {
        _ = notification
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
            SoundZeroApp.panel = PanelController(store: SoundZeroStore.shared)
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
    }
}
