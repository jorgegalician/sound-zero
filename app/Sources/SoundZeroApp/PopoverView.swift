import SwiftUI

/// The 620 pt menu-bar panel: header, optional settings, one 1U row per signal, preset footer.
struct PopoverView: View {
    static let width: CGFloat = 620
    let store: SoundZeroStore
    let ui: PanelState

    var body: some View {
        VStack(spacing: 0) {
            // Above (and opaque over) the settings sliding in from under it.
            HeaderView(store: store, ui: ui)
                .background(Palette.panel)
                .zIndex(1)
            if ui.settingsOpen {
                SettingsSection(store: store)
                    .transition(.opacity.combined(with: .move(edge: .top)))
            }
            NoticeBand(store: store, ui: ui)
            ScrollView {
                SignalRows(store: store, ui: ui)
            }
            .scrollBounceBehavior(.basedOnSize)
            .scrollIndicators(.never)
            .frame(maxHeight: 680)
            PresetFooter(store: store)
        }
        .frame(width: Self.width)
        .fixedSize(horizontal: false, vertical: true)
        .background(Palette.panel)
        .clipShape(RoundedRectangle(cornerRadius: 12))
        .overlay(
            RoundedRectangle(cornerRadius: 12)
                .strokeBorder(ui.pinned ? Palette.accl : Palette.line, lineWidth: 1)
        )
        .onGeometryChange(for: CGFloat.self, of: { $0.size.height }) { ui.onContentHeight($0) }
        .frame(maxHeight: .infinity, alignment: .top)
        .font(SZFont.ui(13))
        .foregroundStyle(Palette.tx)
        .environment(\.colorScheme, .dark)
        .background {
            // Panel-wide shortcuts (an LSUIElement app has no menu bar to carry them).
            // ⌘K: plug-in search on the open output row (else Main). ⌘Q: quit.
            Group {
                Button("Add plug-in") { openSearch() }
                    .keyboardShortcut("k", modifiers: .command)
                Button("Quit Sound Zero") {
                    store.shutdown()
                    NSApp.terminate(nil)
                }
                .keyboardShortcut("q", modifiers: .command)
            }
            .opacity(0)
            .accessibilityHidden(true)
        }
    }

    /// ⌘K adds to the lowest open row that has a chain, else to Main.
    private func openSearch() {
        guard let state = store.state, let primary = state.outputs.first(where: \.is_primary)
        else { return }
        let ids = state.outputs.map(\.id) + state.inputs.filter { $0.id != "system" }.map(\.id)
        let target = ids.last(where: { ui.expanded.contains($0) }) ?? primary.id
        ui.expanded.insert(target)
        ui.searchNodeId = target
        store.refreshPluginCatalog()
    }
}

/// Pin · wordmark + live status · gear.
private struct HeaderView: View {
    let store: SoundZeroStore
    let ui: PanelState
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        HStack(spacing: 0) {
            Button(action: ui.onTogglePin) {
                PinGlyph()
                    .stroke(style: StrokeStyle(lineWidth: 1.3, lineCap: .round, lineJoin: .round))
                    .frame(width: 14, height: 14)
                    .foregroundStyle(ui.pinned ? Palette.acc : Palette.mut)
            }
            .buttonStyle(SquareButtonStyle(size: 32, radius: 8, active: ui.pinned))
            .help(ui.pinned ? "Unpin: back to the menu bar" : "Pin as a floating window")
            .accessibilityLabel(ui.pinned ? "Unpin" : "Pin as floating window")

            Spacer(minLength: 0)
            VStack(spacing: 5) {
                Text("SOUND ZERO")
                    .font(SZFont.michroma(12))
                    .tracking(12 * 0.28)
                    .foregroundStyle(Palette.tx)
                StatusLine(store: store)
            }
            Spacer(minLength: 0)

            Button {
                withAnimation(reduceMotion ? nil : .easeOut(duration: 0.18)) { ui.settingsOpen.toggle() }
            } label: {
                GearGlyph().foregroundStyle(ui.settingsOpen ? Palette.acc : Palette.mut)
            }
            .buttonStyle(SquareButtonStyle(size: 32, radius: 8, active: ui.settingsOpen))
            .help("Settings")
            .accessibilityLabel("Settings")
        }
        .padding(EdgeInsets(top: 12, leading: 12, bottom: 10, trailing: 12))
        .contentShape(Rectangle())
        .gesture(WindowDragGesture(), including: ui.pinned ? .all : .subviews)
    }
}

/// `<latency> ms · 48 kHz · 0 drops`, or a red state when something needs attention.
private struct StatusLine: View {
    let store: SoundZeroStore

    var body: some View {
        let (text, alert) = status
        Text(text)
            .font(SZFont.ui(11.5))
            .monospacedDigit()
            .foregroundStyle(alert ? Palette.red : Palette.mut)
            .lineLimit(1)
            .accessibilityLabel("Status: \(text)")
    }

    private var status: (String, Bool) {
        let h = store.health
        if !store.driverInstalled { return ("Driver not installed", true) }
        if let err = store.lastError {
            return (err.lowercased().contains("busy") ? "Driver busy" : "Audio error", true)
        }
        if !store.isConsentGranted { return ("Standby · not routing audio", false) }
        if store.globalBypass { return ("Bypassed · plug-ins off", true) }
        if store.activeDevice == nil { return ("No output device", true) }
        if !h.driverHolding { return ("Connecting…", false) }
        let khz = h.sampleRate / 1000
        let rate = khz.rounded() == khz ? String(format: "%.0f", khz) : String(format: "%.1f", khz)
        let drops = h.lateCallbacks == 1 ? "1 drop" : "\(h.lateCallbacks) drops"
        return (String(format: "%.1f ms · %@ kHz · %@", h.addedLatencyMs, rate, drops), false)
    }
}

/// First-run consent (I5), missing driver, or the controller's last error, under the header.
private struct NoticeBand: View {
    let store: SoundZeroStore
    let ui: PanelState
    @State private var chosenUid: String?

    var body: some View {
        if !store.driverInstalled {
            band {
                Text("The Sound Zero driver isn't installed.")
                    .foregroundStyle(Palette.tx2)
                Spacer()
                Button("Open settings") { ui.settingsOpen = true }
                    .buttonStyle(LinkButtonStyle())
            }
        } else if store.state != nil && !store.isConsentGranted {
            consent
        } else if let err = store.lastError {
            band {
                Text(err).foregroundStyle(Palette.red).fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private var consent: some View {
        let devices = store.outputDevices
        let uid = chosenUid ?? (devices.first(where: { !$0.is_built_in }) ?? devices.first)?.uid
        let name = devices.first(where: { $0.uid == uid })?.name ?? "Choose an output"
        return band {
            VStack(alignment: .leading, spacing: 8) {
                Text("Sound Zero isn't routing audio yet.")
                    .font(SZFont.ui(13, .semibold))
                Text("Pick the output you listen on. Starting makes Sound Zero the Mac's sound output.")
                    .foregroundStyle(Palette.mut)
                    .fixedSize(horizontal: false, vertical: true)
                HStack(spacing: 8) {
                    Menu {
                        ForEach(devices) { d in
                            Button(d.name) { chosenUid = d.uid }
                        }
                    } label: {
                        DropdownLabel(text: name, width: 220)
                    }
                    .plainMenu()
                    Button("Start") {
                        if let uid { store.grantConsentAndStart(deviceUid: uid) }
                    }
                    .buttonStyle(StartButtonStyle())
                    .disabled(uid == nil)
                }
            }
        }
    }

    private func band(@ViewBuilder _ content: () -> some View) -> some View {
        HStack(alignment: .top, spacing: 8) { content() }
            .font(SZFont.ui(12))
            .padding(EdgeInsets(top: 10, leading: 16, bottom: 12, trailing: 12))
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Palette.well)
            .overlay(alignment: .top) { Hairline(color: Palette.hair2) }
    }
}

/// Solid white "on" button (Start).
struct StartButtonStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(SZFont.ui(12, .semibold))
            .foregroundStyle(Palette.onacc)
            .padding(.horizontal, 14)
            .frame(height: 28)
            .background(RoundedRectangle(cornerRadius: 7).fill(Palette.acc))
            .opacity(configuration.isPressed ? 0.75 : 1)
    }
}
