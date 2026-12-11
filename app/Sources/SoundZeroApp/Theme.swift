import SwiftUI

/// Mono · Red palette (`.pal-mono` on the target design board), converted from OKLCH to sRGB.
/// Neutrals carry no hue; white means "on"; red is reserved for clipping, blocked plug-ins and
/// bypass; anything disabled or bypassed is grey.
enum Palette {
    static let panel = Color(hex: 0x141414)
    static let foot = Color(hex: 0x0F0F0F)
    static let well = Color(hex: 0x0C0C0C)
    static let slot = Color(hex: 0x171717)
    static let open = Color(hex: 0x181818)
    static let ctl = Color(hex: 0x1C1C1C)
    static let hair = Color(hex: 0x202020)
    static let hair2 = Color(hex: 0x282828)
    static let line = Color(hex: 0x303030)
    static let track = Color(hex: 0x262626)
    static let faint = Color(hex: 0x636363)
    static let dim = Color(hex: 0x989898)
    static let mut = Color(hex: 0xB1B1B1)
    static let tx2 = Color(hex: 0xD7D7D7)
    static let tx = Color(hex: 0xEEEEEE)
    static let acc = Color(hex: 0xF2F2F2)
    static let accs = Color(hex: 0x333333)
    static let accl = Color(hex: 0x868686)
    static let onacc = Color(hex: 0x0B0B0B)
    static let red = Color(hex: 0xFC5950)

    /// Meter gradient stops (bottom → top): m1, acc at 72 %, m3 (clip red).
    static let meterLow = NSColor(hex: 0xDEDEDE)
    static let meterMid = NSColor(hex: 0xF2F2F2)
    static let meterClip = NSColor(hex: 0xF9423D)
    static let meterTrack = NSColor(hex: 0x262626)
    static let meterFaint = NSColor(hex: 0x636363)
    static let meterHold = NSColor(hex: 0xEEEEEE)
}

extension Color {
    init(hex: UInt32) {
        self.init(
            .sRGB,
            red: Double((hex >> 16) & 0xFF) / 255,
            green: Double((hex >> 8) & 0xFF) / 255,
            blue: Double(hex & 0xFF) / 255
        )
    }
}

extension NSColor {
    convenience init(hex: UInt32) {
        self.init(
            srgbRed: CGFloat((hex >> 16) & 0xFF) / 255,
            green: CGFloat((hex >> 8) & 0xFF) / 255,
            blue: CGFloat(hex & 0xFF) / 255,
            alpha: 1
        )
    }
}

/// Michroma for the wordmark and engraved labels; Schibsted Grotesk for everything else.
/// Both ship in `Contents/Resources/Fonts` (OFL) via `ATSApplicationFontsPath`.
enum SZFont {
    static func ui(_ size: CGFloat, _ weight: Font.Weight = .regular) -> Font {
        .custom("Schibsted Grotesk", fixedSize: size).weight(weight)
    }

    static func michroma(_ size: CGFloat) -> Font {
        .custom("Michroma", fixedSize: size)
    }
}

/// Small engraved rack label (`.eng`): Michroma 8.5 pt, wide tracking, dim.
struct Engraved: View {
    let text: String
    var body: some View {
        Text(text)
            .font(SZFont.michroma(8.5))
            .tracking(8.5 * 0.14)
            .foregroundStyle(Palette.dim)
            .lineLimit(1)
    }
}

/// Bordered square icon button (pin, gear, add, chevron).
struct SquareButtonStyle: ButtonStyle {
    var size: CGFloat = 28
    var radius: CGFloat = 7
    var active = false
    var bordered = true

    func makeBody(configuration: Configuration) -> some View {
        SquareButtonBody(
            configuration: configuration, size: size, radius: radius,
            active: active, bordered: bordered
        )
    }

    private struct SquareButtonBody: View {
        let configuration: Configuration
        let size: CGFloat
        let radius: CGFloat
        let active: Bool
        let bordered: Bool
        @Environment(\.isEnabled) private var isEnabled
        @State private var hover = false

        var body: some View {
            configuration.label
                .foregroundStyle(active ? Palette.acc : (isEnabled ? Palette.tx2 : Palette.faint))
                .frame(width: size, height: size)
                .background(
                    RoundedRectangle(cornerRadius: radius)
                        .fill(active ? Palette.accs : (hover && isEnabled ? Palette.ctl : .clear))
                )
                .overlay(
                    RoundedRectangle(cornerRadius: radius)
                        .strokeBorder(bordered ? Palette.line : .clear, lineWidth: 1)
                )
                .opacity(configuration.isPressed ? 0.7 : 1)
                .contentShape(Rectangle())
                .onHover { hover = $0 }
        }
    }
}

/// Text-only action (`Reinstall`, `Export…`, `Save`, `Remove`).
struct LinkButtonStyle: ButtonStyle {
    var color: Color = Palette.acc
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(SZFont.ui(12, .medium))
            .foregroundStyle(color)
            .opacity(configuration.isPressed ? 0.6 : 1)
            .contentShape(Rectangle())
    }
}

/// Bypass button: neutral outline when off, solid red when engaged.
struct BypassButtonStyle: ButtonStyle {
    let engaged: Bool
    var height: CGFloat = 28

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(SZFont.ui(12, .semibold))
            .foregroundStyle(engaged ? Palette.onacc : Palette.tx2)
            .padding(.horizontal, 11)
            .frame(height: height)
            .background(RoundedRectangle(cornerRadius: 8).fill(engaged ? Palette.red : .clear))
            .overlay(
                RoundedRectangle(cornerRadius: 8)
                    .strokeBorder(engaged ? Palette.red : Palette.line, lineWidth: 1)
            )
            .opacity(configuration.isPressed ? 0.75 : 1)
            .contentShape(Rectangle())
    }
}

/// Power glyph used on the bypass buttons.
struct PowerGlyph: Shape {
    func path(in rect: CGRect) -> Path {
        let s = rect.width / 16
        var p = Path()
        p.move(to: CGPoint(x: 8 * s, y: 1.8 * s))
        p.addLine(to: CGPoint(x: 8 * s, y: 7.8 * s))
        p.addArc(
            center: CGPoint(x: 8 * s, y: 9 * s), radius: 5.2 * s,
            startAngle: .degrees(-130), endAngle: .degrees(-50), clockwise: true
        )
        return p
    }
}

struct PowerIcon: View {
    var size: CGFloat = 11
    var body: some View {
        PowerGlyph()
            .stroke(style: StrokeStyle(lineWidth: 1.9 * size / 16 * 1.4, lineCap: .round))
            .frame(width: size, height: size)
    }
}

/// Hairline divider with an explicit colour (the panel's own 1 pt rules).
struct Hairline: View {
    var color: Color = Palette.hair
    var body: some View {
        Rectangle().fill(color).frame(height: 1)
    }
}
