import AppIntents
import SwiftUI

/// Stage 0 SwiftUI & AppIntents shell for Sound Zero.
/// Direction: menu-bar first + compact horizontal signal-flow workspace (adaptive Light/Dark).
@main
struct SoundZeroApp: App {
    @State private var globalBypass = false

    var body: some Scene {
        WindowGroup("Sound Zero") {
            SignalFlowWorkspaceView(globalBypass: $globalBypass)
                .frame(minWidth: 720, minHeight: 360)
        }

        MenuBarExtra("Sound Zero", systemImage: globalBypass ? "waveform.slash" : "waveform") {
            VStack(alignment: .leading, spacing: 8) {
                Text("Sound Zero")
                    .font(.headline)
                Toggle("Bypass All", isOn: $globalBypass)
                Divider()
                Button("Quit Sound Zero") {
                    NSApplication.shared.terminate(nil)
                }
                .keyboardShortcut("q")
            }
            .padding(12)
            .frame(width: 220)
        }
        .menuBarExtraStyle(.window)
    }
}

struct SignalFlowWorkspaceView: View {
    @Binding var globalBypass: Bool

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Label(
                    globalBypass ? "Bypassed" : "Active",
                    systemImage: globalBypass ? "pause.circle.fill" : "circle.fill"
                )
                .foregroundStyle(globalBypass ? .orange : .green)
                Spacer()
                Text("48 kHz · 64 smp")
                    .font(.system(.callout, design: .monospaced))
                    .foregroundStyle(.secondary)
                Toggle("Bypass", isOn: $globalBypass)
                    .toggleStyle(.button)
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 10)
            Divider()
            HStack(spacing: 24) {
                VStack(alignment: .leading, spacing: 8) {
                    Text("INPUTS").font(.caption).foregroundStyle(.secondary)
                    GroupBox("System Audio") { Text("Virtual Output").font(.caption) }
                    GroupBox("Hardware Input") { Text("Interface In 1/2").font(.caption) }
                }
                Image(systemName: "arrow.right")
                    .foregroundStyle(.secondary)
                VStack(alignment: .leading, spacing: 8) {
                    Text("SIGNAL CHAINS").font(.caption).foregroundStyle(.secondary)
                    GroupBox("Primary Chain") { Text("AU / VST3 Slots").font(.caption) }
                    GroupBox("Secondary Chain") { Text("Unprocessed (Analyzer)").font(.caption) }
                }
                Image(systemName: "arrow.right")
                    .foregroundStyle(.secondary)
                VStack(alignment: .leading, spacing: 8) {
                    Text("OUTPUTS").font(.caption).foregroundStyle(.secondary)
                    GroupBox("Primary 1/2") { Text("Monitors").font(.caption) }
                    GroupBox("Secondary 5/6") { Text("Analyzer").font(.caption) }
                }
            }
            .padding(20)
            Spacer()
        }
    }
}

struct ToggleGlobalBypassIntent: AppIntent {
    static let title: LocalizedStringResource = "Toggle Sound Zero Bypass"

    func perform() async throws -> some IntentResult {
        .result()
    }
}
