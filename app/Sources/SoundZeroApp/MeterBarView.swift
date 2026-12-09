import SwiftUI

/// Adaptive native macOS horizontal Peak + Peak-Hold + LUFS-S level meter bar.
struct MeterBarView: View {
    let peakDb: Float
    let peakHoldDb: Float
    let lufsShort: Float
    var onResetHold: (() -> Void)? = nil

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private func normalized(_ db: Float) -> CGFloat {
        let clamped = max(-60.0, min(0.0, Double(db)))
        return CGFloat((clamped + 60.0) / 60.0)
    }

    private var barColor: Color {
        if peakDb > -1.0 { return .red }
        if peakDb > -9.0 { return .orange }
        return .green
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            GeometryReader { geo in
                ZStack(alignment: .leading) {
                    Capsule()
                        .fill(.quaternary)
                    Capsule()
                        .fill(barColor.gradient)
                        .frame(width: max(2, geo.size.width * normalized(peakDb)))
                        .animation(reduceMotion ? nil : .linear(duration: 0.05), value: peakDb)
                    if peakHoldDb > -59.5 {
                        RoundedRectangle(cornerRadius: 1)
                            .fill(peakHoldDb > -1.0 ? Color.red : Color.primary.opacity(0.75))
                            .frame(width: 2, height: 8)
                            .offset(x: max(0, min(geo.size.width - 2, geo.size.width * normalized(peakHoldDb) - 1)))
                    }
                }
            }
            .frame(height: 8)
            .contentShape(Rectangle())
            .onTapGesture {
                onResetHold?()
            }
            .help("Click to reset peak hold")

            HStack {
                Text(peakDb <= -119 ? "−∞ dB" : String(format: "%.1f dB", peakDb))
                if peakHoldDb > -119 {
                    Text(String(format: "(%.1f)", peakHoldDb))
                        .foregroundStyle(peakHoldDb > -1.0 ? Color.red : Color.secondary)
                }
                Spacer()
                Text(lufsShort <= -119 ? "−∞ LUFS" : String(format: "%.1f LUFS", lufsShort))
            }
            .font(.system(.caption2, design: .monospaced))
            .foregroundStyle(.secondary)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Output Level")
        .accessibilityValue(
            peakDb <= -119
                ? "Silent"
                : String(format: "Peak %.1f dB, Hold %.1f dB, %.1f LUFS", peakDb, peakHoldDb, lufsShort)
        )
    }
}
