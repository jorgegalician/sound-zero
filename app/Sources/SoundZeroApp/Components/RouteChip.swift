import SwiftUI

/// One connection in a Rack drawer: white with its gain while connected, an outline otherwise.
struct RouteChip: View {
    let name: String
    /// `nil` = not connected.
    let gain: RouteGainModel?
    let accessibilityId: String
    let onToggle: () -> Void

    var body: some View {
        Button(action: onToggle) {
            HStack(spacing: 4) {
                steady(name, widest: name, .leading)
                steady(gain?.displayText ?? "", widest: RouteGainModel.db(-60).displayText, .trailing)
            }
        }
        .buttonStyle(ChipButtonStyle(selected: gain != nil))
        .accessibilityLabel(gain.map { "\(name) \($0.displayText)" } ?? name)
        .accessibilityAddTraits(gain != nil ? .isSelected : [])
        .accessibilityIdentifier(accessibilityId)
    }

    /// Text as wide as `widest` in the selected weight, so connecting never moves the next chip.
    private func steady(_ text: String, widest: String, _ alignment: Alignment) -> some View {
        Text(widest)
            .fontWeight(.semibold)
            .hidden()
            .overlay(alignment: alignment) { Text(text).fixedSize() }
    }
}
