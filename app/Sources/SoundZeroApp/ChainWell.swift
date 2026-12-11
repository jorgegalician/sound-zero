import SwiftUI

/// One input's or output's chain, as the well under its row shows it.
struct WellNode {
    let ref: ChainRef
    /// The name the well's help and the search use ("Main" for the primary output).
    let name: String
    let chain: [PluginSlotModel]
    let bypassed: Bool
}

/// The open well under a row: an optional header (sources, notes), the plug-in chain,
/// "+ Add plug-in ⌘K", the row's Bypass (only with plug-ins) and Remove (on added rows).
struct ChainWell<Header: View>: View {
    let store: SoundZeroStore
    let ui: PanelState
    let node: WellNode
    var onRemove: (() -> Void)?
    @ViewBuilder let header: () -> Header

    @State private var dragIndex: Int?
    @State private var dragOffset: CGFloat = 0
    private static var pitch: CGFloat { 38 }

    var body: some View {
        header()
        ForEach(Array(node.chain.enumerated()), id: \.offset) { index, slot in
            SlotRow(
                slot: slot,
                onToggle: { store.togglePluginBypass(node.ref, index: index) },
                onOpen: { openEditor(index) },
                onRemove: { store.removePlugin(node.ref, index: index) },
                onUnblock: { store.unblockPlugin(slot.plugin_id) },
                drag: handleDrag(index)
            )
            .offset(y: dragIndex == index ? dragOffset : 0)
            .zIndex(dragIndex == index ? 1 : 0)
        }
        if ui.searchNodeId == node.ref.id {
            PluginSearch(store: store, targetName: node.name) { item in
                store.addPlugin(node.ref, item: item)
                ui.searchNodeId = nil
            } onClose: {
                ui.searchNodeId = nil
            }
        }
        HStack(spacing: 14) {
            if ui.searchNodeId != node.ref.id {
                Button {
                    ui.searchNodeId = node.ref.id
                    store.refreshPluginCatalog()
                } label: {
                    HStack(spacing: 6) {
                        Text("+ Add plug-in").foregroundStyle(Palette.tx2)
                        Text("⌘K").foregroundStyle(Palette.dim)
                    }
                    .font(SZFont.ui(12))
                    .padding(.horizontal, 10)
                    .frame(height: 26)
                    .overlay(
                        RoundedRectangle(cornerRadius: 6)
                            .strokeBorder(Palette.line, style: StrokeStyle(lineWidth: 1, dash: [3, 2]))
                    )
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Add plug-in to \(node.name)")
            }
            Spacer(minLength: 0)
            if !node.chain.isEmpty {
                Button {
                    store.setChainBypass(node.ref, bypassed: !node.bypassed)
                } label: {
                    HStack(spacing: 6) {
                        PowerIcon()
                        Text(node.bypassed ? "Bypassed" : "Bypass")
                    }
                }
                .buttonStyle(BypassButtonStyle(engaged: node.bypassed))
                .help(node.bypassed ? "Turn \(node.name)'s plug-ins back on" : "Bypass \(node.name)'s plug-ins")
                .accessibilityAddTraits(node.bypassed ? .isSelected : [])
            }
            if let onRemove {
                Button("Remove") {
                    ui.expanded.remove(node.ref.id)
                    onRemove()
                }
                .buttonStyle(LinkButtonStyle(color: Palette.red))
            }
        }
    }

    private func openEditor(_ index: Int) {
        store.openPluginEditor(node.ref, index: index)
        NSApp.activate()
    }

    /// Drag the ⋮⋮ handle; the slot follows the pointer and lands on the nearest position.
    private func handleDrag(_ index: Int) -> some Gesture {
        DragGesture(minimumDistance: 2)
            .onChanged { g in
                dragIndex = index
                let maxUp = -CGFloat(index) * Self.pitch
                let maxDown = CGFloat(node.chain.count - 1 - index) * Self.pitch
                dragOffset = min(max(g.translation.height, maxUp), maxDown)
            }
            .onEnded { _ in
                let to = index + Int((dragOffset / Self.pitch).rounded())
                dragIndex = nil
                dragOffset = 0
                if to != index {
                    store.movePlugin(node.ref, from: index, to: to)
                }
            }
    }
}

/// A line of muted explanation at the top of a well.
struct WellNote: View {
    let text: String
    var body: some View {
        Text(text)
            .font(SZFont.ui(12))
            .foregroundStyle(Palette.mut)
            .lineSpacing(3)
            .fixedSize(horizontal: false, vertical: true)
    }
}

/// One plug-in slot: status dot · name · format · drag handle. No slot numbers.
private struct SlotRow<G: Gesture>: View {
    let slot: PluginSlotModel
    let onToggle: () -> Void
    let onOpen: () -> Void
    let onRemove: () -> Void
    let onUnblock: () -> Void
    let drag: G
    @State private var hover = false

    private var blocked: Bool { slot.status == "BlockedBySafeMode" || slot.status == "Failed" }
    private var bypassed: Bool { slot.status == "Bypassed" }
    private var format: String { slot.format == "AudioUnit" ? "AU" : "VST3" }

    private var tip: String {
        if slot.status == "BlockedBySafeMode" { return "Blocked after a crash · right-click to unblock" }
        if slot.status == "Failed" { return "Failed to load" }
        if bypassed { return "Bypassed · click the dot to turn it on" }
        return "Click to open the editor"
    }

    var body: some View {
        HStack(spacing: 10) {
            Button(action: onToggle) { dot.frame(width: 18, height: 18).contentShape(Rectangle()) }
                .buttonStyle(.plain)
                .disabled(blocked)
                .help(blocked ? tip : (bypassed ? "Turn on" : "Bypass this plug-in"))
                .accessibilityLabel(bypassed ? "Turn on \(slot.display_name)" : "Bypass \(slot.display_name)")
            Button(action: onOpen) {
                Text(slot.display_name)
                    .font(SZFont.ui(13))
                    .foregroundStyle(blocked ? Palette.red : (bypassed ? Palette.dim : Palette.tx))
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(blocked)
            .help(tip)
            Text(format).font(SZFont.ui(10.5)).foregroundStyle(Palette.dim)
            Text("⋮⋮")
                .font(.system(size: 12))
                .tracking(-2)
                .foregroundStyle(Palette.faint)
                .frame(width: 16, height: 26)
                .contentShape(Rectangle())
                .gesture(drag)
                .help("Drag to reorder")
                .accessibilityHidden(true)
        }
        .padding(.leading, 4)
        .padding(.trailing, 8)
        .frame(height: 30)
        .background(RoundedRectangle(cornerRadius: 6).fill(hover ? Palette.ctl : Palette.slot))
        .onHover { hover = $0 }
        .contextMenu {
            Button("Open editor", action: onOpen).disabled(blocked)
            Button(bypassed ? "Turn on" : "Bypass", action: onToggle).disabled(blocked)
            if slot.status == "BlockedBySafeMode" {
                Button("Unblock", action: onUnblock)
            }
            Divider()
            Button("Remove", role: .destructive, action: onRemove)
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("\(slot.display_name), \(format), \(blocked ? "blocked" : bypassed ? "bypassed" : "on")")
    }

    /// on = white dot · bypassed = grey hollow dot · blocked/failed = red square.
    @ViewBuilder private var dot: some View {
        if blocked {
            RoundedRectangle(cornerRadius: 1).fill(Palette.red).frame(width: 8, height: 8)
        } else if bypassed {
            Circle().strokeBorder(Palette.faint, lineWidth: 1.5).frame(width: 8, height: 8)
        } else {
            Circle().fill(Palette.acc).frame(width: 8, height: 8)
        }
    }
}
