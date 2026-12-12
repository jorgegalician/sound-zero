# Checking audio continuity

Install the app and driver together from the same package. Save playback work before installing because Core Audio restarts. The standard gate builds and checks the package without installing it or changing the default output.

## Reading the counters

Use `szctl status --json` for read-only telemetry. The human-readable status gives the headline counters. Session counts reset on device reopen. The session ID, recovery count and totals span reopens within the current process. The last 32 recovery messages are available in status and diagnostics.

- Compare requested and applied safety. The native block is already included. At 48 kHz and 512 wireless frames the initial offset is 1536 frames, or 32 ms before plug-ins. At 64 wired frames the steady range is 80–96 frames. The transport's own latency is separate.
- A negative ring margin means the source had not finished writing. The missing-frame count also includes holes and overwritten data. Startup misses are counted separately during the first second and excluded from tuning.
- The active-playback margin histogram uses bin 0 for negative margins, bin 1 for zero, then 1, 2–3, 4–7 and successive powers of two in frames. The last bin includes 8192 and above.
- Check output timestamp gaps, processor overloads, callback duration above one block, and completion after the output host timestamp separately. A healthy source queue cannot compensate for a physical callback that misses its deadline. Timing measurements are indicators and do not prove acoustic continuity.
- Clock retries count cached anchors used during publication contention. Clock resets count driver timeline transitions, including initial synchronization. Inspect changes around a glitch.
- A muted source may take a short time to identify on reconnect. An unavailable secondary pair shows Suspended. A plug-in render fault keeps dry audio and reports the affected slot. Reload the instance to retry it.

## Hardware comparison

Use the same headset, sample rate, workload and conservative listening level throughout. Compare direct Bluetooth, Sound Zero bypass, an empty graph and the normal chain. Repeat on the wired interface. Include short CPU bursts, idle/resume, reconnect, profile and rate changes, and app-volume edits. Capture read-only status around each audible event. Compare measured output or loopback recordings when available. A system-input peak alone cannot establish continuity at the speakers.

For a passive check run `tools/verify/test_soak_live.py --passive --minutes 30` while playing audio through the active graph. Without `--passive` the script plays a quiet test tone. It rejects missing continuity telemetry, changes of session, invalid blocks, late renders, overloads, stalled callbacks and recovery events. The test expects an active, unbypassed engine. Deliberate route changes belong in a separate run.

Treat new missing frames, unexplained discontinuities, unexpected gain, and incorrect output routing as failures. Keep measured wired transport latency separate from plug-in delay and recovery excursions. The wireless floor is a conservative starting point pending hardware comparison.
