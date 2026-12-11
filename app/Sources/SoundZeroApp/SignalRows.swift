import SwiftUI

/// OUTPUTS then INPUTS, one 56 pt "1U" row per signal.
struct SignalRows: View {
    let store: SoundZeroStore
    let ui: PanelState

    var body: some View {
        VStack(spacing: 0) {
            SectionLabel(text: "OUTPUTS")
            ForEach(store.state?.outputs ?? []) { output in
                OutputRow(store: store, ui: ui, output: output)
            }
            SectionLabel(text: "INPUTS")
            InputRows(store: store, ui: ui)
            AppsRow(store: store, ui: ui)
        }
    }
}

private struct SectionLabel: View {
    let text: String
    var body: some View {
        Engraved(text: text)
            .padding(EdgeInsets(top: 14, leading: 16, bottom: 6, trailing: 16))
            .frame(maxWidth: .infinity, alignment: .leading)
            .overlay(alignment: .top) { Hairline(color: Palette.hair2) }
            .accessibilityAddTraits(.isHeader)
    }
}

/// Row anatomy: meter · kind/name · volume (or nothing) · device · + · chevron, and the well
/// that opens under it.
struct RowShell<Control: View, Device: View, Add: View, Well: View>: View {
    let id: String
    let ui: PanelState
    /// Node to meter and whether it is greyed; `nil` where the engine has no meter.
    let meter: (nodeId: String, dimmed: Bool)?
    let kind: String
    let name: String
    var nameColor = Palette.tx
    var expandable = true
    @ViewBuilder let control: () -> Control
    @ViewBuilder let device: () -> Device
    @ViewBuilder let add: () -> Add
    @ViewBuilder let well: () -> Well

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let open = expandable && ui.expanded.contains(id)
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                Group {
                    if let meter {
                        StereoMeter(nodeId: meter.nodeId, dimmed: meter.dimmed, label: name)
                    } else {
                        Color.clear
                    }
                }
                .frame(width: 14, height: 36)
                VStack(alignment: .leading, spacing: 4) {
                    Engraved(text: kind)
                    Text(name)
                        .font(SZFont.ui(13.5, .semibold))
                        .foregroundStyle(nameColor)
                        .lineLimit(1)
                        .truncationMode(.tail)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityElement(children: .combine)
                control().frame(width: RowMetrics.volumeColumnWidth, alignment: .leading)
                device().frame(width: RowMetrics.deviceWidth)
                add().frame(width: 28)
                Group {
                    if expandable {
                        Button {
                            withAnimation(reduceMotion ? nil : .easeOut(duration: 0.2)) {
                                ui.toggle(id)
                            }
                        } label: {
                            ChevronGlyph()
                                .stroke(style: StrokeStyle(lineWidth: 1.6, lineCap: .round, lineJoin: .round))
                                .frame(width: 12, height: 12)
                                .rotationEffect(.degrees(open ? 180 : 0))
                                .foregroundStyle(open ? Palette.acc : Palette.mut)
                        }
                        .buttonStyle(SquareButtonStyle(active: open, bordered: false))
                        .accessibilityLabel(open ? "Collapse \(name)" : "Expand \(name)")
                    } else {
                        Color.clear
                    }
                }
                .frame(width: 28)
            }
            .padding(.leading, 16)
            .padding(.trailing, 12)
            .frame(height: 56)
            .background(open ? Palette.open : .clear)
            .overlay(alignment: .top) { Hairline() }

            if open {
                VStack(alignment: .leading, spacing: 8) { well() }
                    .padding(EdgeInsets(top: 10, leading: 40, bottom: 12, trailing: 12))
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(Palette.well)
                    .overlay(alignment: .top) { Hairline() }
            }
        }
    }
}

