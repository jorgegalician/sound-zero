import SwiftUI

/// One input's or output's chain, as the Rack drawer shows it.
struct WellNode {
    let ref: ChainRef
    let name: String
    let chain: [PluginSlotModel]
    let bypassed: Bool
}

/// Left label column for `Chain`: text label + icon-only chain power bypass directly below it
/// ONLY while the chain has at least one plug-in slot (D23).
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
                    detail: PluginLabelPolicy.detail(
                        format: slot.format,
                        delayFrames: store.delayFrames(node.ref, index: index),
                        sampleRate: store.health.sampleRate
                    ),
                    chainBypassed: node.bypassed || store.globalBypass,
                    single: single,
                    onToggle: { store.togglePluginBypass(node.ref, index: index) },
                    onOpen: { openEditor(index) },
                    onMoveUp: { store.movePlugin(node.ref, from: index, to: index - 1) },
                    onMoveDown: { store.movePlugin(node.ref, from: index, to: index + 1) },
                    onRemove: { store.removePlugin(node.ref, index: index) },
                    onUnblock: { store.unblockPlugin(slot.plugin_id) },
                    onRename: { store.renamePlugin(node.ref, index: index, nickname: $0) },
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
