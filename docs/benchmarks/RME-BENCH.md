# Babyface continuity and latency bench

Run on an idle production Mac with permission to change routing. Stop recording first.
The hardware test is **never part of the gate**. The gate runs the detector on known
synthetic errors without opening an audio device.

## What the tests measure

- `direct` and `virtual` use the same deterministic Core Audio producer. A sends
  to the Babyface directly. B uses Sound Zero global bypass, C the empty Main chain,
  D the normal chain. These runs measure transport independently of Live.
- `tone` checks Live's own 440 Hz Audio Settings test tone on ADAT 8. Use the same
  input, sample rate, buffer, level and CPU simulator setting in every arm.
  A sine wave alone cannot distinguish delay from phase, or an exact whole-cycle slip.
- `live` injects the probe into ADAT 5 for Live to monitor to ADAT 7/8.
  Only use this with the isolated input submix described below. An unlocked run
  provides no latency evidence. Check channel assignments in the Live mixer first.
- These tests cover digital return to the computer. Guitar pickups, analog converters,
  room sound and DAW recording placement are outside that measurement.

## Isolation and preparation

1. Save a TotalMix snapshot and record the original selected submix, channel enables,
   loopback switches, Live device settings and Sound Zero state. Leave clock and
   safety settings fixed. Confirm 48 kHz and no external optical use. Mute speakers,
   lower headphones and disable input monitoring of return channels.
2. Use spare ADAT 7/8 (channels 11/12). Only the matching software playback may
   feed the submix at unity. Disable all physical inputs, FX returns, other sends,
   EQ, dynamics, crossfeed and hardware output mirroring on that pair. Enable
   TotalMix Loopback there. Keep the loopback input out of all routes. For
   `live` only, repeat on ADAT 5/6 (9/10), enable mono 9 in Live and monitor
   9 **only** to the analysis path. Never send that track to 9/10.
   The probe cannot read TotalMix's mixer state. Do not opt in if isolation
   or exclusive synthetic audio is uncertain.
3. Quit the daily app cleanly. In a private disposable copy of its state use
   only System → Main 1/2, an active Main chain, no other chains and one
   empty mirror of Main on 11/12. This intentionally changes the mirror in the
   copy. Keep other system playback paused during correlation. Launch a signed,
   driver-compatible app with this copy. The harness requires an explicit control
   socket in that same private directory under /private/tmp. For example, with
   the prepared state in `$D/state.json` and a compatible app at `$APP`:

```sh
export SZ_CONTROL_SOCK="$D/control.sock"
open -n --env SZ_DATA_DIR="$D" --env SZ_CONTROL_SOCK="$SZ_CONTROL_SOCK" "$APP"
szctl capabilities
szctl status
clang -std=gnu11 -O2 -Wall -Wextra -Werror tools/verify/live/rme_source.c \
  -framework CoreAudio -framework CoreFoundation -o "$D/meter"
bench() { python3 -B tools/verify/live/rme_bench.py "$D/meter" --isolated-adat7 "$@"; }
bench --frames 64 --seconds 10 > "$D/first.jsonl"
bench --frames 64 32 128 256 --seconds 10 --repeat 3 \
  --load idle spikes load80 > "$D/matrix.jsonl"
python3 tools/verify/live/rme_results.py "$D/matrix.jsonl"
bench --frames 64 --hardware 32 --seconds 10 --repeat 3 \
  --load idle spikes load80 > "$D/split.jsonl"
```

The producer requests the specified buffer per process. The optional hardware
override changes only Sound Zero's request. A always uses the source size.
Report a split-size run separately from equal-buffer comparisons. `idle` means
no added CPU work. `load80` spends 80% of each period in the synthetic producer.
`spikes` targets 90% for roughly 10 ms per half second. Maximum capture is
120 seconds per run. Each repeat creates and stops the IOProcs. The signal ends
before the producer stops so that in-flight buffers can drain. For an uninterrupted
output-only soak use `caffeinate -i "$D/meter" virtual 64 1803` alongside the
passive marker. This does not capture or verify the waveform.

For Live, select Babyface input and direct output first, enable stereo 11/12
and use Audio Settings at 64 frames, 48 kHz, 440 Hz, −54 dB, CPU 80%.
Check sound reaches ADAT 8. Switch only Live's output to Sound Zero for B/C/D,
recheck its remembered buffer and turn the tone back on if necessary.

```sh
bench --live tone --modes A --frames 64 --seconds 30 > "$D/live-A.jsonl"
# After switching Live to Sound Zero
bench --live tone --modes BCD --frames 64 --seconds 30 > "$D/live-BCD.jsonl"
```

The optional `python3 tools/verify/live/rme_live_set.py "$D/Direct.als" --direct`
creates a disposable copy from Live 12 Suite's factory empty set. Omit
`--direct` and use a different destination for the virtual path. This
experimental template did not yield a verified monitored return on the
test machine. Never assume that Live honored the XML routing. Inspect the
track, monitoring mode and channel selectors before using it.

For monitored runs disable the tone. Use a disposable empty set, input 9,
monitor In, Main to 11/12 for A and 1/2 for B/C/D. Use `--live live` in
both commands. Verify the routing and lock before arming synthetic recording.
Keep real projects and microphones closed. Test instrument activity, transport
start/stop, recording, competing playback and idle/resume as separate labeled
runs. Extra audio on the measurement channel invalidates exact comparison.
Stop on any unexpected output. The harness restores the copied chain and buffer
on ordinary exit. Quit the test app, unset the socket, restore TotalMix and Live
settings, and reopen the daily app. Never copy the test state back.

## Interpreting a run

The JSONL includes source and receiver timing, before/after health and a
time-filtered, numeric incident timeline. `valid` means a usable run, **not**
a clean one. Check actual block sizes, restarts, load, safety changes and lost
events. The test process reads only the selected isolated return into memory.
No sample data is saved.

The left channel carries a fixed-seed bipolar sequence at about −66 dBFS.
For each 256-frame window, match at least 192 signs, search around the previous
delay, and count shifts toward later or earlier samples as possible repeats or skips.
An independent fixed-alignment check includes both edges. A one-sample slip can
cause many polarity mismatches. Poor lock, non-unity effects or phase-changing
plug-ins can invalidate interpretation. Inspect level, polarity, silence,
unlocked windows and drift together. Never equate mismatch count to dropout count.
For the right-channel sine, count runs of eight near-zero samples and failures of
the sampled sine recurrence above 1e-5. This threshold assumes the stated level.

For each matched sample use actual receive callback entry minus actual producer
entry plus the difference in within-block positions. Convert monotonic host ticks
at 48 kHz. Compare medians and tails under matching conditions and subtract A's
median from each path in frames, then divide by 48 for milliseconds. This includes
dispatch jitter and both ends of digital loopback. Do not add a driver-reported
offset a second time. Reject uncorrelated, restarted, wrong-size or incomplete runs.
Count interruptions during intentional transitions separately from steady playback.

## Engineering references

[RME's DriverKit 4.31 notes](https://forum.rme-audio.de/viewtopic.php?id=43698)
describe CPU peaks delaying OS communication at project and playback startup.
This motivates measuring starts separately and avoiding redundant configuration
requests. The notes do not specify a proprietary scheduling algorithm.
The [Babyface manual](https://rme-audio.de/downloads/bface_pro_fs_e.pdf#page=67)
describes the loopback tap. Its [latency discussion](https://rme-audio.de/downloads/bface_pro_fs_e.pdf#page=81)
explains why DAW compensation complicates measurement. See also
[Live monitoring](https://help.ableton.com/hc/en-us/articles/360006569179-Monitoring-in-Ableton-Live-FAQ).
Sound Zero runs its DSP synchronously in the device callback. Apple's
[Audio Workgroups guidance](https://developer.apple.com/documentation/audiotoolbox/adding-parallel-real-time-threads-to-audio-workgroups)
applies to additional cooperating real-time threads. We have no such worker to join.
