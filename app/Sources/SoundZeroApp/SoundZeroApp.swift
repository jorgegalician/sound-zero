import AppKit
import SwiftUI

final class SoundZeroAppDelegate: NSObject, NSApplicationDelegate {
    private var sleepObserver: NSObjectProtocol?
    private var wakeObserver: NSObjectProtocol?
    private var resignObserver: NSObjectProtocol?
    private var activityToken: NSObjectProtocol?

    func applicationDidFinishLaunching(_ notification: Notification) {
        _ = notification
        // Prevent macOS App Nap from throttling background timers and dispatch queues when the
        // workspace window is closed, so volume keys and audio control stay immediate while still
        // allowing idle system sleep.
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
        resignObserver = NotificationCenter.default.addObserver(
            forName: NSApplication.willResignActiveNotification, object: nil, queue: .main
        ) { _ in
            MainActor.assumeIsolated { SoundZeroStore.shared.persistLiveState() }
        }
    }

    func applicationWillTerminate(_ notification: Notification) {
        _ = notification
        let ws = NSWorkspace.shared.notificationCenter
        if let o = sleepObserver { ws.removeObserver(o) }
        if let o = wakeObserver { ws.removeObserver(o) }
        if let o = resignObserver { NotificationCenter.default.removeObserver(o) }
        if let token = activityToken {
            ProcessInfo.processInfo.endActivity(token)
            activityToken = nil
        }
        MainActor.assumeIsolated {
            SoundZeroStore.shared.shutdown()
        }
    }
}

@main
struct SoundZeroApp: App {
    @NSApplicationDelegateAdaptor(SoundZeroAppDelegate.self) private var appDelegate
    @State private var store = SoundZeroStore.shared

    var body: some Scene {
        Window("Sound Zero", id: "workspace") {
            SignalFlowWorkspaceView(store: store)
                .frame(minWidth: 920, minHeight: 440)
        }
        .defaultSize(width: 1000, height: 500)

        Settings {
            SettingsView(store: store)
        }

        MenuBarExtra(
            "Sound Zero",
            systemImage: store.globalBypass ? "waveform.slash" : "waveform"
        ) {
            MenuBarPopoverView(store: store)
        }
        .menuBarExtraStyle(.window)
    }
}
