import SwiftUI

/// One input's or output's chain, as the Rack drawer shows it.
struct WellNode {
    let ref: ChainRef
    let name: String
    let chain: [PluginSlotModel]
    let bypassed: Bool
}

/// Left label column for `Chain`: text label + icon-only chain power bypass directly below it
/// ONLY while the chain has at least one plug-in slot (`docs/UI-NORTH-STAR.md`).
struct ChainLabelColumn: View {
    let ownerId: String
    let nodeName: String
    let hasSlots: Bool
    let bypassed: Bool
    let onToggleBypass: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Chain")
                .font(SZFont.ui(12))
                .foregroundStyle(Palette.mut)
                .padding(.top, 8)
            if hasSlots {
                Button(action: onToggleBypass) {
                    PowerIcon(size: 15)
                        .foregroundStyle(bypassed ? Palette.red : Palette.tx2)
                        .frame(width: 30, height: 28)
                        .background(
                            RoundedRectangle(cornerRadius: 6)
                                .fill(bypassed ? Palette.redBg : .clear)
                        )
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .help(bypassed ? "Enable \(nodeName) chain" : "Bypass \(nodeName) chain")
                .accessibilityLabel("Bypass \(nodeName) chain")
                .accessibilityAddTraits(.isToggle)
                .accessibilityValue(bypassed ? "On" : "Off")
                .accessibilityIdentifier(AccessibilityID.chainBypass(ownerId))
            }
        }
    }
}

/// Plug-in slots, inline ⌘K search, "+ Add plug-in ⌘K", and Remove output/input inside a Rack drawer.
struct ChainWell: View {
    let store: SoundZeroStore
    let ui: PanelState
    let node: WellNode
    var removeTitle: String? = nil
    var onRemove: (() -> Void)? = nil

    @State private var dragIndex: Int?
    @State private var dragOffset: CGFloat = 0
    private static let pitch: CGFloat = 37

    var body: some View {
        let single = node.chain.count <= 1
        VStack(alignment: .leading, spacing: 4) {
            ForEach(Array(node.chain.enumerated()), id: \.offset) { index, slot in
                SlotRow(
                    ownerId: node.ref.id,
                    index: index,
                    count: node.chain.count,
                    slot: slot,
                    chainBypassed: node.bypassed || store.globalBypass,
                    single: single,
                    onToggle: { store.togglePluginBypass(node.ref, index: index) },
                    onOpen: { openEditor(index) },
                    onMoveUp: { store.movePlugin(node.ref, from: index, to: index - 1) },
                    onMoveDown: { store.movePlugin(node.ref, from: index, to: index + 1) },
                    onRemove: { store.removePlugin(node.ref, index: index) },
                    onUnblock: { store.unblockPlugin(slot.plugin_id) },
                    drag: handleDrag(index)
                )
                .offset(y: dragIndex == index ? dragOffset : 0)
                .zIndex(dragIndex == index ? 1 : 0)
            }

            if ui.searchNodeId == node.ref.id {
                PluginSearch(store: store, ownerId: node.ref.id, targetName: node.name) { item in
                    store.addPlugin(node.ref, item: item)
                    ui.searchNodeId = nil
                } onClose: {
                    ui.searchNodeId = nil
                }
                .padding(.top, 2)
            }

            HStack(spacing: 8) {
                if ui.searchNodeId != node.ref.id {
                    Button {
                        ui.appPickerOpen = false
                        ui.searchNodeId = node.ref.id
                        store.refreshPluginCatalog()
                    } label: {
                        HStack(spacing: 5) {
                            Text("+ Add plug-in").foregroundStyle(Palette.tx2)
                            Text("⌘K").font(SZFont.ui(10)).foregroundStyle(Palette.mut)
                        }
                        .font(SZFont.ui(11.5, .medium))
                        .padding(.horizontal, 6)
                        .frame(height: 28)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Add plug-in to \(node.name)")
                    .accessibilityIdentifier(AccessibilityID.chainAdd(node.ref.id))
                }
                Spacer(minLength: 0)
                if let removeTitle, let onRemove {
                    Button(removeTitle, action: onRemove)
                        .buttonStyle(LinkButtonStyle(color: Palette.mut))
                        .accessibilityIdentifier(AccessibilityID.rackRemove(node.ref.id))
                }
            }
            .padding(.top, 2)
        }
    }

    private func openEditor(_ index: Int) {
        store.openPluginEditor(node.ref, index: index)
        NSApp.activate()
    }

    private func handleDrag(_ index: Int) -> some Gesture {
        DragGesture(minimumDistance: 2)
            .onChanged { g in
                guard node.chain.count > 1 else { return }
                dragIndex = index
                let maxUp = -CGFloat(index) * Self.pitch
                let maxDown = CGFloat(node.chain.count - 1 - index) * Self.pitch
                dragOffset = min(max(g.translation.height, maxUp), maxDown)
            }
            .onEnded { _ in
                guard node.chain.count > 1 else {
                    dragIndex = nil
                    dragOffset = 0
                    return
                }
                let to = index + Int((dragOffset / Self.pitch).rounded())
                dragIndex = nil
                dragOffset = 0
                if to != index, to >= 0, to < node.chain.count {
                    store.movePlugin(node.ref, from: index, to: to)
                }
            }
    }
}

/// One plug-in slot row matching `main.png` and `rack.png`:
/// `[⠿] [⏻] [Name] ... [AU|VST3] [↑] [↓] [×]` (drag handle and arrows hidden when single slot).
private struct SlotRow<G: Gesture>: View {
    let ownerId: String
    let index: Int
    let count: Int
    let slot: PluginSlotModel
    let chainBypassed: Bool
    let single: Bool
    let onToggle: () -> Void
    let onOpen: () -> Void
    let onMoveUp: () -> Void
    let onMoveDown: () -> Void
    let onRemove: () -> Void
    let onUnblock: () -> Void
    let drag: G
    @State private var hover = false

    private var blocked: Bool { slot.status == "BlockedBySafeMode" }
    private var failed: Bool { slot.status == "Failed" }
    private var bypassed: Bool { slot.status == "Bypassed" }
    private var format: String { slot.format == "AudioUnit" ? "AU" : "VST3" }

    var body: some View {
        HStack(spacing: 7) {
            if !single {
                Text("⠿")
                    .font(.system(size: 13))
                    .foregroundStyle(Palette.mut)
                    .frame(width: 16, height: 27)
                    .contentShape(Rectangle())
                    .gesture(drag)
                    .help("Drag to reorder")
                    .accessibilityHidden(true)
            }

            if blocked || failed {
                Text("\(slot.display_name) · \(blocked ? "Blocked" : "Failed")")
                    .font(SZFont.ui(12, .medium))
                    .foregroundStyle(Palette.red)
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
                if blocked {
                    Button("Unblock", action: onUnblock)
                        .buttonStyle(GhostButtonStyle(height: 24, horizontalPadding: 8))
                }
            } else {
                Button(action: onToggle) {
                    PowerIcon(size: 13)
                        .foregroundStyle(bypassed ? Palette.dim : (chainBypassed ? Palette.mut : Palette.tx2))
                        .frame(width: 24, height: 27)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .help(bypassed ? "Enable \(slot.display_name)" : "Bypass \(slot.display_name)")
                .accessibilityLabel("Toggle \(slot.display_name)")
                .accessibilityAddTraits(.isToggle)
                .accessibilityValue(bypassed ? "Off" : "On")

                Button(action: onOpen) {
                    Text(slot.display_name)
                        .font(SZFont.ui(12.5, .medium))
                        .strikethrough(bypassed)
                        .foregroundStyle(bypassed || chainBypassed ? Palette.mut : Palette.tx)
                        .lineLimit(1)
                        .truncationMode(.tail)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .help("Open editor")
                .accessibilityLabel("Open \(slot.display_name) editor")
            }

            Text(format)
                .font(SZFont.ui(11.5))
                .foregroundStyle(Palette.mut)

            if !single {
                Button(action: onMoveUp) {
                    Text("↑").font(SZFont.ui(12)).frame(width: 22, height: 26)
                }
                .buttonStyle(.plain)
                .foregroundStyle(index == 0 ? Palette.faint.opacity(0.4) : Palette.tx2)
                .disabled(index == 0)
                .accessibilityLabel("Move \(slot.display_name) up")

                Button(action: onMoveDown) {
                    Text("↓").font(SZFont.ui(12)).frame(width: 22, height: 26)
                }
                .buttonStyle(.plain)
                .foregroundStyle(index >= count - 1 ? Palette.faint.opacity(0.4) : Palette.tx2)
                .disabled(index >= count - 1)
                .accessibilityLabel("Move \(slot.display_name) down")
            }

            Button(action: onRemove) {
                Text("×").font(SZFont.ui(13)).frame(width: 22, height: 26)
            }
            .buttonStyle(.plain)
            .foregroundStyle(Palette.tx2)
            .accessibilityLabel("Remove \(slot.display_name)")
        }
        .padding(.horizontal, 8)
        .frame(minHeight: 34)
        .background(RoundedRectangle(cornerRadius: 5).fill(hover ? Palette.ctl : Palette.slot))
        .onHover { hover = $0 }
        .contextMenu {
            Button("Open editor", action: onOpen).disabled(blocked || failed)
            Button(bypassed ? "Enable" : "Bypass", action: onToggle).disabled(blocked || failed)
            if blocked { Button("Unblock", action: onUnblock) }
            Divider()
            Button("Remove", role: .destructive, action: onRemove)
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(AccessibilityID.chainSlot(ownerId, index))
    }
}
