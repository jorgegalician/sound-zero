import AppKit
import CoreText
import Foundation
import SwiftUI

/// Deterministic offscreen native SwiftUI snapshot renderer for all 8 reference screens
/// plus edge-case screens (`long-names`, `constrained-height`).
/// Invoked strictly by `tools/verify/gate/test_ui_visual.sh` (never shipped in `Sound Zero.app`).
@MainActor
enum VisualHarness {
    struct CaptureSpec {
        let name: String
        let store: SoundZeroStore
        let ui: PanelState
        let maxBodyHeight: CGFloat
        var isSettings = false
    }

    static func registerBundledFonts(root: URL) {
        let fontsDir = root.appendingPathComponent("app/Resources/Fonts")
        for file in ["Michroma-Regular.ttf", "SchibstedGrotesk-Variable.ttf"] {
            let url = fontsDir.appendingPathComponent(file) as CFURL
            CTFontManagerRegisterFontsForURL(url, .process, nil)
        }
    }

    static func firefaceDevice() -> DeviceModel {
        DeviceModel(
            uid: "fireface-ucx-ii",
            name: "Fireface UCX II",
            output_channels: 8,
            input_channels: 8,
            output_pair_names: ["Out 1/2", "Out 3/4", "Out 5/6", "Out 7/8"],
            input_pair_names: ["In 1/2", "In 3/4", "In 5/6", "In 7/8"],
            nominal_sample_rate: 48_000,
            is_default_output: true,
            is_built_in: false,
            transport: "usb",
            headphones: false,
            has_volume: false
        )
    }

    static func speakersDevice() -> DeviceModel {
        DeviceModel(
            uid: "macbook-speakers",
            name: "MacBook Speakers",
            output_channels: 2,
            input_channels: 0,
            output_pair_names: ["Out 1/2"],
            input_pair_names: [],
            nominal_sample_rate: 48_000,
            is_default_output: false,
            is_built_in: true,
            transport: "builtin",
            headphones: false,
            has_volume: true
        )
    }

    static func microphone(_ uid: String, _ name: String, transport: String) -> DeviceModel {
        DeviceModel(
            uid: uid, name: name, output_channels: 0, input_channels: 1, output_pair_names: [],
            input_pair_names: [], nominal_sample_rate: 48_000, is_default_output: false,
            is_built_in: transport == "builtin", transport: transport, headphones: false, has_volume: false
        )
    }

    /// Speakers play while two microphones of other devices are added (D58).
    static func microphonesStore() -> SoundZeroStore {
        var state = baseState(deviceUid: "macbook-speakers", singleOutput: true)
        func mic(_ id: String, _ uid: String, _ name: String) -> InputNodeModel {
            InputNodeModel(
                id: id, name: name, kind: .hardware(channels: 0),
                chain: id == "in-air" ? [slot("au:gate", "Noise Gate", "AudioUnit")] : [],
                bypassed: false, device: InputDeviceModel(uid: uid, name: name)
            )
        }
        state = AppStateModel(
            schema_version: 1, consent: "Granted", selected_device_uid: "macbook-speakers",
            fallback_device_uid: nil, sample_rate: 48_000, buffer_frames: 64, global_bypass: false,
            inputs: state.inputs + [
                mic("in-air", "airpods:input", "AirPods Pro"),
                mic("in-mic", "macbook-mic", "MacBook Pro Microphone"),
            ],
            outputs: state.outputs, presets: state.presets, blocked_plugin_ids: [],
            learned_safety_offsets: nil, app_volumes: nil, favorite_apps: nil
        )
        return makeStore(
            state: state, activeUid: "macbook-speakers", deviceVolume: 0.68, deviceMuted: false,
            moreDevices: [
                microphone("airpods:input", "AirPods Pro", transport: "bluetooth"),
                microphone("macbook-mic", "MacBook Pro Microphone", transport: "builtin"),
                microphone("webcam", "Studio Webcam", transport: "usb"),
            ],
            micStatus: ["in-air": .idle, "in-mic": .live]
        )
    }

    static func sampleApps() -> [AppLevelModel] {
        [
            AppLevelModel(
                id: "com.apple.Music",
                name: "Music",
                bundle_path: "/System/Applications/Music.app",
                peak_left_dbfs: -10.5,
                peak_right_dbfs: -13.5,
                volume: 0.82,
                muted: false,
                playing: true,
                favorite: true
            ),
            AppLevelModel(
                id: "com.apple.Safari",
                name: "Safari",
                bundle_path: "/Applications/Safari.app",
                peak_left_dbfs: -28.0,
                peak_right_dbfs: -31.0,
                volume: 0.40,
                muted: true,
                playing: true,
                favorite: false
            ),
        ]
    }

    static func sampleMeters() -> [MeterModel] {
        [
            MeterModel(id: "primary", peak_dbfs: -8.0, peak_left_dbfs: -8.0, peak_right_dbfs: -11.0),
            MeterModel(id: "out-phones", peak_dbfs: -8.0, peak_left_dbfs: -8.0, peak_right_dbfs: -11.0),
            MeterModel(id: "out-analyzer", peak_dbfs: -10.5, peak_left_dbfs: -10.5, peak_right_dbfs: -13.5),
            MeterModel(id: "in-mic", peak_dbfs: -16.5, peak_left_dbfs: -16.5, peak_right_dbfs: -19.5),
            MeterModel(id: "in-synth", peak_dbfs: -12.8, peak_left_dbfs: -12.8, peak_right_dbfs: -15.8),
            MeterModel(id: "system", peak_dbfs: -10.5, peak_left_dbfs: -10.5, peak_right_dbfs: -13.5),
        ]
    }

    static func sampleHealth() -> HealthModel {
        var h = HealthModel()
        h.sampleRate = 48_000
        h.bufferFrames = 64
        h.safetyFrames = 88
        h.pluginFrames = 0
        h.lateCallbacks = 0
        h.driverHolding = true
        h.isWireless = false
        return h
    }

    static func slot(
        _ id: String, _ name: String, _ fmt: String, status: String = "Healthy", nickname: String? = nil
    ) -> PluginSlotModel {
        PluginSlotModel(
            plugin_id: id, display_name: name, format: fmt, status: status, bundle_path: nil,
            state_b64: nil, nickname: nickname)
    }

    static func baseState(deviceUid: String = "fireface-ucx-ii", singleOutput: Bool = false) -> AppStateModel {
        let eq = slot("au:eq", "Room EQ", "AudioUnit")
        let lim = slot("vst3:lim", "FabFilter Pro-L 2", "Vst3", nickname: "Limiter")
        let crossfeed = slot("au:xf", "Crossfeed", "AudioUnit")
        let comp = slot("au:comp", "Compressor", "AudioUnit")
        let chorus = slot("vst3:chorus", "Chorus", "Vst3")

        let inputs: [InputNodeModel] = singleOutput
            ? [InputNodeModel(id: "system", name: "System", kind: .system, chain: [], bypassed: false)]
            : [
                InputNodeModel(id: "system", name: "System", kind: .system, chain: [], bypassed: false),
                InputNodeModel(id: "in-mic", name: "Mic", kind: .hardware(channels: 0), chain: [comp], bypassed: false),
                InputNodeModel(id: "in-synth", name: "Synth", kind: .hardware(channels: 2), chain: [chorus], bypassed: false),
            ]

        let mainOut = OutputNodeModel(
            id: "primary",
            name: "Main",
            channels: 0,
            is_primary: true,
            bypassed: false,
            sources: singleOutput ? ["system"] : ["system", "in-synth"],
            source_gains: singleOutput ? nil : ["in-synth": .db(-6)],
            chain: [eq, lim],
            mirror_primary: false,
            monitor_mode: .stereo
        )
        let phonesOut = OutputNodeModel(
            id: "out-phones",
            name: "Phones",
            channels: 2,
            is_primary: false,
            bypassed: false,
            sources: ["system", "in-mic", "in-synth"],
            source_gains: ["in-mic": .db(-9)],
            chain: [crossfeed],
            mirror_primary: true,
            monitor_mode: .stereo
        )
        let analyzerOut = OutputNodeModel(
            id: "out-analyzer",
            name: "Analyzer",
            channels: 4,
            is_primary: false,
            bypassed: false,
            sources: ["system"],
            source_gains: nil,
            chain: [],
            mirror_primary: false,
            monitor_mode: .stereo
        )

        return AppStateModel(
            schema_version: 1,
            consent: "Granted",
            selected_device_uid: deviceUid,
            fallback_device_uid: nil,
            sample_rate: 48_000,
            buffer_frames: 64,
            global_bypass: false,
            inputs: inputs,
            outputs: singleOutput ? [mainOut] : [mainOut, phonesOut, analyzerOut],
            presets: [
                ChainPresetModel(name: "Nearfield", slots: [eq, lim]),
                ChainPresetModel(name: "Reference", slots: [lim]),
            ],
            blocked_plugin_ids: ["vst3:tape"],
            learned_safety_offsets: nil,
            app_volumes: ["com.apple.Music": 820, "com.apple.Safari": 400],
            favorite_apps: ["com.apple.Music"],
            disarmed_inputs: singleOutput ? nil : [0]
        )
    }

    static func makeStore(
        state: AppStateModel,
        activeUid: String = "fireface-ucx-ii",
        deviceVolume: Float? = nil,
        deviceMuted: Bool? = nil,
        selectedPreset: String? = "Nearfield",
        moreDevices: [DeviceModel] = [],
        micStatus: [String: MicStatusModel] = [:]
    ) -> SoundZeroStore {
        SoundZeroStore(
            fixtureState: state,
            devices: [firefaceDevice(), speakersDevice()] + moreDevices,
            activeDeviceUid: activeUid,
            deviceVolume: deviceVolume,
            deviceMuted: deviceMuted,
            health: sampleHealth(),
            apps: sampleApps(),
            meters: sampleMeters(),
            driverInstalled: true,
            lastError: nil,
            selectedPreset: selectedPreset,
            slotLatency: [SlotLatencyModel(owner_id: "primary", slot_index: 1, frames: 240)],
            micStatus: micStatus
        )
    }

    static func specs() -> [CaptureSpec] {
        let rackUi = PanelState()
        rackUi.view = .rack
        rackUi.openNodeId = "out-phones"
        rackUi.appsExpanded = true

        let matrixUi = PanelState()
        matrixUi.view = .matrix
        matrixUi.selectedOutputId = "primary"
        matrixUi.selectedSourceId = "in-synth"

        let mainUi = PanelState()
        mainUi.view = .rack
        mainUi.openNodeId = "primary"
        mainUi.appsExpanded = true

        let speakersUi = PanelState()
        speakersUi.view = .rack
        speakersUi.openNodeId = nil
        speakersUi.appsExpanded = true

        let pickerUi = PanelState()
        pickerUi.view = .rack
        pickerUi.openNodeId = "out-phones"
        pickerUi.appsExpanded = true
        pickerUi.presetPickerOpen = true

        let presetsUi = PanelState()
        presetsUi.managingPresets = true
        let presetsState = AppStateModel(
            schema_version: 1,
            consent: "Granted",
            selected_device_uid: "fireface-ucx-ii",
            fallback_device_uid: nil,
            sample_rate: 48_000,
            buffer_frames: 64,
            global_bypass: false,
            inputs: baseState().inputs,
            outputs: baseState().outputs.enumerated().map { idx, out in
                idx == 0 ? OutputNodeModel(
                    id: out.id, name: out.name, channels: out.channels, is_primary: true,
                    bypassed: false, sources: out.sources, source_gains: out.source_gains,
                    chain: [slot("vst3:lim", "Limiter", "Vst3")],
                    mirror_primary: false, monitor_mode: .stereo
                ) : out
            },
            presets: baseState().presets,
            blocked_plugin_ids: ["vst3:tape"],
            learned_safety_offsets: nil,
            app_volumes: nil,
            favorite_apps: nil,
            device_presets: [
                "fireface-ucx-ii": DeviceAssignmentModel(preset: .saved("Nearfield"), device_name: "Fireface UCX II"),
                "macbook-speakers": DeviceAssignmentModel(preset: .standard, device_name: "MacBook Speakers"),
            ]
        )

        let settingsUi = PanelState()
        settingsUi.appVersion = "1.0.0"

        let longState = AppStateModel(
            schema_version: 1,
            consent: "Granted",
            selected_device_uid: "fireface-ucx-ii",
            fallback_device_uid: nil,
            sample_rate: 48_000,
            buffer_frames: 64,
            global_bypass: false,
            inputs: [
                InputNodeModel(id: "system", name: "System", kind: .system, chain: [], bypassed: false),
                InputNodeModel(id: "in-1", name: "Condenser Vocal Mic Preamp A", kind: .hardware(channels: 0), chain: [slot("au:1", "Ultra-Wide Dynamic Multiband Compressor", "AudioUnit")], bypassed: false),
                InputNodeModel(id: "in-2", name: "Modular Analog Synthesizer Bus", kind: .hardware(channels: 2), chain: [], bypassed: false),
                InputNodeModel(id: "in-3", name: "Turntable Phono Stage Stereo", kind: .hardware(channels: 4), chain: [], bypassed: false),
                InputNodeModel(id: "in-4", name: "External Drum Machine Return", kind: .hardware(channels: 6), chain: [], bypassed: false),
            ],
            outputs: [
                OutputNodeModel(id: "primary", name: "Main", channels: 0, is_primary: true, bypassed: false, sources: ["system", "in-1", "in-2"], source_gains: ["in-1": .db(-12), "in-2": .muted], chain: [slot("au:1", "Mastering Parametric Equalizer Pro", "AudioUnit")], mirror_primary: false, monitor_mode: .mono),
                OutputNodeModel(id: "out-2", name: "Studio Reference Headphones", channels: 2, is_primary: false, bypassed: false, sources: ["system"], source_gains: nil, chain: [], mirror_primary: true, monitor_mode: .stereo),
                OutputNodeModel(id: "out-3", name: "Spectrum Loudness Analyzer", channels: 4, is_primary: false, bypassed: false, sources: ["system"], source_gains: nil, chain: [], mirror_primary: false, monitor_mode: .side),
                OutputNodeModel(id: "out-4", name: "Alternate Nearfield Monitors", channels: 6, is_primary: false, bypassed: false, sources: ["system"], source_gains: nil, chain: [], mirror_primary: false, monitor_mode: .stereo),
            ],
            presets: [ChainPresetModel(name: "Late Night Mastering Room Correction Calibration", slots: [])],
            blocked_plugin_ids: [],
            learned_safety_offsets: nil,
            app_volumes: nil,
            favorite_apps: nil
        )
        let inputUi = PanelState()
        inputUi.openNodeId = "in-synth"
        inputUi.appsExpanded = false

        let micUi = PanelState()
        micUi.openNodeId = "in-air"
        micUi.appsExpanded = false

        let longUi = PanelState()
        longUi.view = .matrix
        longUi.selectedOutputId = "primary"
        longUi.selectedSourceId = "in-1"

        let shortUi = PanelState()
        shortUi.view = .rack
        shortUi.openNodeId = "primary"
        shortUi.appsExpanded = true

        return [
            CaptureSpec(name: "rack", store: makeStore(state: baseState()), ui: rackUi, maxBodyHeight: .infinity),
            CaptureSpec(name: "matrix", store: makeStore(state: baseState()), ui: matrixUi, maxBodyHeight: .infinity),
            CaptureSpec(name: "input", store: makeStore(state: baseState()), ui: inputUi, maxBodyHeight: .infinity),
            CaptureSpec(name: "microphones", store: microphonesStore(), ui: micUi, maxBodyHeight: .infinity),
            CaptureSpec(name: "main", store: makeStore(state: baseState()), ui: mainUi, maxBodyHeight: .infinity),
            CaptureSpec(name: "speakers", store: makeStore(state: baseState(deviceUid: "macbook-speakers", singleOutput: true), activeUid: "macbook-speakers", deviceVolume: 0.68, deviceMuted: false), ui: speakersUi, maxBodyHeight: .infinity),
            CaptureSpec(name: "picker", store: makeStore(state: baseState()), ui: pickerUi, maxBodyHeight: .infinity),
            CaptureSpec(name: "presets", store: makeStore(state: presetsState, selectedPreset: "Reference"), ui: presetsUi, maxBodyHeight: .infinity),
            CaptureSpec(name: "settings", store: makeStore(state: baseState()), ui: settingsUi, maxBodyHeight: .infinity, isSettings: true),
            CaptureSpec(name: "long-names", store: makeStore(state: longState, selectedPreset: "Late Night Mastering Room Correction Calibration"), ui: longUi, maxBodyHeight: .infinity),
            CaptureSpec(name: "constrained-height", store: makeStore(state: baseState()), ui: shortUi, maxBodyHeight: 280),
        ]
    }

    static func render(_ spec: CaptureSpec, to outputURL: URL) throws {
        let rootView = Group {
            if spec.isSettings {
                SettingsSection(store: spec.store, ui: spec.ui)
            } else {
                PopoverView(store: spec.store, ui: spec.ui, maxBodyHeight: spec.maxBodyHeight)
            }
        }
            .padding(8)
            .background(Color(hex: 0x0B0B0B))
            .environment(\.colorScheme, .dark)

        let hosting = NSHostingView(rootView: rootView)
        hosting.appearance = NSAppearance(named: .darkAqua)
        let size = hosting.fittingSize
        let width = ceil(max(size.width, 636))
        let height = ceil(max(size.height, 120))
        hosting.frame = NSRect(x: 0, y: 0, width: width, height: height)

        let win = NSWindow(
            contentRect: hosting.frame,
            styleMask: [.borderless],
            backing: .buffered,
            defer: false
        )
        win.appearance = NSAppearance(named: .darkAqua)
        win.colorSpace = .sRGB
        win.backgroundColor = NSColor(hex: 0x0B0B0B)
        win.contentView = hosting
        hosting.layoutSubtreeIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.05))
        hosting.layoutSubtreeIfNeeded()

        guard let rep = hosting.bitmapImageRepForCachingDisplay(in: hosting.bounds) else {
            throw NSError(domain: "VisualHarness", code: 1, userInfo: [NSLocalizedDescriptionKey: "Cannot allocate bitmap rep for \(spec.name)"])
        }
        hosting.cacheDisplay(in: hosting.bounds, to: rep)
        guard let png = rep.representation(using: .png, properties: [:]) else {
            throw NSError(domain: "VisualHarness", code: 2, userInfo: [NSLocalizedDescriptionKey: "Cannot encode PNG for \(spec.name)"])
        }
        try png.write(to: outputURL)
        win.close()
    }
}

@main
struct VisualSnapshotsMain {
    @MainActor
    static func main() {
        let args = CommandLine.arguments
        guard args.count >= 3 else {
            fputs("Usage: SoundZeroVisualSnapshots <repo-root> <out-dir>\n", stderr)
            exit(2)
        }
        let root = URL(fileURLWithPath: args[1])
        let outDir = URL(fileURLWithPath: args[2])

        let app = NSApplication.shared
        app.setActivationPolicy(.prohibited)

        do {
            try FileManager.default.createDirectory(at: outDir, withIntermediateDirectories: true)
            let major = ProcessInfo.processInfo.operatingSystemVersion.majorVersion
            // The captures are drawn at the origin of the primary screen, `screens.first`.
            // `NSScreen.main` is the focused screen, so it changes as the user clicks between displays.
            let scale = Int(NSScreen.screens.first?.backingScaleFactor ?? 1)
            try "macos\(major)-\(scale)x".write(
                to: outDir.appendingPathComponent("environment.txt"), atomically: true, encoding: .utf8
            )
            VisualHarness.registerBundledFonts(root: root)
            for spec in VisualHarness.specs() {
                let dst = outDir.appendingPathComponent("\(spec.name).png")
                try VisualHarness.render(spec, to: dst)
                print("Rendered \(spec.name) -> \(dst.path)")
            }
        } catch {
            fputs("Visual snapshot render failed: \(error)\n", stderr)
            exit(1)
        }
    }
}
