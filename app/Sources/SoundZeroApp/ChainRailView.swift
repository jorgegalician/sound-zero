import SwiftUI

/// Center column of the signal-flow workspace: horizontal ordered AU/VST3 plug-in rails,
/// plug-in search popover, and save-preset sheet.
struct ChainRailView: View {
    @Bindable var store: SoundZeroStore
    @Binding var pluginPickerOutputId: String?
    @Binding var pluginSearchQuery: String

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("SIGNAL CHAINS")
                .font(.caption.weight(.semibold))
                .foregroundStyle(.secondary)

            ForEach(store.state?.outputs ?? []) { output in
                GroupBox {
                    VStack(alignment: .leading, spacing: 10) {
                        HStack {
                            Text(output.name)
                                .font(.callout.weight(.medium))
                            Text("Ch \(output.channels + 1)/\(output.channels + 2)")
                                .font(.system(.caption, design: .monospaced))
                                .foregroundStyle(.secondary)
                            Spacer()
                            Button {
                                pluginSearchQuery = ""
                                store.searchPlugins(filter: "")
                                pluginPickerOutputId = output.id
                            } label: {
                                Label("Add Plug-in", systemImage: "plus")
                            }
                            .buttonStyle(.bordered)
                            .controlSize(.small)
                        }

                        if output.chain.isEmpty {
                            Text("Unprocessed pass-through")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                                .padding(.vertical, 6)
                        } else {
                            ScrollView(.horizontal, showsIndicators: false) {
                                HStack(spacing: 8) {
                                    ForEach(Array(output.chain.enumerated()), id: \.offset) {
                                        idx, slot in
                                        pluginPill(
                                            outputId: output.id,
                                            index: idx,
                                            slot: slot,
                                            total: output.chain.count
                                        )
                                        if idx < output.chain.count - 1 {
                                            Image(systemName: "arrow.right")
                                                .font(.caption2)
                                                .foregroundStyle(.tertiary)
                                        }
                                    }
                                }
                                .padding(.vertical, 2)
                            }
                        }
                    }
                    .padding(4)
                }
            }
        }
    }

    private func pluginPill(
        outputId: String, index: Int, slot: PluginSlotModel, total: Int
    ) -> some View {
        let isBypassed = slot.status == "Bypassed"
        let isBlocked = slot.status == "BlockedBySafeMode"
        return HStack(spacing: 6) {
            Button {
                store.togglePluginBypass(outputId: outputId, index: index)
            } label: {
                Image(systemName: isBypassed ? "circle" : "circle.fill")
                    .font(.caption2)
                    .foregroundStyle(isBlocked ? .red : (isBypassed ? .orange : .green))
            }
            .buttonStyle(.plain)
            .help(isBypassed ? "Enable slot" : "Bypass slot")

            Button {
                store.openPluginEditor(outputId: outputId, index: index)
            } label: {
                VStack(alignment: .leading, spacing: 1) {
                    Text(slot.display_name)
                        .font(.callout.weight(.medium))
                    Text(slot.format == "AudioUnit" ? "AU" : "VST3")
                        .font(.system(.caption2, design: .monospaced))
                        .foregroundStyle(.secondary)
                }
            }
            .buttonStyle(.plain)
            .help("Open plug-in editor window")

            if index > 0 {
                Button {
                    store.movePlugin(outputId: outputId, from: index, to: index - 1)
                } label: {
                    Image(systemName: "chevron.left").font(.caption2)
                }
                .buttonStyle(.plain)
            }
            if index + 1 < total {
                Button {
                    store.movePlugin(outputId: outputId, from: index, to: index + 1)
                } label: {
                    Image(systemName: "chevron.right").font(.caption2)
                }
                .buttonStyle(.plain)
            }

            Button {
                store.removePlugin(outputId: outputId, index: index)
            } label: {
                Image(systemName: "xmark").font(.caption2).foregroundStyle(.secondary)
            }
            .buttonStyle(.plain)
            .help("Remove plug-in")
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
        .background(
            .quaternary.opacity(isBypassed ? 0.35 : 0.65),
            in: RoundedRectangle(cornerRadius: 8)
        )
    }
}

struct PluginBrowserPopover: View {
    @Bindable var store: SoundZeroStore
    @Binding var query: String
    @Binding var outputId: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Add AU / VST3 Plug-in")
                .font(.headline)
            TextField("Search (e.g. Pro-Q 4, EQuilibrium)…", text: $query)
                .textFieldStyle(.roundedBorder)
                .onChange(of: query) { _, q in
                    store.searchPlugins(filter: q)
                }
            List(store.pluginCatalog.prefix(60)) { item in
                Button {
                    if let oid = outputId {
                        store.addPlugin(outputId: oid, item: item)
                    }
                    outputId = nil
                } label: {
                    HStack {
                        VStack(alignment: .leading) {
                            Text(item.name).font(.callout)
                            Text(item.vendor).font(.caption).foregroundStyle(.secondary)
                        }
                        Spacer()
                        Text(item.format == "AudioUnit" ? "AU" : "VST3")
                            .font(.system(.caption2, design: .monospaced))
                            .padding(.horizontal, 6)
                            .padding(.vertical, 2)
                            .background(.quaternary, in: Capsule())
                    }
                }
                .buttonStyle(.plain)
            }
            .frame(width: 340, height: 280)
        }
        .padding(14)
    }
}

struct SavePresetSheet: View {
    @Bindable var store: SoundZeroStore
    @Binding var isPresented: Bool
    @State private var presetName = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Save Chain Preset")
                .font(.headline)
            TextField("Preset name (e.g. Studio Monitors)", text: $presetName)
                .textFieldStyle(.roundedBorder)
            HStack {
                Spacer()
                Button("Cancel") { isPresented = false }
                Button("Save") {
                    let trimmed = presetName.trimmingCharacters(in: .whitespacesAndNewlines)
                    if !trimmed.isEmpty {
                        store.savePreset(name: trimmed, outputId: "primary")
                    }
                    isPresented = false
                }
                .buttonStyle(.borderedProminent)
            }
        }
        .padding(18)
        .frame(width: 320)
    }
}
