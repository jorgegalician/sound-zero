import SwiftUI

/// The drag handle and arrows are hidden when the chain has a single slot.
struct SlotRow<G: Gesture>: View {
    let ownerId: String
    let index: Int
    let count: Int
    let slot: PluginSlotModel
    /// Format and added delay.
    let detail: String
    let chainBypassed: Bool
    let single: Bool
    let onToggle: () -> Void
    let onOpen: () -> Void
    let onMoveUp: () -> Void
    let onMoveDown: () -> Void
    let onRemove: () -> Void
    let onUnblock: () -> Void
    let onRename: (String) -> Void
    let drag: G
    @State private var hover = false
    /// The new name while the user types it.
    @State private var draft: String?
    @FocusState private var renaming: Bool

    private var blocked: Bool { slot.status == "BlockedBySafeMode" }
    private var failed: Bool { slot.status == "Failed" }
    private var bypassed: Bool { slot.status == "Bypassed" }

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
                Text("\(slot.title) · \(blocked ? "Blocked" : "Failed")")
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
                .help(bypassed ? "Enable \(slot.title)" : "Bypass \(slot.title)")
                .accessibilityLabel("Toggle \(slot.title)")
                .accessibilityAddTraits(.isToggle)
                .accessibilityValue(bypassed ? "Off" : "On")

                if draft != nil { nameField } else {
                Button(action: onOpen) {
                    Text(slot.title)
                        .font(SZFont.ui(12.5, .medium))
                        .strikethrough(bypassed)
                        .foregroundStyle(bypassed || chainBypassed ? Palette.mut : Palette.tx)
                        .lineLimit(1)
                        .truncationMode(.tail)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .help(slot.nickname == nil ? "Open editor" : "Open \(slot.display_name) editor")
                .accessibilityLabel("Open \(slot.title) editor")
                }
            }

            Text(detail)
                .font(SZFont.ui(11.5))
                .monospacedDigit()
                .lineLimit(1)
                .fixedSize()
                .help("Plug-in format and the delay it adds")
                .foregroundStyle(Palette.mut)

            if !single {
                Button(action: onMoveUp) {
                    Text("↑").font(SZFont.ui(12)).frame(width: 22, height: 26)
                }
                .buttonStyle(.plain)
                .foregroundStyle(index == 0 ? Palette.faint.opacity(0.4) : Palette.tx2)
                .disabled(index == 0)
                .accessibilityLabel("Move \(slot.title) up")

                Button(action: onMoveDown) {
                    Text("↓").font(SZFont.ui(12)).frame(width: 22, height: 26)
                }
                .buttonStyle(.plain)
                .foregroundStyle(index >= count - 1 ? Palette.faint.opacity(0.4) : Palette.tx2)
                .disabled(index >= count - 1)
                .accessibilityLabel("Move \(slot.title) down")
            }

            Button(action: onRemove) {
                Text("×").font(SZFont.ui(13)).frame(width: 22, height: 26)
            }
            .buttonStyle(.plain)
            .foregroundStyle(Palette.tx2)
            .accessibilityLabel("Remove \(slot.title)")
        }
        .padding(.horizontal, 8)
        .frame(minHeight: 34)
        .background(RoundedRectangle(cornerRadius: 5).fill(hover ? Palette.ctl : Palette.slot))
        .onHover { hover = $0 }
        .contextMenu {
            Button("Open editor", action: onOpen).disabled(blocked || failed)
            Button(bypassed ? "Enable" : "Bypass", action: onToggle).disabled(blocked || failed)
            Button("Rename…") { draft = slot.title }.disabled(blocked || failed)
            if blocked { Button("Unblock", action: onUnblock) }
            Divider()
            Button("Remove", role: .destructive, action: onRemove)
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(AccessibilityID.chainSlot(ownerId, index))
    }

    private var nameField: some View {
        TextField(
            "", text: Binding(get: { draft ?? "" }, set: { draft = $0 }),
            prompt: Text(slot.display_name).foregroundStyle(Palette.dim)
        )
        .textFieldStyle(.plain)
        .font(SZFont.ui(12.5, .medium))
        .foregroundStyle(Palette.tx)
        .focused($renaming)
        .padding(.horizontal, 6)
        .frame(maxWidth: .infinity, minHeight: 26)
        .background(RoundedRectangle(cornerRadius: 5).fill(Palette.panel))
        .overlay(RoundedRectangle(cornerRadius: 5).strokeBorder(Palette.accl, lineWidth: 1))
        .onAppear { renaming = true }
        .onSubmit(commitName)
        .onChange(of: renaming) { _, focused in if !focused { commitName() } }
        .onExitCommand { draft = nil }
        .help("Return keeps the name, Esc cancels, empty goes back to \(slot.display_name)")
        .accessibilityLabel("Name for \(slot.display_name)")
        .accessibilityIdentifier(AccessibilityID.slotRename(ownerId, index))
    }

    private func commitName() {
        guard let name = draft else { return }
        draft = nil
        if name != slot.title { onRename(name == slot.display_name ? "" : name) }
    }
}
