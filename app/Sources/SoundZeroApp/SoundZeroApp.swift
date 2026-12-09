import AppKit
import CSoundZeroFFI
import Darwin
import SwiftUI

@main
enum SoundZeroMain {
    static func main() {
        let args = CommandLine.arguments
        if let idx = args.firstIndex(of: "--sz-scan-vst3"), idx + 1 < args.count {
            let path = args[idx + 1]
            let rc = path.withCString { sz_app_run_vst3_scan_child($0) }
            Darwin.exit(rc)
        }
        SoundZeroApp.main()
    }
}

final class SoundZeroAppDelegate: NSObject, NSApplicationDelegate {
    private var sleepObserver: NSObjectProtocol?
    private var wakeObserver: NSObjectProtocol?
    private var resignObserver: NSObjectProtocol?

    func applicationDidFinishLaunching(_ notification: Notification) {
        _ = notification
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
        MainActor.assumeIsolated {
            SoundZeroStore.shared.shutdown()
        }
    }
}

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
