import AppKit
import ServiceManagement
import SwiftUI
import UniformTypeIdentifiers

/// Native macOS Settings window (`Cmd+,`): Launch at Login, HAL Driver install/uninstall,
/// Safe Mode plug-in blocklist, and Diagnostics export.
struct SettingsView: View {
    @Bindable var store: SoundZeroStore
    @State private var launchAtLogin = SMAppService.mainApp.status == .enabled
    @State private var actionMessage: String?

    var body: some View {
        Form {
            Section("General") {
                Toggle("Launch Sound Zero at Login", isOn: $launchAtLogin)
                    .onChange(of: launchAtLogin) { _, want in
                        setLaunchAtLogin(want)
                    }
                if SMAppService.mainApp.status == .requiresApproval {
                    Text("Approve Sound Zero in System Settings → General → Login Items.")
                        .font(.caption)
                        .foregroundStyle(.orange)
                }
            }

            Section("HAL Audio Driver") {
                LabeledContent("Status") {
                    Label(
                        store.driverInstalled
                            ? (store.telemetry.driver_holding ? "Installed & Attached" : "Installed")
                            : "Not Installed",
                        systemImage: store.driverInstalled
                            ? "checkmark.circle.fill"
                            : "exclamationmark.triangle.fill"
                    )
                    .foregroundStyle(store.driverInstalled ? .green : .orange)
                }
                LabeledContent("Location") {
                    Text("/Library/Audio/Plug-Ins/HAL/SoundZero.driver")
                        .font(.system(.caption, design: .monospaced))
                        .foregroundStyle(.secondary)
                }
                HStack {
                    Button(store.driverInstalled ? "Reinstall Driver…" : "Install Driver…") {
                        runDriverScript(install: true)
                    }
                    .buttonStyle(.borderedProminent)
                    if store.driverInstalled {
                        Button("Uninstall Driver…", role: .destructive) {
                            runDriverScript(install: false)
                        }
                    }
                }
            }

            Section("Safe Mode Blocklist") {
                let blocked = store.state?.blocked_plugin_ids ?? []
                if blocked.isEmpty {
                    Text("No blocked plug-ins.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                } else {
                    ForEach(blocked, id: \.self) { pid in
                        HStack {
                            Text(pid)
                                .font(.system(.caption, design: .monospaced))
                            Spacer()
                            Button("Unblock") {
                                store.unblockPlugin(pid)
                            }
                            .controlSize(.small)
                        }
                    }
                }
            }

            Section("Diagnostics") {
                LabeledContent("Callbacks / Dropouts") {
                    Text("\(store.telemetry.callbacks) / \(store.telemetry.late_callbacks)")
                        .font(.system(.caption, design: .monospaced))
                }
                LabeledContent("Applied Safety Offset") {
                    Text("\(store.telemetry.applied_safety_frames) frames")
                        .font(.system(.caption, design: .monospaced))
                }
                Button("Export Diagnostics Report…") {
                    exportDiagnostics()
                }
            }

            if let msg = actionMessage {
                Section {
                    Text(msg)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
        }
        .formStyle(.grouped)
        .frame(width: 480, height: 420)
    }

    private func setLaunchAtLogin(_ enabled: Bool) {
        do {
            if enabled {
                try SMAppService.mainApp.register()
                actionMessage = "Launch at Login enabled."
            } else {
                try SMAppService.mainApp.unregister()
                actionMessage = "Launch at Login disabled."
            }
        } catch {
            launchAtLogin = SMAppService.mainApp.status == .enabled
            actionMessage =
                "Login item requires Sound Zero.app in /Applications (\(error.localizedDescription))."
        }
    }

    private func runDriverScript(install: Bool) {
        let dst = "/Library/Audio/Plug-Ins/HAL/SoundZero.driver"
        let shellCmd: String
        if install {
            guard let bundled = Bundle.main.resourceURL?
                .appendingPathComponent("SoundZero.driver").path,
                FileManager.default.fileExists(atPath: bundled)
            else {
                actionMessage = "Embedded SoundZero.driver not found in app bundle."
                return
            }
            let escaped = bundled.replacingOccurrences(of: "'", with: "'\\''")
            shellCmd =
                "rm -rf '\(dst)' && cp -R '\(escaped)' '\(dst)' && chown -R root:wheel '\(dst)' && chmod -R a+rX '\(dst)' && killall coreaudiod"
        } else {
            shellCmd = "rm -rf '\(dst)' && killall coreaudiod"
        }
        let appleScript =
            "do shell script \"\(shellCmd.replacingOccurrences(of: "\"", with: "\\\""))\" with administrator privileges"
        var errDict: NSDictionary?
        if let script = NSAppleScript(source: appleScript) {
            script.executeAndReturnError(&errDict)
            if let err = errDict {
                actionMessage = "Driver action cancelled or failed: \(err)"
            } else {
                actionMessage = install
                    ? "SoundZero.driver installed and coreaudiod restarted."
                    : "SoundZero.driver uninstalled and coreaudiod restarted."
            }
        }
    }

    private func exportDiagnostics() {
        guard let json = store.exportDiagnosticsJson() else {
            actionMessage = "Unable to generate diagnostics report."
            return
        }
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.json]
        panel.nameFieldStringValue = "sound-zero-diagnostics.json"
        if panel.runModal() == .OK, let url = panel.url {
            do {
                try json.write(to: url, atomically: true, encoding: .utf8)
                actionMessage = "Diagnostics saved to \(url.lastPathComponent)."
            } catch {
                actionMessage = "Failed to save diagnostics: \(error.localizedDescription)"
            }
        }
    }
}
