# Sound Zero — Specification

Status: **v1 baseline locked (2026-12-08)**

## 1. Product summary

**Sound Zero** routes your Mac's system audio and hardware audio inputs through AU and VST3 plug-in chains to your primary and secondary outputs on an audio interface, with ~1.5 ms added latency at a 64-frame buffer and zero resampling on the main path.

It is a clean-slate rewrite of `zero-hijack` (`/Users/jgc/zero-hijack` remains untouched as the reference implementation and daily driver until Sound Zero replaces it), built from commit 1 around a 7-layer deterministic verification architecture and a native macOS SwiftUI overhaul.

## 2. Non-negotiable invariants

Every invariant is enforced by at least one automated check (type system, static check, test, formal model, or deterministic simulation). A change that weakens an invariant is rejected.

| ID | Invariant | Automated enforcement |
|---|---|---|
| **I1** | **The Mac never stays silent.** On clean quit, the virtual device hides and system output restores immediately. On crash, `kill -9`, or hang, the driver hides itself within 2 s so macOS falls back to a real output. | TLA+ model (`formal/tla/DriverLifecycle.tla`) + deterministic simulation (`sz-sim`) + `kill -9` integration harness. |
| **I2** | **The audio thread never waits or allocates.** No locks, no heap allocation, no file/network I/O, no logging, no ObjC/Swift calls on the real-time thread. | `#![no_std]` with no `alloc` on `sz-protocol` & `sz-dsp`, strict RT boundary lint, debug/test global allocation trap in `sz-engine`. |
| **I3** | **The HAL driver stays tiny and cannot crash `coreaudiod`.** Every value read from shared memory is bounds-checked and clamped before use. | C ABI parity checks, Kani/Z3 clamping proofs, libFuzzer harness on shared-memory decoding, 1,200-line driver ceiling. |
| **I4** | **Zero resampling on the main path.** The virtual output follows the physical interface's hardware clock; added latency stays `<= 2.0 ms` at 64 frames / 48 kHz on USB/Thunderbolt interfaces. | Clock-model property tests, Z3 wraparound/latency proofs, hardware loopback latency probe. |
| **I5** | **Nothing touches system sound output before explicit user consent.** | Pure state machine initial state (`Unclaimed`), first-run integration test. |
| **I6** | **Single writer for state; every persisted state migrates cleanly.** One control thread mutates state via a pure reducer; schemas are versioned and golden-tested. | `sz-model` purity (`#![forbid(unsafe_code)]`, no IO/threads), `insta` snapshot + migration tests. |
| **I7** | **A misbehaving plug-in never takes down audio.** Out-of-process scanning, crash-blocklist safe mode, per-slot fault isolation. | Crash-plugin fault injection in `sz-sim` and host integration tests. |
| **I8** | **The driver accepts only our signed app.** Code-requirement check on Mach attach. | Reject-unauthorized-client attach test. |
| **I9** | **No open network ports.** Local IPC and native macOS Shortcuts (`AppIntents`) only. | Boundary lint + entitlement check. |

## 3. Feature scope (v1)

### In scope for v1

| Area | Feature | Notes |
|---|---|---|
| **Audio path** | Low-latency virtual output (`Sound Zero`) with clock-following HAL driver and lock-free SPSC shared-memory ring buffer | Same single-clock architecture as `zero-hijack`; ~1.5 ms at 64 frames. |
| **Audio path** | Crash-safe hide-within-2s & instant clean-quit output restoration | Invariant I1. |
| **Audio path** | Output device selection by UID, fallback when disconnected, sample-rate following (8–192 kHz), buffer-size selection, per-device learned safety offset | Single hardware clock domain (one interface). |
| **Audio path** | Idle pause, sleep/wake recovery, `coreaudiod` restart recovery | Verified via `sz-sim` fault schedules before hardware tests. |
| **Inputs** | **System Audio** (via virtual output) + **Hardware inputs** on the active interface (e.g. Babyface mic/line pairs or mono channels) | Each input can carry an optional plug-in chain and route to any configured output. |
| **Outputs** | **Primary output pair** + **Secondary output pair(s)** on the same interface (e.g. analyzer on outs 5/6, or secondary monitors on 3/4) | Each output has an optional plug-in chain (or raw unprocessed pass-through) and independent bypass. No two outputs may claim overlapping channels (enforced by types). |
| **Plug-ins** | **AU** (native macOS AudioToolbox/AVFoundation) + **VST3** (MIT Steinberg VST3 SDK 3.8+) hosting | Out-of-process scanning, native `NSView` editor windows, stereo / dual-mono / mono slot layouts, crash blocklist, audio workgroup forwarding. Zero JUCE dependency. |
| **Presets & Shortcuts** | Named chain presets (save, recall, duplicate, modified indicator) + **macOS Shortcuts** (`AppIntents`) | Load preset, toggle global bypass, toggle output bypass. |
| **Monitoring** | Global bypass, per-output bypass, peak (with hold) & LUFS-S level metering, dropout counter, diagnostics export | Clean, accurate metering; no built-in EQ/Gain plugins required. |
| **UI** | Native macOS 15+ SwiftUI overhaul: menu-bar first + compact horizontal signal-flow workspace (`Inputs -> Chains -> Outputs`), adaptive Light & Dark mode | Apple HIG materials, VoiceOver accessibility, Reduce Motion support. English-only in v1. |

### Explicitly out of scope for v1

- Multi-device outputs with a second resampled clock
- Per-app volume, per-app mute, and per-app plug-in chains
- Virtual microphone output (`Sound Zero Mic`)
- Built-in Gain / parametric EQ plug-ins and listen-mode crossovers (mono/L/R/side/bands)
- Spanish localization (English-only in v1; strings still centralized for clean future addition)
- Intel Macs and macOS versions older than 15
- Instruments / MIDI-only plug-ins (audio effects only)

## 4. Side-by-side coexistence with `zero-hijack`

Sound Zero installs cleanly alongside `/Users/jgc/zero-hijack` with distinct identifiers:

| Resource | `zero-hijack` (existing) | `sound-zero` (new) |
|---|---|---|
| Bundle ID prefix | `com.zerohijack.*` | `com.soundzero.*` |
| Mach service | `com.zerohijack.driver` | `com.soundzero.driver` |
| Virtual device name | `Zero Hijack` | `Sound Zero` |
| HAL driver bundle | `ZeroHijack.driver` | `SoundZero.driver` |
| App data directory | `~/Library/Application Support/ZeroHijack` | `~/Library/Application Support/SoundZero` |
