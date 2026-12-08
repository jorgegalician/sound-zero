import SwiftUI

/// Adaptive native macOS horizontal Peak + LUFS-S level meter bar.
struct MeterBarView: View {
    let peakDb: Float
    let lufsShort: Float

    private var normalizedPeak: CGFloat {
        // Map [-60 dBFS, 0 dBFS] -> [0.0, 1.0]
        let clamped = max(-60.0, min(0.0, Double(peakDb)))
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
                        .frame(width: max(2, geo.size.width * normalizedPeak))
                }
            }
            .frame(height: 6)

            HStack {
                Text(peakDb <= -119 ? "−∞ dB" : String(format: "%.1f dB", peakDb))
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
                : String(format: "Peak %.1f decibels, %.1f LUFS", peakDb, lufsShort)
        )
    }
}
