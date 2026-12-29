# Sound Zero — Specification

Status: **v1 baseline locked (2026-12-08)**

## 1. Product summary

**Sound Zero** routes your Mac's system audio and hardware audio inputs through AU and VST3 plug-in chains to your primary and secondary outputs on an audio interface, with `<= 2.0 ms` added latency at a 64-frame buffer (96-frame initial safety offset, 80-frame floor) and zero resampling on the main path.

**Driver performance target.** Match the resilience of direct RME Babyface playback and recording in Ableton Live. Aim for zero additional dropouts under the same workload while keeping the I4 latency and clock guarantees. Study RME's published engineering notes and measure both paths on the same hardware. The [RME Babyface benchmark](AUDIO-CONTINUITY.md#rme-babyface-benchmark) defines how to evaluate progress. Hardware parity remains unverified.

## 2. Non-negotiable invariants

Every invariant is enforced by at least one automated check (type system, static check, test, formal model, or deterministic simulation). A change that weakens an invariant is rejected.

| ID | Invariant | Automated enforcement |
|---|---|---|
| **I1** | **The Mac never stays silent.** On clean quit, the virtual device hides and system output restores immediately. On crash, `kill -9`, or hang, the driver hides itself within 2 s so macOS falls back to a real output. | TLA+ model (`formal/tla/DriverLifecycle.tla`) + deterministic simulation (`sz-sim`) + `kill -9` integration harness. |
| **I2** | **The audio thread never waits or allocates.** No locks, no heap allocation, no file/network I/O, no logging, no ObjC/Swift calls on the real-time thread. | `#![no_std]` with no `alloc` on `sz-protocol` & `sz-dsp`, strict RT boundary lint, debug/test global allocation trap in `sz-engine`. |
| **I3** | **The HAL driver stays tiny and cannot crash `coreaudiod`.** Every value read from shared memory is bounds-checked and clamped before use. | Two-sided C/Rust ABI parity test (`crates/sz-protocol/tests/c_abi_parity.rs`), Z3 clamping proofs, driver C tests with NaN/garbage injection, shared-block fuzz harness in the gate (`driver/tests/fuzz_shared_block.c`, ASan + UBSan; long runs via `tools/fuzz-driver.sh`), 1,800-line driver ceiling (D11, D14, D30, D56). Kani proofs that the Rust decoding of the same block (`SanitizedAppState::decode_untrusted`) is total and clamped for every bit pattern. |
| **I4** | **Zero resampling on the main path.** Only a microphone of another device is resampled (D58). The virtual output follows the physical interface's hardware clock; added latency stays `<= 2.0 ms` at 64 frames / 48 kHz on USB/Thunderbolt interfaces. | Clock-model property tests, Z3 latency proof over steady-state wired safety offsets and inductive `[floor, ceiling]` bounds (Proof 4, D38), `LatencyBreakdown` test. Steady wired transport latency is the safety offset, including the hardware buffer. Main also includes active plug-in latency. Recovery can temporarily exceed the 2 ms steady target, up to 7.4 ms in total at 64 frames / 48 kHz. [Hardware loopback probe](benchmarks/RME-BENCH.md) measures the digital return independently. |
| **I5** | **Nothing touches system sound output before explicit user consent.** | Pure state machine initial state (`Unclaimed`), first-run integration test. |
| **I6** | **Single writer for state; every persisted state migrates cleanly.** One control thread mutates state via a pure reducer; schemas are versioned and golden-tested. | `sz-model` purity (`#![forbid(unsafe_code)]`, no IO/threads), `insta` snapshot + migration tests. |
| **I7** | **Isolate plug-in failures and recover after a fatal fault.** Scan VST3 out of process. Bypass invalid render blocks per slot. Native rendering runs in process and a fatal signal can terminate the app. I1 restores hardware playback and the sentinel identifies the faulting render on relaunch. | Crash-plugin fault injection in `sz-sim` and host integration tests. |
| **I8** | **The driver accepts only our signed app.** Code-requirement check on Mach attach. | Code-requirement check in `driver_security.c` (`SecCodeCheckValidity` on the audit token). Live reject test `tools/verify/live/test_i8_reject_live.sh` (needs the installed driver, no root): malformed, linker-signed and foreign-identifier attaches must be REFUSED. *Known gap (D17): with ad-hoc signing the requirement is identifier-only, so a binary ad-hoc signed as `com.soundzero.app` passes I8 (the test reports it); a certificate-pinned requirement must refuse it, and the test then fails if it does not.* |
| **I9** | **No open network ports.** Local IPC and native macOS Shortcuts (`AppIntents`) only. The one outgoing connection is the update check and download (D48). | Boundary lint (Sparkle in one file, no other network API) + entitlement check. |

## 3. Feature scope (v1)

### In scope for v1

| Area | Feature | Notes |
|---|---|---|
| **Audio path** | Low-latency virtual output (`Sound Zero`) with clock-following HAL driver and lock-free SPSC shared-memory ring buffer | Single-clock architecture; `<= 2.0 ms` at 64 frames. |
| **Audio path** | Crash-safe hide-within-2s & instant clean-quit output restoration | Invariant I1. |
| **Audio path** | Output device selection by UID, fallback when disconnected, first to the previous device and then to any connected output (D44), automatic return when it reconnects, a chosen Bluetooth headset keeps playing in mono while its microphone is in use and its microphone becomes the Mac's input (D50, or the Sound Zero input once a microphone is added, D58) unless **Keep headphones in high quality** is on (D53), immediate retry when reselecting an inactive output, sample-rate following (8–192 kHz), buffer-size selection, safety learned per device, rate and native buffer (D20) | Single hardware clock domain (one interface). |
| **Audio path** | Taking an AirPod out pauses playback and putting it back resumes it, as macOS does without Sound Zero (D59) | Follows **Automatic Ear Detection** in the AirPods settings. Tests in `controller/ears/tests.rs`. |
| **Audio path** | Idle pause, sleep/wake recovery, `coreaudiod` restart recovery | Verified via `sz-sim` fault schedules before hardware tests. |
| **Inputs** | **System Audio** (via virtual output) + up to four **inputs**: pairs of the active interface (e.g. Babyface mic/line) or the microphone of any other connected device (AirPods, MacBook, webcam, D58) | Each hardware input has an on/off microphone icon that no preset changes (D51), an optional plug-in chain and a monitor mode, and routes to any configured output and to the Sound Zero input device. |
| **Inputs** | **Sound Zero input device**: other apps record the armed hardware inputs from it, processed, on the same channel numbers unless changed (D56) | 16 channels, never System audio. While a microphone of another device is added, it is the Mac's input (D58). |
| **Outputs** | **Primary output pair** + **Secondary output pair(s)** on the same interface (e.g. analyzer on outs 5/6, or secondary monitors on 3/4) | Each output has an optional plug-in chain (or raw unprocessed pass-through), independent bypass, per-connection attenuation (`-60..=0 dB` + `Mute`, D21), and per-output stereo audition monitoring (`Stereo`, `Mono`, `Left`, `Right`, `Side`, D22). No two outputs may claim overlapping channels (enforced by types). |
| **Outputs** | **Device volume & mute** slider and mute button (workspace primary output + menu bar) and **macOS volume/mute keys** (via the driver's volume and mute controls, D11, D30), driving the output device's own `VolumeScalar` and `Mute` | Only for consumer outputs with their own controls (Bluetooth/AirPods, built-in, AirPlay, HDMI/DisplayPort, <= 2 channels). Audio interfaces show a disabled slider and mute button and inert volume/mute keys: level stays on the hardware. Never a digital gain. |
| **Plug-ins** | **AU** (native macOS AudioToolbox/AVFoundation) + **VST3** (MIT Steinberg VST3 SDK 3.8+) hosting | Out-of-process scanning, native `NSView` editor windows, stereo and mono slot layouts (a mono-only VST3 gets the mono sum, D36), crash blocklist, HAL IOProc workgroup propagation. Favourites, a name and a delay reading per slot (D55). Zero JUCE dependency. |
| **Apps** | **Per-app volume** and **mute** for apps playing through Sound Zero, with per-app level meters and favourites (D14, D18, D28) | Attenuate-only gain applied by the driver per HAL client; keyed by bundle id. Mute silences the app and keeps its volume for unmute. **Add app…** searches standard Applications folders so users can favourite an app and set its volume before playback. The list shows favourites plus apps that emitted audio in the last 10 s (`sz_model::app_list`), never the Mac's own alert sounds (D46). |
| **Presets & Shortcuts** | Named presets capturing output device, inputs, outputs, routing matrix, buffer size, global bypass, and plug-in chains (save, recall, duplicate, modified indicator, legacy chain migration, protected `Default`, D29), optionally loaded when audio moves to a device (D52) + **macOS Shortcuts** (`AppIntents`, D54) | Actions: preset, bypass, Main volume and mute, input on/off, output device, app volume and mute. |
| **Monitoring** | Global bypass, per-output bypass, per-output stereo audition modes (`Stereo`, `Mono`, `Left`, `Right`, `Side`, D22), peak (with hold) level metering, LUFS-S on request (`szctl status --json`, `sz-engine-cli`, D40), dropout counter, diagnostics export | Clean, accurate metering and non-clipping stereo auditioning; no built-in EQ/Gain plugins or multi-band crossovers required. |
| **Updates** | **Check for Updates…** in Settings, and optional scheduled checks that Sparkle offers on the second launch. The feed and the package must carry our EdDSA signature. An update replaces the app and the driver together, asks for an administrator password and restarts Core Audio (D48) | Never installs without asking. |
| **UI** | Native macOS 15+ SwiftUI menu-bar panel in Mono · Red (`Rack + Matrix` views, inline row drawers, in-place Manage presets, D12/D23) with a Settings window (D57) + `AppIntents` Shortcuts | VoiceOver accessibility with stable identifiers, keyboard navigation, Reduce Motion support. English-only in v1. |

### Explicitly out of scope for v1

- Multi-device outputs with a second resampled clock
- Per-app plug-in chains and per-app routing (per-app volume moved into v1 by D14)
- System audio in the Sound Zero input device (D56)
- Built-in Gain / parametric EQ plug-ins and multi-band listen-mode crossovers (the five flat stereo audition modes — Stereo, Mono, Left, Right, Side — moved into v1 by D22)
- Spanish localization (English-only in v1; strings still centralized for clean future addition)
- Intel Macs and macOS versions older than 15
- Instruments / MIDI-only plug-ins (audio effects only)

## 4. Identifiers

| Resource | Value |
|---|---|
| Bundle ID prefix | `com.soundzero.*` |
| Mach service | `com.soundzero.driver` |
| Virtual device name | `Sound Zero` |
| HAL driver bundle | `SoundZero.driver` |
| App data directory | `~/Library/Application Support/SoundZero` |
