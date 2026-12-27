import SwiftUI

struct PopoverView: View {
    static let width: CGFloat = 620
    let store: SoundZeroStore
    let ui: PanelState
    /// Maximum scrollable body height (tests can pass a constrained value or `.infinity`).
    var maxBodyHeight: CGFloat = 680

    var body: some View {
        ZStack(alignment: .bottomLeading) {
            VStack(spacing: 0) {
                HeaderView(store: store, ui: ui)
                    .background(Palette.header)
                    .zIndex(2)
                NoticeBand(store: store, ui: ui)
                mainBody
                PresetFooter(store: store, ui: ui)
            }
            if ui.presetPickerOpen {
                Color.black.opacity(0.001)
                    .ignoresSafeArea()
                    .onTapGesture { ui.presetPickerOpen = false }
                    .accessibilityHidden(true)
                PresetPickerMenu(store: store, ui: ui)
                    .padding(.leading, 8)
                    .padding(.bottom, 50)
                    .zIndex(10)
            }
        }
        .frame(width: Self.width)
        .fixedSize(horizontal: false, vertical: true)
        .background(Palette.panel)
        .clipShape(RoundedRectangle(cornerRadius: 15))
        .overlay(
            RoundedRectangle(cornerRadius: 15)
                .strokeBorder(ui.pinned ? Palette.accl : Palette.panelBorder, lineWidth: 1)
        )
        .onGeometryChange(for: CGFloat.self, of: { $0.size.height }) { ui.onContentHeight($0) }
        .frame(maxHeight: .infinity, alignment: .top)
        .font(SZFont.ui(13))
        .foregroundStyle(Palette.tx)
        .environment(\.colorScheme, .dark)
        .background {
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

    @ViewBuilder private var mainBody: some View {
        let bodyContent = Group {
            if ui.page == .settings {
                SettingsSection(store: store, ui: ui)
            } else if ui.page == .presets {
                ManagePresetsView(store: store, ui: ui)
            } else if isNormalMixVisible {
                if ui.view == .rack {
                    RackView(store: store, ui: ui)
                } else {
                    MatrixView(store: store, ui: ui)
                }
            }
        }

        if maxBodyHeight.isFinite {
            ScrollViewReader { reader in
                ScrollView {
                    bodyContent
                }
                .scrollBounceBehavior(.basedOnSize)
                .scrollIndicators(.never)
                .frame(maxHeight: maxBodyHeight)
                .onChange(of: ui.appPickerOpen) { _, open in
                    if open { reader.scrollTo(AccessibilityID.appSearch, anchor: .center) }
                }
            }
        } else {
            bodyContent
        }
    }

    private var isNormalMixVisible: Bool {
        store.driverInstalled && store.isConsentGranted
    }

    /// ⌘K targets the open Rack chain, otherwise the selected output or Main.
    /// From Matrix it switches to Rack for the selected output.
    private func openSearch() {
        guard isNormalMixVisible, let state = store.state,
              let primary = state.outputs.first(where: \.is_primary) else { return }
        let validNodeIds = Set(state.outputs.map(\.id) + state.inputs.filter { $0.id != "system" }.map(\.id))
        let target: String
        if ui.view == .rack, let open = ui.openNodeId, validNodeIds.contains(open) {
            target = open
        } else if validNodeIds.contains(ui.selectedOutputId) {
            target = ui.selectedOutputId
        } else {
            target = primary.id
        }
        ui.view = .rack
        ui.page = nil
        ui.presetPickerOpen = false
        ui.openNodeId = target
        ui.appPickerOpen = false
        ui.searchNodeId = target
        store.refreshPluginCatalog()
    }
}

private struct HeaderView: View {
    let store: SoundZeroStore
    let ui: PanelState
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        HStack(spacing: 12) {
            Button(action: ui.onTogglePin) {
                PinGlyph()
                    .stroke(style: StrokeStyle(lineWidth: 1.5, lineCap: .round, lineJoin: .round))
                    .frame(width: 16, height: 16)
            }
            .buttonStyle(SquareButtonStyle(size: 29, radius: 6, active: ui.pinned))
            .help(ui.pinned ? "Unpin" : "Pin as floating panel")
            .accessibilityLabel(ui.pinned ? "Unpin" : "Pin as floating panel")
            .accessibilityIdentifier(AccessibilityID.headerPin)

            VStack(alignment: .leading, spacing: 3) {
                Text("SOUND ZERO")
                    .font(SZFont.michroma(11))
                    .tracking(2.4)
                    .foregroundStyle(Palette.tx)
                    .lineLimit(1)
                StatusLine(store: store)
            }

            Spacer(minLength: 8)

            HStack(spacing: 3) {
                viewTab(.rack, title: "Rack", id: AccessibilityID.viewRack) {
                    RackGlyph().stroke(style: StrokeStyle(lineWidth: 1.5, lineCap: .round, lineJoin: .round))
                        .frame(width: 14, height: 14)
                }
                viewTab(.matrix, title: "Matrix", id: AccessibilityID.viewMatrix) {
                    GridGlyph().stroke(style: StrokeStyle(lineWidth: 1.5, lineCap: .round, lineJoin: .round))
                        .frame(width: 14, height: 14)
                }
            }
            .padding(3)
            .background(RoundedRectangle(cornerRadius: 8).fill(Palette.pillBg))
            .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(Color(hex: 0x323232), lineWidth: 1))
            .accessibilityElement(children: .contain)
            .accessibilityLabel("View")

            Button {
                withAnimation(reduceMotion ? nil : .easeOut(duration: 0.16)) {
                    ui.openPage(.settings)
                }
            } label: {
                GearGlyph()
            }
            .buttonStyle(SquareButtonStyle(size: 29, radius: 6, active: ui.page == .settings))
            .help("Settings")
            .accessibilityLabel("Settings")
            .accessibilityAddTraits(ui.page == .settings ? .isSelected : [])
            .accessibilityIdentifier(AccessibilityID.headerSettings)
        }
        .padding(.horizontal, 13)
        .frame(height: 56)
        .overlay(alignment: .bottom) { Hairline(color: Palette.line) }
        .contentShape(Rectangle())
        .gesture(WindowDragGesture(), including: ui.pinned ? .all : .subviews)
    }

    private func viewTab<Icon: View>(
        _ target: MixView, title: String, id: String, @ViewBuilder icon: () -> Icon
    ) -> some View {
        let active = ui.page == nil && ui.view == target
        return Button {
            withAnimation(reduceMotion ? nil : .easeOut(duration: 0.14)) {
                ui.switchView(target)
            }
        } label: {
            HStack(spacing: 6) {
                icon()
                Text(title).font(SZFont.ui(12, active ? .semibold : .medium))
            }
            .foregroundStyle(active ? Color.white : Color(hex: 0xBBBBBB))
            .padding(.horizontal, 12)
            .frame(height: 28)
            .background(RoundedRectangle(cornerRadius: 6).fill(active ? Palette.pillActive : .clear))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(active ? .isSelected : [])
        .accessibilityIdentifier(id)
    }
}

/// `<latency> ms · 48 kHz · 0 drops`, or an alert status.
private struct StatusLine: View {
    let store: SoundZeroStore

    var body: some View {
        switch status {
        case .telemetry(let lead, let drops):
            let full = "\(lead)\(drops)"
            Button {
                store.resetDropCount()
            } label: {
                Text(full)
                    .font(SZFont.ui(11, .regular))
                    .monospacedDigit()
                    .foregroundStyle(Palette.mut)
                    .lineLimit(1)
            }
            .buttonStyle(.plain)
            .help("Click to reset audio drop count")
            .accessibilityLabel("Status: \(full). Reset audio drop count")
            .accessibilityIdentifier(AccessibilityID.headerStatus)
        case .message(let text, let alert):
            Text(text)
                .font(SZFont.ui(11, .regular))
                .monospacedDigit()
                .foregroundStyle(alert ? Palette.red : Palette.mut)
                .lineLimit(1)
                .accessibilityLabel("Status: \(text)")
                .accessibilityIdentifier(AccessibilityID.headerStatus)
        }
    }

    private enum StatusContent {
        case telemetry(lead: String, drops: String)
        case message(String, alert: Bool)
    }

    private var status: StatusContent {
        let h = store.health
        if !store.driverInstalled { return .message("Missing driver", alert: true) }
        if let err = store.lastError {
            return .message(HeaderErrorPolicy.label(err), alert: true)
        }
        if !store.isConsentGranted { return .message("Standby", alert: false) }
        if store.globalBypass { return .message("Bypassed", alert: true) }
        if store.activeDevice == nil { return .message("No output device", alert: true) }
        if !h.driverHolding { return .message("Connecting…", alert: false) }
        let khz = h.sampleRate / 1000
        let rate = khz.rounded() == khz ? String(format: "%.0f", khz) : String(format: "%.1f", khz)
        let count = store.displayedDropCount
        let drops = count == 1 ? "1 drop" : "\(count) drops"
        let prefix = h.isWireless ? "Wireless" : String(format: "%.1f ms", h.addedLatencyMs)
        return .telemetry(lead: "\(prefix) · \(rate) kHz · ", drops: drops)
    }
}

/// First-run consent (I5), missing driver, audio error or waiting update band under the header.
private struct NoticeBand: View {
    let store: SoundZeroStore
    let ui: PanelState
    @State private var chosenUid: String?

    var body: some View {
        if !store.driverInstalled {
            band {
                Text("Install the Sound Zero driver in Settings.").foregroundStyle(Palette.mut)
                Spacer()
                Button("Settings") { ui.openPage(.settings) }
                    .buttonStyle(GhostButtonStyle(height: 28))
            }
        } else if store.state != nil && !store.isConsentGranted {
            VStack(spacing: 0) {
                // Settings that were reset bring the user back here; say why.
                if let err = store.lastError { errorBand(err) }
                consent
            }
        } else if let err = store.effectiveError {
            errorBand(err)
        } else if let version = ui.availableUpdate {
            band {
                Text("Sound Zero \(version) is available.").foregroundStyle(Palette.mut)
                Spacer()
                Button("Update…") { ui.onCheckForUpdates() }
                    .buttonStyle(GhostButtonStyle(height: 28))
            }
        }
    }

    private func errorBand(_ err: String) -> some View {
        band {
            Text(err).foregroundStyle(Palette.red).fixedSize(horizontal: false, vertical: true)
        }
    }

    private var consent: some View {
        let devices = store.outputDevices
        let uid = chosenUid ?? store.lastConnectedBluetoothUid ?? (devices.first(where: { !$0.is_built_in }) ?? devices.first)?.uid
        let connecting = store.connectingBluetooth
        let name = connecting != nil
            ? "Connecting…"
            : (devices.first(where: { $0.uid == uid })?.name ?? "Choose an output")
        return band {
            Text("Starting makes Sound Zero the Mac’s sound output.")
                .foregroundStyle(Palette.mut)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 8)
            Menu {
                ForEach(devices) { d in
                    Button(d.name) {
                        store.cancelBluetoothConnect()
                        chosenUid = d.uid
                    }
                }
                if !store.connectableBluetoothDevices.isEmpty {
                    Divider()
                    Section("Bluetooth") {
                        ForEach(store.connectableBluetoothDevices) { bt in
                            let isThisConnecting = connecting?.address == bt.address
                            Button(isThisConnecting ? "Connecting \(bt.name)…" : bt.name) {
                                chosenUid = nil
                                store.connectBluetoothDevice(bt)
                            }
                            .disabled(isThisConnecting)
                        }
                    }
                }
            } label: {
                DropdownLabel(text: name, width: 170)
            }
            .plainMenu()
            .accessibilityLabel("Output device")
            Button("Start") {
                if let uid { store.grantConsentAndStart(deviceUid: uid) }
            }
            .buttonStyle(GhostButtonStyle(height: 30))
            .disabled(uid == nil || connecting != nil)
        }
    }

    private func band(@ViewBuilder _ content: () -> some View) -> some View {
        HStack(spacing: 10) { content() }
            .font(SZFont.ui(12))
            .padding(.horizontal, 20)
            .padding(.vertical, 12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Palette.panel)
            .overlay(alignment: .bottom) { Hairline(color: Palette.line) }
    }
}
