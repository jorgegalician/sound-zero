import AppKit
import ServiceManagement
import SwiftUI
import UniformTypeIdentifiers

/// Settings, opened in place under the header by the gear: buffer, launch at login, driver,
/// diagnostics, blocked plug-ins (only when any are blocked), uninstall, quit.
struct SettingsSection: View {
    let store: SoundZeroStore
    @State private var launchAtLogin = SMAppService.mainApp.status == .enabled
    @State private var note: String?
    @State private var driverBusy = false

    private static let buffers: [UInt32] = [32, 64, 128, 256, 512]

    var body: some View {
        let h = store.health
        VStack(spacing: 0) {
            VStack(alignment: .leading, spacing: 8) {
                Engraved(text: "BUFFER")
                // Wireless outputs keep their own buffer (the engine never sets it), so the
                // control shows what is running.
                let wireless = h.driverHolding && h.isWireless
                Menu {
                    ForEach(Self.buffers, id: \.self) { f in
                        Toggle("\(f) samples", isOn: Binding(
                            get: { store.state?.buffer_frames == f },
                            set: { _ in store.setBufferFrames(f) }
                        ))
                    }
                } label: {
                    DropdownLabel(
                        text: "\(wireless ? h.bufferFrames : store.state?.buffer_frames ?? 64) samples",
                        width: nil, height: 30)
                }
                .menuStyle(.button).buttonStyle(.plain).menuIndicator(.hidden)
                .disabled(wireless)
                .opacity(wireless ? 0.6 : 1)
                .accessibilityLabel("Buffer size")
                Text(latencyNote(h, wireless: wireless))
                    .font(SZFont.ui(11.5))
                    .monospacedDigit()
                    .foregroundStyle(Palette.mut)
            }
            .padding(EdgeInsets(top: 12, leading: 16, bottom: 12, trailing: 14))

            row {
                Toggle(isOn: $launchAtLogin) { Text("Launch at login") }
                    .toggleStyle(SwitchToggleStyle())
                    .onChange(of: launchAtLogin) { _, want in setLaunchAtLogin(want) }
            }
            row {
                Text("Driver ") + Text(driverStatus).foregroundStyle(Palette.mut)
                Spacer()
                if driverBusy { ProgressView().controlSize(.mini) }
                Button(store.driverInstalled ? "Reinstall" : "Install") { installDriver() }
                    .buttonStyle(LinkButtonStyle())
                    .disabled(driverBusy)
            }
            row {
                (Text("Diagnostics ") + Text("· \(h.lateCallbacks) missing blocks · \(h.missedDeadlines) late renders").foregroundStyle(Palette.mut))
                    .monospacedDigit()
                Spacer()
                Button("Export…") { exportDiagnostics() }.buttonStyle(LinkButtonStyle())
            }
            if let blocked = store.state?.blocked_plugin_ids, !blocked.isEmpty {
                row {
                    Text("Blocked plug-ins ") + Text("· \(blocked.count)").foregroundStyle(Palette.mut)
                    Spacer()
                    Button("Unblock all") { blocked.forEach(store.unblockPlugin) }
                        .buttonStyle(LinkButtonStyle())
                }
            }
            row {
                Text("Remove Sound Zero from this Mac")
                Spacer()
                Button("Uninstall…") { uninstall() }
                    .buttonStyle(LinkButtonStyle(color: Palette.red))
                    .disabled(driverBusy)
            }
            if let note {
                row { Text(note).font(SZFont.ui(11.5)).foregroundStyle(Palette.mut) }
            }
            row {
                Button {
                    store.shutdown()
                    NSApp.terminate(nil)
                } label: {
                    HStack {
                        Text("Quit Sound Zero")
                        Spacer()
                        Text("⌘Q").font(SZFont.ui(12)).foregroundStyle(Palette.dim)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
        }
        .font(SZFont.ui(13))
        .background(Palette.well)
        .overlay(alignment: .top) { Hairline(color: Palette.hair2) }
    }

    private func latencyNote(_ h: HealthModel, wireless: Bool) -> String {
        guard h.driverHolding, h.safetyFrames > 0 else { return "Added latency shows once audio is running" }
        let latency = String(format: "%.1f ms added · safety offset %d frames", h.addedLatencyMs, h.safetyFrames)
        guard wireless else { return latency }
        return "Set by this wireless output · \(latency)"
    }

    private var driverStatus: String {
        guard store.driverInstalled else { return "· not installed" }
        return store.health.driverHolding ? "· installed, attached" : "· installed"
    }

    private func row(@ViewBuilder _ content: () -> some View) -> some View {
        HStack(spacing: 8) { content() }
            .padding(EdgeInsets(top: 10, leading: 16, bottom: 10, trailing: 14))
            .frame(maxWidth: .infinity, alignment: .leading)
            .overlay(alignment: .top) { Hairline() }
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

    /// Confirms, then runs the bundled uninstaller as root. Nothing is released before the
    /// administrator prompt succeeds, so cancelling leaves Sound Zero running as it was.
    private func uninstall() {
        guard let script = Bundle.main.resourceURL?.appendingPathComponent("uninstall.sh").path,
              FileManager.default.isExecutableFile(atPath: script) else {
            note = "This build has no bundled uninstaller; run tools/uninstall.sh."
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
        // Unregister while the bundle still exists; restore it if the uninstall doesn't happen.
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
