import SwiftUI

/// Shared column widths for the 1U signal rows (volume slider, device dropdown).
enum RowMetrics {
    static let sliderWidth: CGFloat = 140
    static let deviceWidth: CGFloat = 178
    /// Readout to the right of the slider track ("100%").
    static let percentWidth: CGFloat = 34
    static let percentGap: CGFloat = 6
    /// Full volume column: track + gap + readout.
    static var volumeColumnWidth: CGFloat { sliderWidth + percentGap + percentWidth }
}

/// Volume slider, one size everywhere (device rows and APPS lines). On a device row it drives only
/// the device's own volume (D10); `value == nil` means the device has none, so the slider stays
/// hollow and disabled and the tooltip says where to set it.
struct VolumeSlider: View {
    let value: Float?
    let disabledHelp: String
    let label: String
    let onChange: (Float) -> Void
    private let width = RowMetrics.sliderWidth

    @State private var dragValue: Float?

    var body: some View {
        let v = dragValue ?? value
        let knob: CGFloat = 11
        let x = CGFloat(v ?? 0.86) * (width - knob)
        HStack(spacing: RowMetrics.percentGap) {
            track(v: v, knob: knob, x: x)
            Text(v.map { "\(Int(($0 * 100).rounded()))%" } ?? "—")
                .font(SZFont.ui(11).monospacedDigit())
                .foregroundStyle(v == nil ? Palette.faint : Palette.mut)
                .frame(width: RowMetrics.percentWidth, alignment: .trailing)
                .accessibilityHidden(true)
        }
    }

    private func track(v: Float?, knob: CGFloat, x: CGFloat) -> some View {
        ZStack(alignment: .leading) {
            Capsule().fill(Palette.track).frame(width: width, height: 3)
            if let v {
                Capsule().fill(Palette.acc).frame(width: max(3, CGFloat(v) * width), height: 3)
                Circle().fill(Palette.tx).frame(width: knob, height: knob).offset(x: x)
            } else {
                Circle()
                    .fill(Palette.panel)
                    .overlay(Circle().strokeBorder(Palette.faint, lineWidth: 1.5))
                    .frame(width: 10, height: 10)
                    .offset(x: x)
            }
        }
        .frame(width: width, height: 16)
        .contentShape(Rectangle())
        .gesture(
            DragGesture(minimumDistance: 0)
                .onChanged { g in
                    guard value != nil else { return }
                    let f = Float(max(0, min(1, (g.location.x - knob / 2) / (width - knob))))
                    dragValue = f
                    onChange(f)
                }
                .onEnded { _ in dragValue = nil }
        )
        .help(v.map { "\(label) · \(Int(($0 * 100).rounded()))%" } ?? disabledHelp)
        // A real slider for VoiceOver (a custom view with an adjustable action shows up as
        // AXUnknown, so it is not announced as a slider). Arrow keys step 5%.
        .accessibilityRepresentation {
            Slider(
                value: Binding(get: { Double(value ?? 0) }, set: { onChange(Float($0)) }),
                in: 0...1, step: 0.05
            ) { Text(label) }
                .disabled(value == nil)
                .accessibilityValue(v.map { "\(Int(($0 * 100).rounded())) percent" } ?? "Not available")
                .accessibilityHint(value == nil ? disabledHelp : "")
        }
    }
}

/// Dropdown look for a SwiftUI `Menu` label: 28 pt control well with a small ▼.
struct DropdownLabel: View {
    let text: String
    var width: CGFloat? = RowMetrics.deviceWidth
    var height: CGFloat = 28

    var body: some View {
        HStack(spacing: 4) {
            Text(text)
                .font(SZFont.ui(12))
                .foregroundStyle(Palette.tx)
                .lineLimit(1)
                .truncationMode(.tail)
            Spacer(minLength: 0)
            Text("▼").font(.system(size: 7)).foregroundStyle(Palette.dim)
        }
        .padding(.horizontal, 8)
        .frame(width: width, height: height)
        .frame(maxWidth: width == nil ? .infinity : nil)
        .background(RoundedRectangle(cornerRadius: 7).fill(Palette.ctl))
        .overlay(RoundedRectangle(cornerRadius: 7).strokeBorder(Palette.line, lineWidth: 1))
        .contentShape(Rectangle())
    }
}

extension View {
    /// Shows a `Menu` with our own label instead of the stock pop-up button chrome.
    func plainMenu() -> some View {
        menuStyle(.button).buttonStyle(.plain).menuIndicator(.hidden).fixedSize()
    }
}

/// Square checkbox: white fill + dark tick when on, faint outline when off.
struct CheckBox: View {
    let title: String
    let isOn: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 6) {
                ZStack {
                    RoundedRectangle(cornerRadius: 3)
                        .fill(isOn ? Palette.acc : .clear)
                    RoundedRectangle(cornerRadius: 3)
                        .strokeBorder(isOn ? Palette.acc : Palette.faint, lineWidth: 1.5)
                    if isOn {
                        Image(systemName: "checkmark")
                            .font(.system(size: 8, weight: .heavy))
                            .foregroundStyle(Palette.onacc)
                    }
                }
                .frame(width: 14, height: 14)
                Text(title).font(SZFont.ui(11.5)).foregroundStyle(Palette.tx2)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(.isToggle)
        .accessibilityValue(isOn ? "On" : "Off")
    }
}

/// White-when-on switch (Launch at login).
struct SwitchToggleStyle: ToggleStyle {
    func makeBody(configuration: Configuration) -> some View {
        Button { configuration.isOn.toggle() } label: {
            HStack {
                configuration.label
                Spacer()
                ZStack(alignment: configuration.isOn ? .trailing : .leading) {
                    Capsule().fill(configuration.isOn ? Palette.acc : Palette.track)
                    Circle()
                        .fill(configuration.isOn ? Palette.onacc : Palette.dim)
                        .frame(width: 14, height: 14)
                        .padding(2)
                }
                .frame(width: 30, height: 18)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityValue(configuration.isOn ? "On" : "Off")
    }
}

/// Header pin glyph (push-pin outline).
struct PinGlyph: Shape {
    func path(in rect: CGRect) -> Path {
        let s = rect.width / 14
        func p(_ x: CGFloat, _ y: CGFloat) -> CGPoint { CGPoint(x: x * s, y: y * s) }
        var path = Path()
        path.move(to: p(5, 1.5)); path.addLine(to: p(9, 1.5))
        path.move(to: p(6, 1.5)); path.addLine(to: p(6, 5.5)); path.addLine(to: p(3.5, 8))
        path.addLine(to: p(10.5, 8)); path.addLine(to: p(8, 5.5)); path.addLine(to: p(8, 1.5))
        path.move(to: p(7, 8)); path.addLine(to: p(7, 12.5))
        return path
    }
}

/// Header gear glyph: ring, hub and eight teeth.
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
            ctx.stroke(ring, with: shading, lineWidth: 1.6 * s)
            ctx.stroke(hub, with: shading, lineWidth: 1.4 * s)
            ctx.stroke(teeth, with: shading, lineWidth: 2.3 * s)
        }
        .frame(width: 16, height: 16)
    }
}

/// Row chevron (rotates 180° when the row is open).
struct ChevronGlyph: Shape {
    func path(in rect: CGRect) -> Path {
        let s = rect.width / 12
        var p = Path()
        p.move(to: CGPoint(x: 3 * s, y: 4.5 * s))
        p.addLine(to: CGPoint(x: 6 * s, y: 7.5 * s))
        p.addLine(to: CGPoint(x: 9 * s, y: 4.5 * s))
        return p
    }
}

/// Short display name for tight dropdowns: drops an owner prefix ("Jorge’s AirPods Pro").
func shortDeviceName(_ name: String) -> String {
    for sep in ["’s ", "'s "] {
        if let r = name.range(of: sep), r.lowerBound > name.startIndex,
           !name[name.startIndex..<r.lowerBound].contains(" ") {
            return String(name[r.upperBound...])
        }
    }
    return name
}
