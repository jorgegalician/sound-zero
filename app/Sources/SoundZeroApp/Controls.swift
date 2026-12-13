import SwiftUI

/// Shared column widths for the 620 pt Rack signal rows (matching `docs/rack-matrix.html`).
enum RowMetrics {
    static let meterWidth: CGFloat = 12
    static let sliderWidth: CGFloat = 104
    static let readoutWidth: CGFloat = 54
    static let readoutGap: CGFloat = 8
    static var controlColumnWidth: CGFloat { sliderWidth + readoutGap + readoutWidth }
    static let deviceWidth: CGFloat = 162
    static let actionWidth: CGFloat = 28
    static let chevronWidth: CGFloat = 25
    static let trayLabelWidth: CGFloat = 60
}

/// Horizontal volume slider (`0...1` for hardware/app volume; `nil` = disabled hollow thumb + "On device").
struct VolumeSlider: View {
    let value: Float?
    let disabledHelp: String
    let label: String
    var sliderWidth: CGFloat = RowMetrics.sliderWidth
    var readoutWidth: CGFloat = RowMetrics.readoutWidth
    var disabledText = "On device"
    var accessibilityId: String? = nil
    let onChange: (Float) -> Void

    @State private var dragValue: Float?

    var body: some View {
        let v = dragValue ?? value
        let knob: CGFloat = 12
        let x = CGFloat(v ?? 0.86) * (sliderWidth - knob)
        HStack(spacing: RowMetrics.readoutGap) {
            track(v: v, knob: knob, x: x)
            Text(v.map { "\(Int(($0 * 100).rounded()))%" } ?? disabledText)
                .font(SZFont.ui(11.5).monospacedDigit())
                .foregroundStyle(v == nil ? Palette.mut : Color(hex: 0xC5C5C5))
                .frame(width: readoutWidth, alignment: .trailing)
                .lineLimit(1)
                .accessibilityHidden(true)
        }
    }

    private func track(v: Float?, knob: CGFloat, x: CGFloat) -> some View {
        ZStack(alignment: .leading) {
            Capsule()
                .fill(v == nil ? Palette.trackDisabled : Palette.track)
                .frame(width: sliderWidth, height: 3)
            if let v {
                Capsule()
                    .fill(Palette.acc)
                    .frame(width: max(3, CGFloat(v) * sliderWidth), height: 3)
                Circle()
                    .fill(Color(hex: 0xFAFAFA))
                    .frame(width: knob, height: knob)
                    .offset(x: x)
            } else {
                Circle()
                    .fill(Palette.panel)
                    .overlay(Circle().strokeBorder(Palette.dim, lineWidth: 1))
                    .frame(width: knob, height: knob)
                    .offset(x: x)
            }
        }
        .frame(width: sliderWidth, height: 22)
        .contentShape(Rectangle())
        .gesture(
            DragGesture(minimumDistance: 0)
                .onChanged { g in
                    guard value != nil else { return }
                    let f = Float(max(0, min(1, (g.location.x - knob / 2) / (sliderWidth - knob))))
                    dragValue = f
                    onChange(f)
                }
                .onEnded { _ in dragValue = nil }
        )
        .help(v.map { "\(label) · \(Int(($0 * 100).rounded()))%" } ?? disabledHelp)
        .accessibilityRepresentation {
            Slider(
                value: Binding(get: { Double(value ?? 0) }, set: { onChange(Float($0)) }),
                in: 0...1, step: 0.05
            ) { Text(label) }
                .disabled(value == nil)
                .accessibilityValue(v.map { "\(Int(($0 * 100).rounded())) percent" } ?? disabledText)
                .accessibilityHint(value == nil ? disabledHelp : "")
                .modifier(OptionalAccessibilityID(id: accessibilityId))
        }
    }
}

/// Shared Matrix route-gain horizontal slider (`-61...0` where `-61` = Mute, `-60...0` = dB).
struct RouteGainSlider: View {
    let gain: RouteGainModel
    let label: String
    let onChange: (RouteGainModel) -> Void

    @State private var dragGain: RouteGainModel?

    var body: some View {
        let current = dragGain ?? gain
        HStack(spacing: 12) {
            GeometryReader { geo in
                let w = max(geo.size.width, 24)
                let knob: CGFloat = 12
                let frac = CGFloat(current.fraction)
                let x = frac * (w - knob)
                ZStack(alignment: .leading) {
                    Capsule().fill(Palette.track).frame(height: 3)
                    Capsule().fill(Palette.acc).frame(width: max(0, frac * w), height: 3)
                    Circle()
                        .fill(Color(hex: 0xFAFAFA))
                        .frame(width: knob, height: knob)
                        .offset(x: x)
                }
                .frame(height: 24)
                .contentShape(Rectangle())
                .gesture(
                    DragGesture(minimumDistance: 0)
                        .onChanged { g in
                            let f = max(0, min(1, (g.location.x - knob / 2) / max(1, w - knob)))
                            let next = RouteGainModel.fromSliderInt(Int((f * 61.0).rounded()) - 61)
                            dragGain = next
                            if next != gain { onChange(next) }
                        }
                        .onEnded { _ in dragGain = nil }
                )
            }
            .frame(height: 24)
            .accessibilityRepresentation {
                Slider(
                    value: Binding(
                        get: { Double(current.sliderInt) },
                        set: { onChange(RouteGainModel.fromSliderInt(Int($0.rounded()))) }
                    ),
                    in: -61...0, step: 1
                ) { Text(label) }
                    .accessibilityValue(current.spokenText)
                    .accessibilityIdentifier(AccessibilityID.matrixGainSlider)
            }

            Text(current.displayText)
                .font(SZFont.ui(12, .medium).monospacedDigit())
                .foregroundStyle(Color.white)
                .frame(width: 46, alignment: .trailing)
                .accessibilityHidden(true)
        }
    }
}

/// Shared segmented pill bar for per-output listening modes (`Stereo | Mono | Left | Right | Side`).
struct MonitorModeBar: View {
    let outputId: String
    let outputName: String
    let selected: MonitorModeModel
    let onSelect: (MonitorModeModel) -> Void

    var body: some View {
        HStack(spacing: 3) {
            ForEach(MonitorModeModel.allCases) { mode in
                let active = mode == selected
                Button {
                    onSelect(mode)
                } label: {
                    Text(mode.displayName)
                        .font(SZFont.ui(12, active ? .semibold : .medium))
                        .foregroundStyle(active ? Color.white : Color(hex: 0xBBBBBB))
                        .padding(.horizontal, 13)
                        .frame(height: 26)
                        .background(
                            RoundedRectangle(cornerRadius: 6)
                                .fill(active ? Palette.pillActive : .clear)
                        )
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("\(outputName) monitor \(mode.displayName)")
                .accessibilityAddTraits(active ? .isSelected : [])
                .accessibilityIdentifier(AccessibilityID.monitorMode(outputId, mode))
            }
        }
        .padding(3)
        .background(RoundedRectangle(cornerRadius: 8).fill(Palette.pillBg))
        .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(Color(hex: 0x323232), lineWidth: 1))
        .accessibilityElement(children: .contain)
        .accessibilityLabel("\(outputName) monitoring")
    }
}

/// Dropdown chrome matching `rack-matrix.html` `<select>` controls (`#212121`, `#393939` border).
struct DropdownLabel: View {
    let text: String
    var width: CGFloat? = RowMetrics.deviceWidth
    var height: CGFloat = 30

    var body: some View {
        HStack(spacing: 6) {
            Text(text)
                .font(SZFont.ui(12, .medium))
                .foregroundStyle(Palette.acc)
                .lineLimit(1)
                .truncationMode(.tail)
            Spacer(minLength: 4)
            ChevronDownGlyph()
                .stroke(style: StrokeStyle(lineWidth: 1.7, lineCap: .round, lineJoin: .round))
                .frame(width: 9, height: 9)
                .foregroundStyle(Palette.acc)
        }
        .padding(.horizontal, 9)
        .frame(width: width, height: height)
        .background(RoundedRectangle(cornerRadius: 6).fill(Palette.ctl))
        .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(Palette.ctlBorder, lineWidth: 1))
        .contentShape(Rectangle())
    }
}

extension View {
    func plainMenu() -> some View {
        menuStyle(.button).buttonStyle(.plain).menuIndicator(.hidden).fixedSize()
    }
}

/// Square checkbox (`Mirror main`, `Launch at login`).
struct CheckBox: View {
    let title: String
    let isOn: Bool
    var accessibilityId: String? = nil
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 7) {
                ZStack {
                    RoundedRectangle(cornerRadius: 3)
                        .fill(isOn ? Palette.acc : .clear)
                    RoundedRectangle(cornerRadius: 3)
                        .strokeBorder(isOn ? Palette.acc : Palette.dim, lineWidth: 1.4)
                    if isOn {
                        Image(systemName: "checkmark")
                            .font(.system(size: 8.5, weight: .heavy))
                            .foregroundStyle(Palette.onacc)
                    }
                }
                .frame(width: 14, height: 14)
                Text(title).font(SZFont.ui(12, .medium)).foregroundStyle(Palette.tx2)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(.isToggle)
        .accessibilityValue(isOn ? "On" : "Off")
        .modifier(OptionalAccessibilityID(id: accessibilityId))
    }
}

struct OptionalAccessibilityID: ViewModifier {
    let id: String?
    func body(content: Content) -> some View {
        if let id { content.accessibilityIdentifier(id) } else { content }
    }
}

// MARK: - Vector Glyphs (matching `docs/rack-matrix.html` SVG icons)

struct PinGlyph: Shape {
    func path(in rect: CGRect) -> Path {
        let s = rect.width / 24
        func p(_ x: CGFloat, _ y: CGFloat) -> CGPoint { CGPoint(x: x * s, y: y * s) }
        var path = Path()
        path.move(to: p(15, 3)); path.addLine(to: p(21, 9)); path.addLine(to: p(18, 10))
        path.addLine(to: p(14, 15)); path.addLine(to: p(13, 20)); path.addLine(to: p(4, 11))
        path.addLine(to: p(9, 10)); path.addLine(to: p(14, 6)); path.closeSubpath()
        path.move(to: p(9, 15)); path.addLine(to: p(3, 21))
        return path
    }
}

struct RackGlyph: Shape {
    func path(in rect: CGRect) -> Path {
        let s = rect.width / 24
        var p = Path()
        p.addRect(CGRect(x: 3 * s, y: 4 * s, width: 18 * s, height: 6 * s))
        p.addRect(CGRect(x: 3 * s, y: 14 * s, width: 18 * s, height: 6 * s))
        p.move(to: CGPoint(x: 7 * s, y: 7 * s)); p.addLine(to: CGPoint(x: 8.5 * s, y: 7 * s))
        p.move(to: CGPoint(x: 7 * s, y: 17 * s)); p.addLine(to: CGPoint(x: 8.5 * s, y: 17 * s))
        return p
    }
}

struct GridGlyph: Shape {
    func path(in rect: CGRect) -> Path {
        let s = rect.width / 24
        var p = Path()
        p.addRect(CGRect(x: 3 * s, y: 3 * s, width: 18 * s, height: 18 * s))
        for k in [9.0, 15.0] {
            p.move(to: CGPoint(x: 3 * s, y: k * s)); p.addLine(to: CGPoint(x: 21 * s, y: k * s))
            p.move(to: CGPoint(x: k * s, y: 3 * s)); p.addLine(to: CGPoint(x: k * s, y: 21 * s))
        }
        return p
    }
}

struct InterfaceGlyph: Shape {
    func path(in rect: CGRect) -> Path {
        let s = rect.width / 24
        var p = Path()
        p.addRect(CGRect(x: 2 * s, y: 6 * s, width: 20 * s, height: 12 * s))
        p.move(to: CGPoint(x: 7 * s, y: 10 * s)); p.addLine(to: CGPoint(x: 7 * s, y: 14 * s))
        p.move(to: CGPoint(x: 11 * s, y: 10 * s)); p.addLine(to: CGPoint(x: 11 * s, y: 14 * s))
        p.addEllipse(in: CGRect(x: 15 * s, y: 10 * s, width: 4 * s, height: 4 * s))
        return p
    }
}

struct GearGlyph: View {
    var body: some View {
        Canvas { ctx, size in
            let s = size.width / 16
            let c = CGPoint(x: 8 * s, y: 8 * s)
            let ring = Path(ellipseIn: CGRect(x: c.x - 4.4 * s, y: c.y - 4.4 * s, width: 8.8 * s, height: 8.8 * s))
            let hub = Path(ellipseIn: CGRect(x: c.x - 1.7 * s, y: c.y - 1.7 * s, width: 3.4 * s, height: 3.4 * s))
            var teeth = Path()
            for i in 0..<8 {
                let a = Double(i) * .pi / 4
                let (dx, dy) = (CGFloat(cos(a)), CGFloat(sin(a)))
                teeth.move(to: CGPoint(x: c.x + dx * 4.4 * s, y: c.y + dy * 4.4 * s))
                teeth.addLine(to: CGPoint(x: c.x + dx * 6.8 * s, y: c.y + dy * 6.8 * s))
            }
            let shading = GraphicsContext.Shading.foreground
            ctx.stroke(ring, with: shading, lineWidth: 1.5 * s)
            ctx.stroke(hub, with: shading, lineWidth: 1.3 * s)
            ctx.stroke(teeth, with: shading, lineWidth: 2.1 * s)
        }
        .frame(width: 16, height: 16)
    }
}

struct ChevronRightGlyph: Shape {
    func path(in rect: CGRect) -> Path {
        let s = rect.width / 24
        var p = Path()
        p.move(to: CGPoint(x: 9 * s, y: 6 * s))
        p.addLine(to: CGPoint(x: 15 * s, y: 12 * s))
        p.addLine(to: CGPoint(x: 9 * s, y: 18 * s))
        return p
    }
}

struct ChevronDownGlyph: Shape {
    func path(in rect: CGRect) -> Path {
        let s = rect.width / 24
        var p = Path()
        p.move(to: CGPoint(x: 6 * s, y: 9 * s))
        p.addLine(to: CGPoint(x: 12 * s, y: 15 * s))
        p.addLine(to: CGPoint(x: 18 * s, y: 9 * s))
        return p
    }
}

struct CheckmarkGlyph: Shape {
    func path(in rect: CGRect) -> Path {
        let s = rect.width / 24
        var p = Path()
        p.move(to: CGPoint(x: 5 * s, y: 12 * s))
        p.addLine(to: CGPoint(x: 10 * s, y: 17 * s))
        p.addLine(to: CGPoint(x: 19 * s, y: 7 * s))
        return p
    }
}

func shortDeviceName(_ name: String) -> String {
    for sep in ["’s ", "'s "] {
        if let r = name.range(of: sep), r.lowerBound > name.startIndex,
           !name[name.startIndex..<r.lowerBound].contains(" ") {
            return String(name[r.upperBound...])
        }
    }
    return name
}
