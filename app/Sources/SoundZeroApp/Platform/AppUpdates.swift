import Sparkle

/// In-app updates through Sparkle (D48): the app's only network use, and the only file that imports it.
/// Sparkle asks on the second launch whether to check automatically, then shows its own windows.
@MainActor
final class AppUpdates: NSObject {
    private let onAvailable: (String?) -> Void
    private lazy var controller = SPUStandardUpdaterController(
        startingUpdater: false, updaterDelegate: nil, userDriverDelegate: self)

    /// `onAvailable` gets the version of an update that is waiting for the user, then `nil`.
    init(onAvailable: @escaping (String?) -> Void) {
        self.onAvailable = onAvailable
    }

    func start() { controller.startUpdater() }

    /// Also brings an update that is already waiting to the front.
    func check() { controller.checkForUpdates(nil) }
}

/// Without a Dock icon, a window that opens behind other apps is lost. When Sparkle would not take the
/// focus for an update it found by itself, the panel mentions the update instead.
extension AppUpdates: @preconcurrency SPUStandardUserDriverDelegate {
    var supportsGentleScheduledUpdateReminders: Bool { true }

    func standardUserDriverShouldHandleShowingScheduledUpdate(
        _ update: SUAppcastItem, andInImmediateFocus immediateFocus: Bool
    ) -> Bool {
        immediateFocus
    }

    func standardUserDriverWillHandleShowingUpdate(
        _ handleShowingUpdate: Bool, forUpdate update: SUAppcastItem, state: SPUUserUpdateState
    ) {
        if !handleShowingUpdate { onAvailable(update.displayVersionString) }
    }

    func standardUserDriverDidReceiveUserAttention(forUpdate update: SUAppcastItem) { onAvailable(nil) }

    func standardUserDriverWillFinishUpdateSession() { onAvailable(nil) }
}
