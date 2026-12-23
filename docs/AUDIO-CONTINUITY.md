# Checking audio continuity

Install the app and driver together from the same package. Save playback work before installing because Core Audio restarts. The standard gate builds and checks the package without installing it or changing the default output.

## Mark a crackle without recording audio

Run `python3 tools/verify/live/mark_crackle.py --out ~/Desktop/SZ-incidents` before
a session. Press Return each time you hear something. Alternatively send
`kill -USR1 PID` using the printed PID from another terminal or a shortcut.
Wait for the save message before stopping with Ctrl-C. The default window
is 20 seconds before the mark and five seconds after it. Set `--before` and
`--after` to adjust. A mark records when the input arrived, including human
reaction time. Reports are local, created with mode 0600 and contain no audio,
project data, plugin names, paths, device IDs or process list.

The recorder queries status roughly once per second, refreshes the 128-event
history every five seconds and reads it again around each mark. It keeps recent
samples in memory. An unavailable service, evictions, long queries and gaps
between snapshots limit coverage. `load_1m` gives coarse machine load, not a
per-callback CPU measurement. The incident timeline requires build 35 or newer.
Packaged builds made with the updated build script report their build number
and source revision in diagnostics and capabilities. A dirty suffix means
local edits were present. Preserve the signed executable when exact identity matters.

## If you hear a crackle in Live

1. Note the local time to the nearest second. Finish the take, then open Sound Zero → Settings → **Export JSON…** as soon as possible, before quitting Sound Zero. The equivalent terminal command is `szctl diagnostics > ~/Desktop/sound-zero-diagnostics.json`.
2. Share the JSON, the time and time zone, Live's input and output device names, sample rate and buffer size. Say whether the glitch repeats at the same spot in the recorded clip when you play it through the interface directly. No project or recording is needed.
3. If practical, compare the same passage with the same rate and buffer through Sound Zero in global bypass, then directly through the interface. Bypass still goes through Sound Zero's virtual device. Direct output skips that handoff.

Monitoring starts automatically. The timeline contains timing and counters only. The full report includes device names and IDs, routing, plug-in and preset names and app preferences. Review it before sharing. The exporter omits opaque plug-in state and bundle paths.

### Reading `audio_timeline.events`

The last 128 records survive hardware reopens in the same process. `unix_us` estimates callback entry time in microseconds since the Unix epoch. Use `session_id` and `callback` for ordering. Continuous similar faults are sampled at most once per 250 ms, with changes in stream, safety, ring epoch, clock or overload counts also recorded. `dropped` counts records lost to a full producer queue and `evicted` counts older records displaced from history.

- `valid_start` and `write_end` delimit the observed ring interval. `writer_advance_frames` is the change in write end since the previous hardware read in a continuous epoch. Zero means no newly committed frames. Null means no comparable previous read. `entry_interval_us` is the elapsed time between hardware callback entries.
- `preroll_frames` identifies the prefix before the first observed valid write after a stopped stream. It remains in the raw missing counters. A new gap in the first second is still a fault even when tuning is suspended.
- A negative `margin_frames` with missing frames indicates a short write at read time. A nonnegative margin with missing frames suggests a hole, overwrite or reset. Check `read_invalidated`, `ring_epoch`, `settling` and the virtual writer's `writer_frames` against the hardware callback's `frames`.
- `output_gap_frames` is the signed jump from the expected hardware sample. `slack_us` is the time left at the end of rendering. A negative value means the callback finished after its target. Add `render_us` to estimate the time available on entry. `render_overrun` means rendering took longer than a block.
- Compare changes in `virtual_overloads` and `hardware_overloads`. Core Audio reports these asynchronously. A null virtual count means the listener was unavailable. Clean counters cannot rule out a glitch already present in the samples received from Live.
- Safety reductions are deferred until the virtual stream has been stopped for a second. A DAW can keep it open even while the transport is paused. A measured shortfall can still increase the offset during playback, and the extra latency can last until the stream stops. A shortfall too long for the tuning range is a paused producer. It appears here and in the missing counters but never changes the offset (D38).

## Reading the counters

Use `szctl status --json` for read-only telemetry. The human-readable status gives the headline counters. Session counts reset on device reopen. The session ID, recovery count and totals span reopens within the current process. The last 32 recovery messages are available in status and diagnostics. `lufs_short` is `null` until loudness has been measured for three seconds. A status request starts the measurement and keeps it running for ten seconds, so ask again within that time (D40).

- Compare requested and applied safety. The native block is already included. At 48 kHz and 512 wireless frames the initial offset is 1536 frames, or 32 ms before plug-ins. At 64 wired frames the steady range is 80–96 frames. The transport's own latency is separate.
- A negative ring margin means the source had not finished writing. The missing-frame count also includes holes and overwritten data. Startup misses are counted separately during the first second and excluded from tuning.
- The active-playback margin histogram uses bin 0 for negative margins, bin 1 for zero, then 1, 2–3, 4–7 and successive powers of two in frames. The last bin includes 8192 and above.
- Check output timestamp gaps, processor overloads, callback duration above one block, and completion after the output host timestamp separately. A healthy source queue cannot compensate for a physical callback that misses its deadline. Timing measurements are indicators and do not prove acoustic continuity.
- Clock retries count cached anchors used during publication contention. Clock resets count driver timeline transitions, including initial synchronization. Inspect changes around a glitch.
- A muted source may take a short time to identify on reconnect. An unavailable secondary pair shows Suspended. A plug-in render fault keeps dry audio and reports the affected slot. Reload the instance to retry it.

## RME Babyface benchmark

See the [automated loopback procedure](benchmarks/RME-BENCH.md) and [hardware investigation](benchmarks/RME-RESULTS.md). Use the direct RME driver as the reference for Sound Zero's resilience. [RME's engineering notes](https://forum.rme-audio.de/viewtopic.php?id=43698) describe delays during CPU spikes at playback start and changes to safety offsets. Use those scenarios to design independent tests of Sound Zero's extra handoff between the virtual device and the hardware callback.

1. On the same Mac and Babyface, replay a fixed Live project with an armed, monitored input. Start at 48 kHz and 64 frames. Record the macOS, Live, RME driver and Sound Zero versions, the actual buffer sizes, RME safety setting, routing and plug-ins.
2. Compare equal-duration runs of direct RME output and Sound Zero in global bypass feeding the same RME outputs. Keep the input, project and hardware settings fixed. Repeat with the usual Sound Zero chain and report its processing cost separately.
3. Exercise repeated playback starts, recording under CPU load and sustained playback. Test device restarts and rate changes separately. Capture the same reference signal through [TotalMix Loopback](https://rme-audio.de/downloads/bface_pro_fs_e.pdf#page=67) on a spare pair with return monitoring off. Save Sound Zero diagnostics for each run.
4. Align the captures and compare dropout counts, missing or repeated frames, recovery time and added latency. Include the first second even though the tuner excludes startup misses. The target is zero extra discontinuities and at most 2 ms of steady added transport latency at 48 kHz and 64 frames. Report recovery excursions separately.

Keep the captures and settings with each result. Turn reproducible timing failures into deterministic regression tests. A clean simulation alone cannot establish hardware parity.

## Hardware comparison

Use the same headset, sample rate, workload and conservative listening level throughout. Compare direct Bluetooth, Sound Zero bypass, an empty graph and the normal chain. Repeat on the wired interface. Include short CPU bursts, idle/resume, reconnect, profile and rate changes, and app-volume edits. Capture read-only status around each audible event. Compare measured output or loopback recordings when available. A system-input peak alone cannot establish continuity at the speakers.

For a passive check run `tools/verify/live/test_soak_live.py --passive --minutes 30` while playing audio through the active graph. Without `--passive` the script plays a quiet test tone. It rejects missing continuity telemetry, changes of session, invalid blocks, late renders, overloads, stalled callbacks and recovery events. The test expects an active, unbypassed engine. Deliberate route changes belong in a separate run.

Treat new missing frames, unexplained discontinuities, unexpected gain, and incorrect output routing as failures. Keep measured wired transport latency separate from plug-in delay and recovery excursions. The wireless floor is a conservative starting point pending hardware comparison.
