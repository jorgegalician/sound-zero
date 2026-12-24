import SwiftUI

struct RackView: View {
    let store: SoundZeroStore
    let ui: PanelState

    var body: some View {
        let outputs = store.state?.outputs ?? []
        let device = store.activeDevice
        let showHardwareInputs = (device?.input_channels ?? 0) >= 2
        VStack(spacing: 0) {
            CategoryBar(title: "Outputs", topBorder: false)
            ForEach(Array(outputs.enumerated()), id: \.element.id) { idx, output in
                OutputRow(store: store, ui: ui, output: output, isFirst: idx == 0)
            }
            if showHardwareInputs {
                CategoryBar(title: "Inputs", topBorder: true)
                InputRows(store: store, ui: ui)
            }
            AppsRow(store: store, ui: ui)
        }
    }
}

struct CategoryBar: View {
    let title: String
    var topBorder = true

    var body: some View {
        Text(title)
            .font(SZFont.ui(12, .medium))
            .foregroundStyle(Palette.mut)
            .padding(.vertical, 7)
            .padding(.horizontal, 19)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Palette.category)
            .overlay(alignment: .top) {
                if topBorder { Hairline(color: Color(hex: 0x292929)) }
            }
            .overlay(alignment: .bottom) { Hairline(color: Color(hex: 0x292929)) }
            .accessibilityAddTraits(.isHeader)
    }
}

/// Shared 6-column Rack signal row + inline expandable 2-column drawer (`tray`).
struct RackRowShell<Control: View, Selector: View, Add: View, Drawer: View>: View {
    let id: String
    let store: SoundZeroStore
    let ui: PanelState
    let meterNodeId: String
    let meterDimmed: Bool
    let name: String
    let subtitle: String?
    let selectOutputOnOpen: Bool
    var topDivider = true
    @ViewBuilder let control: () -> Control
    @ViewBuilder let selector: () -> Selector
    @ViewBuilder let add: () -> Add
    @ViewBuilder let drawer: () -> Drawer

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let open = ui.openNodeId == id
        VStack(spacing: 0) {
            HStack(spacing: 12) {
                StereoMeter(nodeId: meterNodeId, dimmed: meterDimmed, label: name, feed: store.meters)
                    .frame(width: RowMetrics.meterWidth, height: 32)

                Button(action: toggle) {
                    VStack(alignment: .leading, spacing: 3) {
                        Text(name)
                            .font(SZFont.ui(14, .semibold))
                            .foregroundStyle(Palette.tx)
                            .lineLimit(1)
                            .truncationMode(.tail)
                        if let subtitle, !subtitle.isEmpty {
                            Text(subtitle)
                                .font(SZFont.ui(11, .regular))
                                .foregroundStyle(Palette.mut)
                                .lineLimit(1)
                                .truncationMode(.tail)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(open ? "Collapse \(name)" : "Expand \(name)")
                .accessibilityValue(subtitle ?? "")
                .accessibilityIdentifier(AccessibilityID.rackRow(id))

                control()
                    .frame(width: RowMetrics.controlColumnWidth, alignment: .leading)

                selector()
                    .frame(width: RowMetrics.deviceWidth, alignment: .trailing)

                add()
                    .frame(width: RowMetrics.actionWidth)

                Button(action: toggle) {
                    Group {
                        if open {
                            ChevronDownGlyph()
                                .stroke(style: StrokeStyle(lineWidth: 1.7, lineCap: .round, lineJoin: .round))
                        } else {
                            ChevronRightGlyph()
                                .stroke(style: StrokeStyle(lineWidth: 1.7, lineCap: .round, lineJoin: .round))
                        }
                    }
                    .frame(width: 14, height: 14)
                    .foregroundStyle(open ? Color.white : Palette.mut)
                }
                .buttonStyle(SquareButtonStyle(size: 26, radius: 6, active: false))
                .accessibilityLabel(open ? "Collapse \(name)" : "Expand \(name)")
                .accessibilityIdentifier(AccessibilityID.rackToggle(id))
                .frame(width: RowMetrics.chevronWidth)
            }
            .padding(.leading, 20)
            .padding(.trailing, 14)
            .padding(.vertical, 10)
            .frame(minHeight: 58)
            .modifier(RackRowSurface(open: open, toggle: toggle))
            .overlay(alignment: .top) {
                if topDivider || open { Hairline(color: Palette.hair) }
            }

            if open {
                VStack(alignment: .leading, spacing: 13) {
                    drawer()
                }
                .padding(.top, 13)
                .padding(.bottom, 13)
                .padding(.leading, 46)
                .padding(.trailing, 15)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Palette.well)
                .overlay(alignment: .bottom) { Hairline(color: Palette.line) }
            }
        }
    }

    private func toggle() {
        withAnimation(reduceMotion ? nil : .easeOut(duration: 0.16)) {
            ui.toggleDrawer(id, selectOutput: selectOutputOnOpen)
        }
    }
}

/// Makes the parts of a Rack row that no control claims open and close it, with a hover fill.
/// It sits behind the controls, so sliders, menus and the meter's peak reset keep their clicks.
struct RackRowSurface: ViewModifier {
    let open: Bool
    let toggle: () -> Void
    @State private var hover = false

    func body(content: Content) -> some View {
        content
            .background {
                Rectangle()
                    .fill(open ? (hover ? Palette.ctl : Palette.open) : (hover ? Palette.open : Palette.panel))
                    .onTapGesture(perform: toggle)
                    .accessibilityHidden(true)
            }
            .onHover { hover = $0 }
    }
}

extension View {
    /// A disabled button lets clicks through; this keeps them from opening the row behind it.
    func absorbsRowClicks() -> some View {
        background { Color.clear.contentShape(Rectangle()).onTapGesture {}.accessibilityHidden(true) }
    }
}

struct TrayRow<LabelContent: View, BodyContent: View>: View {
    var alignment: VerticalAlignment = .center
    @ViewBuilder let label: () -> LabelContent
    @ViewBuilder let content: () -> BodyContent

    var body: some View {
        HStack(alignment: alignment, spacing: 12) {
            label()
                .frame(width: RowMetrics.trayLabelWidth, alignment: .leading)
            content()
                .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}
