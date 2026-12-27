import AppKit
import ServiceManagement
import SwiftUI
import UniformTypeIdentifiers

/// In-place Settings subpanel (no Done button, D23).
struct SettingsSection: View {
    let store: SoundZeroStore
    let ui: PanelState
    @State private var launchAtLogin = SMAppService.mainApp.status == .enabled
    @State private var note: String?
    @State private var driverBusy = false

    private static let buffers: [UInt32] = [32, 64, 128, 256, 512]

    var body: some View {
        let h = store.health
        let wireless = h.driverHolding && h.isWireless
        let shownBuffer = wireless ? h.bufferFrames : (store.state?.buffer_frames ?? 64)
        let blocked = store.state?.blocked_plugin_ids ?? []

        VStack(alignment: .leading, spacing: 0) {
            Text("Settings")
                .font(SZFont.ui(13, .semibold))
                .foregroundStyle(Palette.tx)
                .padding(.bottom, 12)
                .frame(maxWidth: .infinity, alignment: .leading)
                .overlay(alignment: .bottom) { Hairline(color: Color(hex: 0x2B2B2B)) }
                .accessibilityAddTraits(.isHeader)

            settingsRow {
                Text("Buffer")
                    .font(SZFont.ui(13, .semibold))
                    .foregroundStyle(Palette.tx)
                Menu {
                    ForEach(Self.buffers, id: \.self) { f in
                        Toggle("\(f) samples", isOn: Binding(
                            get: { store.state?.buffer_frames == f },
                            set: { _ in store.setBufferFrames(f) }
                        ))
                    }
                } label: {
                    DropdownLabel(text: "\(shownBuffer) samples", width: 108, height: 30)
                }
                .plainMenu()
                .disabled(wireless)
                .opacity(wireless ? 0.6 : 1)
                .accessibilityLabel("Buffer size")
                .accessibilityIdentifier(AccessibilityID.settingsBuffer)

                Text(BufferNotePolicy.note(
                    wireless: wireless, audioRunning: h.driverHolding, preferred: shownBuffer,
                    running: h.bufferFrames, safetyFrames: h.safetyFrames
                ))
                    .font(SZFont.ui(12))
                    .monospacedDigit()
                    .foregroundStyle(Palette.mut)
                    .lineLimit(1)
                Spacer(minLength: 0)
            }

            settingsRow {
                CheckBox(
                    title: "Launch at login",
                    isOn: launchAtLogin,
                    accessibilityId: AccessibilityID.settingsLogin
                ) {
                    launchAtLogin.toggle()
                    setLaunchAtLogin(launchAtLogin)
                }
                Spacer(minLength: 0)
            }

            settingsRow {
                Text("Driver · \(store.driverInstalled ? "installed" : "not installed")")
                    .font(SZFont.ui(13))
                    .foregroundStyle(Palette.tx)
                Spacer(minLength: 8)
                if driverBusy { ProgressView().controlSize(.mini) }
                Button(store.driverInstalled ? "Reinstall" : "Install") { installDriver() }
                    .buttonStyle(GhostButtonStyle(height: 30))
                    .disabled(driverBusy)
                    .accessibilityIdentifier(AccessibilityID.settingsDriver)
            }

            settingsRow {
                Text("Version \(ui.appVersion)")
                    .font(SZFont.ui(13))
                    .foregroundStyle(Palette.tx)
                Spacer(minLength: 8)
                Button("Check for Updates…") { ui.onCheckForUpdates() }
                    .buttonStyle(GhostButtonStyle(height: 30))
                    .disabled(driverBusy)
                    .accessibilityIdentifier(AccessibilityID.settingsUpdates)
            }

            settingsRow {
                let drops = h.lateCallbacks == 1 ? "1 dropout" : "\(h.lateCallbacks) dropouts"
                Text("Diagnostics · \(drops)")
                    .font(SZFont.ui(13))
                    .monospacedDigit()
                    .foregroundStyle(Palette.tx)
                Spacer(minLength: 8)
                Button("Export JSON…") { exportDiagnostics() }
                    .buttonStyle(GhostButtonStyle(height: 30))
                    .accessibilityIdentifier(AccessibilityID.settingsExport)
            }

            if !blocked.isEmpty {
                settingsRow {
                    Text("Blocked plug-ins · \(blocked.count)")
                        .font(SZFont.ui(13))
                        .monospacedDigit()
                        .foregroundStyle(Palette.tx)
                    Spacer(minLength: 8)
                    Button("Unblock all") { blocked.forEach(store.unblockPlugin) }
                        .buttonStyle(GhostButtonStyle(height: 30))
                        .accessibilityIdentifier(AccessibilityID.settingsUnblockAll)
                }
            }

            if let note {
                settingsRow {
                    Text(note)
                        .font(SZFont.ui(12))
                        .foregroundStyle(Palette.mut)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }

            HStack(spacing: 10) {
                Button("Uninstall…") { uninstall() }
                    .buttonStyle(GhostButtonStyle(height: 30))
                    .disabled(driverBusy)
                    .accessibilityIdentifier(AccessibilityID.settingsUninstall)
                Spacer(minLength: 8)
                Button {
                    store.shutdown()
                    NSApp.terminate(nil)
                } label: {
                    HStack(spacing: 8) {
                        Text("Quit Sound Zero")
                        Text("⌘Q").foregroundStyle(Palette.mut)
                    }
                }
                .buttonStyle(GhostButtonStyle(height: 30))
                .accessibilityIdentifier(AccessibilityID.settingsQuit)
            }
            .padding(.top, 10)
            .frame(minHeight: 41)
        }
        .padding(.top, 14)
        .padding(.horizontal, 20)
        .padding(.bottom, 16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Palette.toolBg)
    }

    private func settingsRow(@ViewBuilder _ content: () -> some View) -> some View {
        HStack(spacing: 10) { content() }
            .padding(.vertical, 8)
            .frame(minHeight: 44, alignment: .leading)
            .overlay(alignment: .bottom) { Hairline(color: Color(hex: 0x2B2B2B)) }
    }

    private func setLaunchAtLogin(_ enabled: Bool) {
        do {
            if enabled {
                try SMAppService.mainApp.register()
            } else {
                try SMAppService.mainApp.unregister()
            }
            note = SMAppService.mainApp.status == .requiresApproval
                ? "Approve Sound Zero in System Settings › General › Login Items." : nil
        } catch {
            launchAtLogin = SMAppService.mainApp.status == .enabled
            note = "Launch at login needs Sound Zero in /Applications (\(error.localizedDescription))."
        }
    }

    private func installDriver() {
        guard let path = Bundle.main.resourceURL?.appendingPathComponent("SoundZero.driver").path,
              FileManager.default.fileExists(atPath: path) else {
            note = "This build has no embedded SoundZero.driver."
            return
        }
        driverBusy = true
        note = "Installing the driver…"
        Task {
            let failure = await DriverInstaller.run(bundledDriver: path)
            driverBusy = false
            note = failure.map { "Driver install cancelled or failed: \($0)" }
                ?? "Driver installed; Core Audio restarted."
        }
    }

    private func uninstall() {
        guard let script = Bundle.main.resourceURL?.appendingPathComponent("uninstall.sh").path,
              FileManager.default.isExecutableFile(atPath: script) else {
            note = "This build has no bundled uninstaller; run tools/install/uninstall.sh."
            return
        }
        let alert = NSAlert()
        alert.messageText = "Uninstall Sound Zero?"
        alert.informativeText = "Removes the app, the Sound Zero driver and the szctl command. "
            + "Core Audio restarts, so all sound pauses for a moment."
        alert.showsSuppressionButton = true
        alert.suppressionButton?.title = "Also delete settings, chains and presets"
        alert.addButton(withTitle: "Uninstall")
        alert.addButton(withTitle: "Cancel")
        NSApp.activate()
        guard alert.runModal() == .alertFirstButtonReturn else { return }
        let purge = alert.suppressionButton?.state == .on
        let wasLoginItem = SMAppService.mainApp.status == .enabled
        if wasLoginItem { try? SMAppService.mainApp.unregister() }
        driverBusy = true
        note = "Uninstalling…"
        Task {
            let failure = await DriverInstaller.uninstallAll(
                bundledScript: script, userHome: NSHomeDirectory(), purge: purge)
            driverBusy = false
            if let failure {
                if wasLoginItem { try? SMAppService.mainApp.register() }
                note = "Uninstall cancelled or failed: \(failure)"
            } else {
                store.shutdown()
                NSApp.terminate(nil)
            }
        }
    }

    private func exportDiagnostics() {
        guard let json = store.exportDiagnosticsJson() else {
            note = "Couldn't build the diagnostics report."
            return
        }
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.json]
        panel.nameFieldStringValue = "sound-zero-diagnostics.json"
        panel.level = .modalPanel
        NSApp.activate()
        if panel.runModal() == .OK, let url = panel.url {
            do {
                try json.write(to: url, atomically: true, encoding: .utf8)
                note = "Diagnostics saved to \(url.lastPathComponent)."
            } catch {
                note = "Couldn't save diagnostics: \(error.localizedDescription)"
            }
        }
    }
}
