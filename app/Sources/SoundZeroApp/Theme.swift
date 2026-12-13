import SwiftUI

/// Mono · Red palette matching the approved Rack + Matrix north star (`docs/rack-matrix.html`
/// and `docs/ui-reference/`). Neutrals carry no hue; white = active; red = clip, blocked, bypass.
enum Palette {
    static let panel = Color(hex: 0x161616)
    static let header = Color(hex: 0x191919)
    static let foot = Color(hex: 0x101010)
    static let category = Color(hex: 0x101010)
    static let well = Color(hex: 0x0E0E0E)
    static let gainRow = Color(hex: 0x0D0D0D)
    static let appsBg = Color(hex: 0x0F0F0F)
    static let toolBg = Color(hex: 0x111111)
    static let cellBg = Color(hex: 0x131313)
    static let cellActive = Color(hex: 0x1D1D1D)
    static let cellCurrent = Color(hex: 0x2C2C2C)
    static let slot = Color(hex: 0x1A1A1A)
    static let open = Color(hex: 0x1E1E1E)
    static let focus = Color(hex: 0x202020)
    static let ctl = Color(hex: 0x212121)
    static let menuBg = Color(hex: 0x242424)
    static let pillBg = Color(hex: 0x0B0B0B)
    static let pillActive = Color(hex: 0x393939)
    static let hover = Color(hex: 0x303030)

    static let hair = Color(hex: 0x282828)
    static let hair2 = Color(hex: 0x2A2A2A)
    static let line = Color(hex: 0x303030)
    static let panelBorder = Color(hex: 0x373737)
    static let ctlBorder = Color(hex: 0x393939)
    static let ghostBorder = Color(hex: 0x3C3C3C)
    static let plusBorder = Color(hex: 0x414141)
    static let menuBorder = Color(hex: 0x444444)
    static let track = Color(hex: 0x434343)
    static let trackDisabled = Color(hex: 0x373737)

    static let faint = Color(hex: 0x6E6E6E)
    static let dim = Color(hex: 0x888888)
    static let mut = Color(hex: 0xAAAAAA)
    static let tx2 = Color(hex: 0xDDDDDD)
    static let tx = Color(hex: 0xF2F2F2)
    static let acc = Color(hex: 0xEDEDED)
    static let accs = Color(hex: 0x383838)
    static let accl = Color(hex: 0xAAAAAA)
    static let onacc = Color(hex: 0x101010)
    static let red = Color(hex: 0xFC5950)
    static let redBorder = Color(hex: 0x84322D)
    static let redBg = Color(hex: 0x37201E)

    /// Meter gradient stops (bottom → top): muted silver → crisp white → clip red.
    static let meterLow = NSColor(hex: 0xB1B1B1)
    static let meterMid = NSColor(hex: 0xF3F3F3)
    static let meterClip = NSColor(hex: 0xFC5950)
    static let meterTrack = NSColor(hex: 0x383838)
    static let meterFaint = NSColor(hex: 0x6E6E6E)
    static let meterHold = NSColor(hex: 0xFFFFFF)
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

/// Michroma for the wordmark; Schibsted Grotesk for controls and tabular digits.
enum SZFont {
    static func ui(_ size: CGFloat, _ weight: Font.Weight = .regular) -> Font {
        .custom("Schibsted Grotesk", fixedSize: size).weight(weight)
    }

    static func michroma(_ size: CGFloat) -> Font {
        .custom("Michroma", fixedSize: size)
    }
}

/// Square icon button (pin, gear, +, chevron).
struct SquareButtonStyle: ButtonStyle {
    var size: CGFloat = 28
    var radius: CGFloat = 6
    var active = false
    var bordered = false
    var fill: Color? = nil

    func makeBody(configuration: Configuration) -> some View {
        BodyView(
            configuration: configuration, size: size, radius: radius,
            active: active, bordered: bordered, fill: fill
        )
    }

    private struct BodyView: View {
        let configuration: Configuration
        let size: CGFloat
        let radius: CGFloat
        let active: Bool
        let bordered: Bool
        let fill: Color?
        @Environment(\.isEnabled) private var isEnabled
        @State private var hover = false

        var body: some View {
            let bg: Color = active ? Palette.accs : (hover && isEnabled ? Palette.hover : (fill ?? .clear))
            configuration.label
                .foregroundStyle(active ? Color.white : (isEnabled ? Palette.mut : Palette.faint))
                .frame(width: size, height: size)
                .background(RoundedRectangle(cornerRadius: radius).fill(bg))
                .overlay(
                    RoundedRectangle(cornerRadius: radius)
                        .strokeBorder(bordered ? Palette.plusBorder : .clear, lineWidth: 1)
                )
                .opacity(isEnabled ? (configuration.isPressed ? 0.72 : 1) : 0.27)
                .contentShape(Rectangle())
                .onHover { hover = $0 }
        }
    }
}

/// Ghost outline button (Gain…, Disconnect, Duplicate, Delete, Export JSON…, Reinstall, Quit, Bypass all).
struct GhostButtonStyle: ButtonStyle {
    var engagedRed = false
    var height: CGFloat = 30
    var horizontalPadding: CGFloat = 11

    func makeBody(configuration: Configuration) -> some View {
        BodyView(
            configuration: configuration, engagedRed: engagedRed,
            height: height, horizontalPadding: horizontalPadding
        )
    }

    private struct BodyView: View {
        let configuration: Configuration
        let engagedRed: Bool
        let height: CGFloat
        let horizontalPadding: CGFloat
        @Environment(\.isEnabled) private var isEnabled
        @State private var hover = false

        var body: some View {
            configuration.label
                .font(SZFont.ui(12, .medium))
                .foregroundStyle(engagedRed ? Palette.red : Palette.tx2)
                .padding(.horizontal, horizontalPadding)
                .frame(height: height)
                .background(
                    RoundedRectangle(cornerRadius: 6)
                        .fill(hover && isEnabled ? Palette.hover : .clear)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: 6)
                        .strokeBorder(engagedRed ? Palette.redBorder : Palette.ghostBorder, lineWidth: 1)
                )
                .opacity(isEnabled ? (configuration.isPressed ? 0.75 : 1) : 0.5)
                .contentShape(Rectangle())
                .onHover { hover = $0 }
        }
    }
}

/// Source route toggle chip (white fill + dark text when active, ghost border when off).
struct ChipButtonStyle: ButtonStyle {
    let selected: Bool

    func makeBody(configuration: Configuration) -> some View {
        BodyView(configuration: configuration, selected: selected)
    }

    private struct BodyView: View {
        let configuration: Configuration
        let selected: Bool
        @State private var hover = false

        var body: some View {
            configuration.label
                .font(SZFont.ui(11.5, selected ? .semibold : .medium))
                .monospacedDigit()
                .foregroundStyle(selected ? Palette.onacc : Palette.tx2)
                .padding(.horizontal, 10)
                .frame(height: 28)
                .background(
                    RoundedRectangle(cornerRadius: 6)
                        .fill(selected ? Palette.acc : (hover ? Palette.hover : .clear))
                )
                .overlay(
                    RoundedRectangle(cornerRadius: 6)
                        .strokeBorder(selected ? .clear : Palette.ghostBorder, lineWidth: 1)
                )
                .opacity(configuration.isPressed ? 0.75 : 1)
                .contentShape(Rectangle())
                .onHover { hover = $0 }
        }
    }
}

/// Text-only action (`+ Add plug-in ⌘K`, `Remove output`, `Open settings`).
struct LinkButtonStyle: ButtonStyle {
    var color: Color = Palette.tx2
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(SZFont.ui(11.5, .medium))
            .foregroundStyle(color)
            .opacity(configuration.isPressed ? 0.6 : 1)
            .contentShape(Rectangle())
    }
}

/// Power glyph used on Bypass all, Chain bypass, and slot power toggles.
struct PowerGlyph: Shape {
    func path(in rect: CGRect) -> Path {
        let s = rect.width / 24
        var p = Path()
        p.move(to: CGPoint(x: 12 * s, y: 2.5 * s))
        p.addLine(to: CGPoint(x: 12 * s, y: 11.5 * s))
        p.addArc(
            center: CGPoint(x: 12 * s, y: 13 * s), radius: 8.2 * s,
            startAngle: .degrees(-130), endAngle: .degrees(-50), clockwise: true
        )
        return p
    }
}

struct PowerIcon: View {
    var size: CGFloat = 14
    var body: some View {
        PowerGlyph()
            .stroke(style: StrokeStyle(lineWidth: max(1.3, size * 0.11), lineCap: .round))
            .frame(width: size, height: size)
    }
}

/// Hairline divider with an explicit colour (1 pt rules).
struct Hairline: View {
    var color: Color = Palette.line
    var body: some View {
        Rectangle().fill(color).frame(height: 1)
    }
}
