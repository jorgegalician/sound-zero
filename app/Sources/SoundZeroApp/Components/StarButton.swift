import SwiftUI

/// Favorite toggle shared by the app rows and the plug-in search.
struct StarButton: View {
    let on: Bool
    let help: String
    let label: String
    let accessibilityId: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            StarGlyph()
                .fill(on ? Color.white : .clear)
                .overlay(StarGlyph().stroke(on ? Color.white : Color(hex: 0x999999), lineWidth: 1.3))
                .frame(width: 15, height: 15)
                .frame(width: 24, height: 24)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(help)
        .accessibilityLabel(label)
        .accessibilityAddTraits(.isToggle)
        .accessibilityValue(on ? "On" : "Off")
        .accessibilityIdentifier(accessibilityId)
    }
}

struct StarGlyph: Shape {
    func path(in r: CGRect) -> Path {
        let pts: [(CGFloat, CGFloat)] = [
            (8, 1.8), (9.9, 5.7), (14.2, 6.3), (11.1, 9.3), (11.8, 13.6),
            (8, 11.6), (4.2, 13.6), (4.9, 9.3), (1.8, 6.3), (6.1, 5.7),
        ]
        var p = Path()
        for (i, (x, y)) in pts.enumerated() {
            let pt = CGPoint(x: r.minX + x / 16 * r.width, y: r.minY + y / 16 * r.height)
            if i == 0 { p.move(to: pt) } else { p.addLine(to: pt) }
        }
        p.closeSubpath()
        return p
    }
}
