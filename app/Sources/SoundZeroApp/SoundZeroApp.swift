import AppKit
import SwiftUI

final class SoundZeroAppDelegate: NSObject, NSApplicationDelegate {
    func applicationWillTerminate(_ notification: Notification) {
        (void_notify(notification))
        Task { @MainActor in
            SoundZeroStore.shared.shutdown()
        }
    }

    private func void_notify(_ n: Notification) { _ = n }
}

@main
struct SoundZeroApp: App {
    @NSApplicationDelegateAdaptor(SoundZeroAppDelegate.self) private var appDelegate
    @State private var store = SoundZeroStore.shared

    var body: some Scene {
        WindowGroup("Sound Zero", id: "workspace") {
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
