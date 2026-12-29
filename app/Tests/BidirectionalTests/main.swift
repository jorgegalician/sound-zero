import Foundation
import CSoundZeroFFI

/// Bidirectional Native Swift UI Store <-> `szctl` CLI integration test.
/// Runs with isolated `SZ_DATA_DIR` and `SZ_CONTROL_SOCK` (Unclaimed consent, Invariant I5:
/// zero changes to macOS system audio or the user's daily settings).
@MainActor
enum BidirectionalSuite {
    static var failures = 0

    static func check(_ cond: Bool, _ msg: String, line: Int = #line) {
        if !cond {
            failures += 1
            fputs("FAIL line \(line): \(msg)\n", stderr)
        }
    }

    static func runSzctl(bin: String, sock: String, _ args: [String]) -> (Int32, String, String) {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: bin)
        p.arguments = ["--socket", sock] + args
        let outPipe = Pipe()
        let errPipe = Pipe()
        p.standardOutput = outPipe
        p.standardError = errPipe
        do {
            try p.run()
            // Pump the Main-thread FFI tick while szctl waits on control.sock!
            let deadline = Date().addingTimeInterval(5.0)
            while p.isRunning && Date() < deadline {
                SoundZeroStore.shared.tick()
                RunLoop.main.run(until: Date().addingTimeInterval(0.015))
            }
            if p.isRunning { p.terminate() }
            p.waitUntilExit()
        } catch {
            return (-1, "", "spawn error: \(error)")
        }
        let out = String(data: outPipe.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8) ?? ""
        let err = String(data: errPipe.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8) ?? ""
        return (p.terminationStatus, out, err)
    }

    static func runJson(bin: String, sock: String, _ args: [String]) -> [String: Any]? {
        let (rc, out, err) = runSzctl(bin: bin, sock: sock, ["--json"] + args)
        check(rc == 0, "szctl \(args.joined(separator: " ")) exited \(rc): \(err) \(out)")
        guard let data = out.data(using: .utf8),
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            check(false, "szctl did not return JSON object: \(out)")
            return nil
        }
        return obj
    }

    static func runJsonArray(bin: String, sock: String, _ args: [String]) -> [[String: Any]]? {
        let (rc, out, err) = runSzctl(bin: bin, sock: sock, ["--json"] + args)
        check(rc == 0, "szctl \(args.joined(separator: " ")) exited \(rc): \(err) \(out)")
        guard let data = out.data(using: .utf8),
              let arr = try? JSONSerialization.jsonObject(with: data) as? [[String: Any]] else {
            check(false, "szctl did not return JSON array: \(out)")
            return nil
        }
        return arr
    }

    static func run(szctlBin: String, sock: String, catalog: [InstalledApp]) {
        let store = SoundZeroStore.shared
        store.tick()
        check(store.state != nil, "isolated store loaded initial state")
        check(!store.isConsentGranted, "isolated fixture stays Unclaimed (I5)")
        check(sz_app_new() == nil, "duplicate sz_app_new() returns nil while control.sock.lock is held (D27)")

        // --- Direction 1: Native Swift UI Store -> szctl CLI readback ---
        let synthId = store.addHardwareInput(id: "in-synth", leftChannel: 2, name: "Synth")
        check(synthId == "in-synth", "UI added hardware input in-synth")
        check(store.addSecondaryOutput(id: "out-phones", leftChannel: 2, name: "Phones"), "UI added secondary output")
        store.setOutputMirror(outputId: "out-phones", mirror: false)
        store.setOutputSource(outputId: "out-phones", inputId: "in-synth", enabled: true)
        store.setRouteGain(outputId: "out-phones", inputId: "in-synth", gain: .db(-6))
        store.setOutputMonitorMode(outputId: "primary", mode: .side)
        store.setGlobalBypass(true)
        check(store.savePreset(name: "Nearfield"), "UI saved Nearfield preset")
        let matches = InstalledApp.matches(catalog, query: "  COM.apple.music ", excluding: store.apps)
        check(matches.map(\.id) == ["com.apple.Music"], "duplicate roots produce one Music candidate")
        guard let music = matches.first else { return }
        store.setAppFavorite(appId: music.id, favorite: true)
        check(store.apps.contains { $0.id == music.id && $0.favorite && !$0.playing },
              "a newly starred app appears without an audio session")
        check(InstalledApp.matches(catalog, query: music.name, excluding: store.apps).isEmpty,
              "an already visible app is excluded from search")
        store.setAppVolume(appId: music.id, volume: 0.5)
        check(store.apps.first { $0.id == music.id }?.volume == 0.5, "silent app volume is editable")
        store.setAppMuted(appId: "com.apple.Music", muted: true)
        store.setBufferFrames(128)

        if let caps = runJson(bin: szctlBin, sock: sock, ["capabilities"]) {
            check((caps["control_protocol_version"] as? Int) == 2, "capabilities reports control protocol v2")
        }
        if let cli = runJson(bin: szctlBin, sock: sock, ["diagnostics"]),
           let data = store.exportDiagnosticsJson()?.data(using: .utf8),
           let ui = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
           let timeline = ui["audio_timeline"] as? NSDictionary {
            check((timeline["events"] as? [Any])?.isEmpty == true, "unclaimed app has no audio events")
            check(timeline == cli["audio_timeline"] as? NSDictionary, "Settings and szctl export the same timeline")
        } else {
            check(false, "diagnostic exports include the audio timeline")
        }
        if let stateResp = runJson(bin: szctlBin, sock: sock, ["state"]),
           let st = stateResp["state"] as? [String: Any] {
            check((st["global_bypass"] as? Bool) == true, "CLI observes UI global bypass")
            check((st["buffer_frames"] as? Int) == 128, "CLI observes UI buffer frames 128")
            let favs = st["favorite_apps"] as? [String] ?? []
            check(favs.contains("com.apple.Music"), "CLI observes UI favorite app")
            check((st["muted_apps"] as? [String]) == ["com.apple.Music"], "CLI observes UI muted app")
            let vols = st["app_volumes"] as? [String: Int] ?? [:]
            check(vols["com.apple.Music"] == 500, "muting keeps the app's volume for unmute")
            let outs = st["outputs"] as? [[String: Any]] ?? []
            check(outs.count == 2, "CLI observes Main + Phones")
            check((outs.first?["monitor_mode"] as? String) == "side", "CLI observes UI Main Side monitor")
        }
        if let routes = runJsonArray(bin: szctlBin, sock: sock, ["routes"]) {
            let match = routes.first {
                ($0["output_id"] as? String) == "out-phones" && ($0["input_id"] as? String) == "in-synth"
            }
            check((match?["status"] as? String) == "attenuated", "CLI observes UI -6 dB attenuated route")
            check((match?["gain_db"] as? Int) == -6, "CLI observes exact -6 dB route gain")
        }

        // --- Direction 2: szctl CLI -> Native Swift UI Store ---
        _ = runJson(bin: szctlBin, sock: sock, ["route", "gain", "out-phones", "in-synth", "mute"])
        store.tick()
        let phonesAfterMute = store.state?.outputs.first(where: { $0.id == "out-phones" })
        check(phonesAfterMute?.routeGain(for: "in-synth") == .muted, "UI observes CLI route mute")

        _ = runJson(bin: szctlBin, sock: sock, ["output", "mirror", "out-phones", "on"])
        store.tick()
        check(store.state?.outputs.first(where: { $0.id == "out-phones" })?.mirrorsPrimary == true,
              "UI observes CLI Mirror main enabled")

        // Locked route rejected by CLI without mutating UI state.
        let (lockedRc, _, _) = runSzctl(bin: szctlBin, sock: sock, ["--json", "route", "gain", "out-phones", "system", "-3"])
        check(lockedRc == 1, "CLI rejects locked mirrored route with exit code 1")

        _ = runJson(bin: szctlBin, sock: sock, ["output", "mirror", "out-phones", "off"])
        store.tick()
        check(store.state?.outputs.first(where: { $0.id == "out-phones" })?.routeGain(for: "in-synth") == .muted,
              "Unmirroring restores preserved muted gain in UI")

        _ = runJson(bin: szctlBin, sock: sock, ["output", "monitor", "primary", "mono"])
        _ = runJson(bin: szctlBin, sock: sock, ["bypass", "off"])
        _ = runJson(bin: szctlBin, sock: sock, ["preset", "duplicate", "Nearfield", "Nearfield copy"])
        _ = runJson(bin: szctlBin, sock: sock, ["preset", "default"])
        store.tick()
        check(store.state?.outputs.first(where: { $0.is_primary })?.activeMonitorMode == .mono,
              "UI observes CLI Mono monitor mode")
        check(store.globalBypass == false, "UI observes CLI global bypass off")
        check(store.state?.presets.contains(where: { $0.name == "Nearfield copy" }) == true,
              "UI observes CLI duplicated preset")
        check(store.state?.outputs.first(where: { $0.is_primary })?.chain.isEmpty == true,
              "UI observes CLI Default empty Main chain")

        // Verify full-config preset recall via CLI restores full routing, monitor, bypass, and buffer,
        // and syncs the UI's active preset without falsely flagging changes.
        _ = runJson(bin: szctlBin, sock: sock, ["preset", "load", "Nearfield"])
        store.tick()
        check(store.state?.outputs.first(where: { $0.is_primary })?.activeMonitorMode == .side,
              "CLI loading full-config Nearfield restores saved Side monitor mode in UI")
        check(store.globalBypass == true, "CLI loading full-config Nearfield restores global bypass")
        check(store.state?.outputs.first(where: { $0.id == "out-phones" })?.routeGain(for: "in-synth") == .db(-6),
              "CLI loading full-config Nearfield restores -6 dB route gain")
        check(store.state?.buffer_frames == 64,
              "CLI loading full-config Nearfield restores saved 64-frame buffer")
        check(store.currentPreset == "Nearfield" && !store.presetHasChanges,
              "UI recognizes externally loaded full-config preset as active and clean")
        // Restore expected final monitor mode & bypass for downstream assertions in test_ui_cli_bidirectional.sh.
        _ = runJson(bin: szctlBin, sock: sock, ["output", "monitor", "primary", "mono"])
        _ = runJson(bin: szctlBin, sock: sock, ["bypass", "off"])
        store.tick()

        // Input arm (D51) and send (D56), slot names and favorites (D55), device presets (D52) and headphone
        // quality (D53): set on one side, read on the other.
        check(store.setInputArmed(inputId: "in-synth", armed: false), "UI disarms an input")
        store.setInputSendChannels(inputId: "in-synth", leftChannel: 6)
        store.setGain(.inputDevice, inputId: "in-synth", gain: .db(-6))
        store.setPluginFavorite("au:room", favorite: true)
        if let st = runJson(bin: szctlBin, sock: sock, ["state"])?["state"] as? [String: Any] {
            check((st["disarmed_inputs"] as? [Any])?.count == 1, "CLI observes the disarmed input")
            let synth = (st["inputs"] as? [[String: Any]])?.first { $0["id"] as? String == "in-synth" }
            let send = synth?["send"] as? [String: Any]
            check(send?["channels"] as? Int == 6 && (send?["gain"] as? [String: Int]) == ["db": -6],
                  "CLI observes the input's send")
            check(st["favorite_plugins"] as? [String] == ["au:room"], "CLI observes the favorite plug-in")
        }
        check(!store.setInputArmed(inputId: "system", armed: false), "System cannot be disarmed")

        // A microphone of another device (D58): added in the UI, off the outputs, seen by the CLI.
        let mic = InputDeviceModel(uid: "no-such-mic", name: "Desk Mic")
        check(store.addHardwareInput(id: "in-desk", leftChannel: 0, name: "Desk", device: mic) == "in-desk",
              "UI adds a microphone of another device")
        check(store.state?.outputs.allSatisfy { !$0.sources.contains("in-desk") } == true,
              "a separate microphone is not heard until asked")
        if let st = runJson(bin: szctlBin, sock: sock, ["state"])?["state"] as? [String: Any] {
            let desk = (st["inputs"] as? [[String: Any]])?.first { $0["id"] as? String == "in-desk" }
            check((desk?["device"] as? [String: Any])?["uid"] as? String == "no-such-mic", "CLI observes its device")
        }
        _ = runJson(bin: szctlBin, sock: sock, ["input", "arm", "in-desk", "off"])
        store.tick()
        check(store.hardwareInputs.first { $0.id == "in-desk" }.map(store.isInputArmed) == false,
              "UI observes CLI disarm of that microphone")
        let choice = InputChoice(device: nil, left: 4, title: "In 5/6", inputName: "In 5/6")
        check(store.setInputDevice(inputId: "in-desk", to: choice), "UI moves it to the playing interface")
        check(store.hardwareInputs.first { $0.id == "in-desk" }?.device == nil, "and it follows that one")
        store.removeInput(id: "in-desk")
        _ = runJson(bin: szctlBin, sock: sock, ["input", "arm", "in-synth", "on"])
        _ = runJson(bin: szctlBin, sock: sock, ["input", "send", "in-synth", "off"])
        _ = runJson(bin: szctlBin, sock: sock, ["input", "monitor", "in-synth", "left"])
        store.tick()
        check(store.hardwareInputs.allSatisfy(store.isInputArmed), "UI observes CLI arm")
        let synth = store.hardwareInputs.first { $0.id == "in-synth" }
        check(synth.map { $0.activeSend.gain == nil && $0.activeMonitorMode == .left } == true,
              "UI observes CLI send and monitor")

        _ = runJson(bin: szctlBin, sock: sock, ["headphones-hq", "on"])
        store.tick()
        check(store.state?.keep_headphones_hq == true, "UI observes CLI headphone quality")
        _ = runJson(bin: szctlBin, sock: sock, ["headphones-hq", "off"])
        if let device = store.outputDevices.first {
            _ = runJson(bin: szctlBin, sock: sock, ["device-preset", device.uid, "Nearfield"])
            store.tick()
            check(store.state?.device_presets?[device.uid]
                == DeviceAssignmentModel(preset: .saved("Nearfield"), device_name: device.name),
                "UI decodes the preset that the CLI gave a device")
            let (rc, _, _) = runSzctl(bin: szctlBin, sock: sock, ["device-preset", device.uid, "No such preset"])
            check(rc == 1, "CLI rejects an unknown preset for a device")
            store.setDevicePreset(uid: device.uid, name: device.name, preset: .standard)
            check(store.state?.device_presets?[device.uid]?.preset == .standard, "UI gives a device Default")
            store.setDevicePreset(uid: device.uid, name: device.name, preset: nil)
            check(store.state?.device_presets?[device.uid] == nil, "UI clears a device's preset")
        }
        let (reservedRc, _, _) = runSzctl(bin: szctlBin, sock: sock, ["preset", "save", "Before device change"])
        check(reservedRc == 1, "the automatic preset's name is reserved")
        store.tick()

        // Verify wait --field succeeds immediately on matching state.
        let (waitRc, _, waitErr) = runSzctl(bin: szctlBin, sock: sock, ["--json", "wait", "--field", "state.global_bypass", "--equals", "false", "--timeout-ms", "1500"])
        check(waitRc == 0, "szctl wait --field matched: \(waitErr)")

        // Clean up and verify persistence file was written in isolated data dir.
        store.persistLiveState()
        store.shutdown()
        if let relaunched = sz_app_new() {
            sz_app_free(relaunched)
        } else {
            check(false, "sz_app_new() succeeds after previous instance cleanly shuts down (D27)")
        }
    }
}

@main
struct BidirectionalMain {
    @MainActor
    static func main() async {
        let args = CommandLine.arguments
        guard args.count >= 3 else {
            fputs("Usage: SoundZeroBidirectionalTest <szctl-bin> <socket-path>\n", stderr)
            exit(2)
        }
        let system = URL(fileURLWithPath: "/System/Applications")
        let catalog = await InstalledApp.discover(in: [system, system])
        BidirectionalSuite.run(szctlBin: args[1], sock: args[2], catalog: catalog)
        if BidirectionalSuite.failures > 0 {
            fputs("Bidirectional UI <-> CLI test failed with \(BidirectionalSuite.failures) failure(s).\n", stderr)
            exit(1)
        }
        print("Bidirectional native Swift UI <-> szctl CLI test passed.")
    }
}
