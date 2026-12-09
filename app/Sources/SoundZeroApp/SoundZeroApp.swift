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
    func applicationWillTerminate(_ notification: Notification) {
        _ = notification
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
                .frame(minWidth: 880, minHeight: 420)
        }
        .defaultSize(width: 960, height: 480)

        MenuBarExtra(
            "Sound Zero",
            systemImage: store.globalBypass ? "waveform.slash" : "waveform"
        ) {
            MenuBarPopoverView(store: store)
        }
        .menuBarExtraStyle(.window)
    }
}
