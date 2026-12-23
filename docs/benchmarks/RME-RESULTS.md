# Babyface investigation, 14 December 2026

All times are local CET. This is a reproducible failure of the virtual-to-hardware
handoff under a synthetic workload. The cause of the original guitar-session
crackle remains unconfirmed. No private project or recording was analyzed.

## Machine and build identity

- MacBook Pro Mac16,7, M4 Pro, 14 CPU cores, 48 GiB, macOS 15.7.9 (24G830).
- Babyface Pro USB with 14 inputs and outputs, firmware 206. Internal clock,
  48 kHz, optical input No Lock, SPDIF output, Record EQ off, safety Short.
  Core Audio safety 24 frames in and out, device latency 11 in and 17 out,
  stream latency zero. TotalMix FX 1.97. Only isolated optical loopbacks used.
- Fireface USB Settings displays 3.33. The attached USB service was
  `de_rme_audio_dkusb`, activated DriverKit extension `de.rme-audio.dkusb`
  1.0.44/1, HAL RMEUsbAsp 1.0.15. The installed legacy 3.33 kernel extension
  was not loaded. These component identifiers do not establish an RME 4.31
  marketing version. See [RME engineering references](RME-BENCH.md#engineering-references).
- Live 12 Suite 12.3.2 opened with Babyface input and output at 64 frames,
  48 kHz, 2.06 ms in and 2.19 ms out, 4.25 ms overall. It remembered 128
  frames for Sound Zero. Input monitoring in the original set is unknown.
  We used disposable factory-derived sets and Live's own Audio Settings tone.
- The active daily executable was 0.1.0 build 34, identified by open file and
  bundle, without the timeline. The daily state selected 32 and had learned
  48 frames for that device/rate/buffer. Baseline tests used a separately
  signed 0.1.0 build 35 from clean `cdb1026`, with timeline verified via CLI.
  The installed HAL driver was 0.1.0 build 1. Its binary UUID
  `2079F424-F2AF-3BC5-B895-1F1EE1BD9A3F` matched both test builds.
  The isolated state copied the normal single active AU with zero reported
  latency. Main received System only and the mirror moved to ADAT 7/8.
  No shared protocol, firmware or RME software change was needed.
- The tested candidate was locally signed build 35, revision
  `cdb10265b891-dirty`, executable UUID `30C66AF1-5FFF-3FAC-9040-CC09F57DCDF3`,
  SHA-256 `1755173d56f2abd13b43ecc18a9f518d9198cb6b8ec8a03d3ed9425804aca53d`.
  Verified the installed process path and runtime diagnostics with the daily
  32-frame hardware block, 96-frame safety, original Main 1/2 and mirror 5/6.

## Evidence before the change

Live's 13 December audio log contains repeated output latency reductions
at 64 frames (3.85 to 3.44 ms around 19:35:41–54), later increases,
a 128-frame interval and a return to direct Babyface at 19:39:23.
There was no retained incident timeline for that take. A separate Core Audio
client timeout during teardown on 14 December at 09:26 does not establish a
cause for that take. A targeted coreaudiod overload search for 12:37:00–50
also returned no matching records.

On 14 December a left-only deterministic 64-frame producer was already
playing to Sound Zero. Live's right-channel test tone at 440 Hz, −54 dB
and 80% CPU simulation was clean for 30 s on direct RME (1,445,120 returned
samples). Live switched to Sound Zero, then changed from 128 to 64.
At 12:37:19.903 the hardware requested 64 frames. The writer was 32
frames short with safety 80. The callback took 10 µs and finished 1,814 µs
before its output timestamp. Safety rose to 128, the driver stopped and
restarted, then the writer repeatedly fell 12 frames short. Another
configuration change took safety to 156 at 12:37:21.054. Live reported
3.85 → 4.85 → 5.44 ms output and 6.77 ms overall at the end.

The session gained **165 late reads, 2,316 missing frames, 376 outside
settling**. The first second after each restart contains both startup
prefixes and real late reads. Do not equate any of these totals with the
number of audible clicks. No hardware output timestamp gaps, overload
increments, clock reset increments, render overruns or missed hardware
targets accompanied the failure. There was no waveform capture of that
first transition. The evidence locates the shortage at the shared ring.
It cannot distinguish time spent inside Live from HAL mixing or scheduling
the final write. It rules out a slow Sound Zero render as the cause of those
particular reads. The observed margins changed by a whole 64-frame writer
period. At 156 frames the same workload stabilized, at a reported safety
cost of 3.25 ms.

The [baseline soak](data/rme-soak.json) ran for 1,803.004 s. It failed. The
producer observed two timestamp jumps, a maximum entry interval of 63.42 ms,
zero late finishes and zero wrong block sizes. The hardware callback
timestamps stayed continuous. The two jumps are consistent with the two
observed safety restarts. The source probe did not timestamp individual
jumps. Nine 120 s ADAT 8 windows taken **after** recovery had zero sine
recurrence errors, silent runs or input gaps. None covers the original onset.

## Controlled repeat with the daily 32-frame hardware block

The candidate kept Live at 64 frames and the interface client at 32 in both
runs. Each launch began from the same disposable state with a learned
48-frame offset. A separate 64-frame Babyface input client was running
before selecting Sound Zero in Live. The same normal AU chain, 440 Hz tone,
−54 dB, 48 kHz rate and 80% CPU simulator were used throughout. The output
was observed on isolated ADAT 8. The windows had different leading idle
durations. Compare the onset and first second after signal arrival.

| Metric | Clean cdb1026 | Candidate |
|---|---:|---:|
| Applied safety at start → end (frames) | 48 → 92 | 96 → 96 |
| Late physical reads of the virtual ring | 332 | 0 |
| Raw missing frames, including initial prefix | 9,316 | 42 |
| Missing outside first-second settling | 112 | 0 |
| Silent frames between first and last active sample | 3,165 | 0 |
| Sine recurrence errors including initial edge | 1,563 | 1 |
| Output timestamp gaps / deadline misses | 0 / 0 | 0 / 0 |
| Live reported output at start (ms) | 3.19 | 4.19 |

The old run had 332 deficits of 28 frames. Of these 328 were inside
settling. Across those reads the slowest render was 10 µs and the least
slack was 1,148 µs. A request at +1.007 s (relative to first observed write)
was followed by a driver stop and a new first write about 103 ms after
that stop. The waveform contained 65.94 ms of interior silence in total.
Counts of recurrence errors are samples failing the check, not separate
clicks. The candidate's only error was at the first active sample. Its
two initial incomplete blocks preceded the first valid data. Its first
observed write was 74 frames ahead of the requested end, with 32 frames
of initial prefix in that block. The repeated event filter suppressed the
second prefix record. No subsequent audio went missing in that window.

This supports a scheduling reserve problem. Core Audio asks Sound Zero for
a complete future block before the converter plays it. A writer can finish
before its own target and still miss this earlier handoff. The
[reserve calculation](../DECISIONS.md#d25-budget-for-asynchronous-producer-phase-on-short-usb-blocks-amends-d20-and-d24)
accounts for that difference. No plug-in or clock algorithm was changed.
The candidate deliberately trades 1 ms relative to the old starting offset,
or 0.083 ms relative to the recovered 92. These are configuration differences.
Independent measured transport delay is reported separately. Different
launch phases are an uncontrolled variable. A single clean start cannot
prove parity.

In separate steady 30 s windows the candidate returned 1,445,440 samples
in global bypass, 1,444,992 with the empty graph and 1,445,248 with the AU.
All three and the direct Live baseline had zero recurrence errors, silent runs
and input timestamp gaps. The three virtual paths held 96 frames of safety.

## Candidate soak and transport

The [candidate measurements](data/rme-candidate.json) include the previous matched
starts and a second 1,805.006 s soak on the candidate. Live remained at 64
and 80% simulation throughout. The normal AU was active with a simultaneous
64-frame left-channel probe. The hardware ran 32-frame blocks. All 182
telemetry snapshots held 96 frames of safety. No new missing frames, late
reads, producer gaps, hardware gaps, resets, overruns or missed hardware
targets occurred. The producer's longest interval was 1.407 ms. The two
initial blocks with 42 missing frames predate the soak.

Fifteen separate 120 s ADAT 8 checks returned 86,481,152 samples including
receiver lead-in. Thirteen windows passed (74,949,952 samples). Windows 8
and 10 contained signals peaking at 0.1485 and 0.2899 against the expected
0.001833, with 3,719 and 76,502 failed recurrence checks. No silence or
timestamp gaps accompanied either. This could be other system audio on
the same mix. Its origin is unknown. These windows failed strict waveform
validation. They cannot count toward proof of parity. There are small gaps
between receiver windows. No input samples were retained.

With Live back on direct RME and its tone disabled, the 64-frame synthetic
producer ran 5 s per case with the 32-frame Sound Zero hardware block.
Direct RME used 64 frames. These are digital loopback **median differences**
against direct at the same producer load. The receiver also ran at 64.

| Producer | Direct median frames | B bypass | C empty | D normal AU |
|---|---:|---:|---:|---:|
| Unloaded | 189.978 | +1.503 ms | +1.505 ms | +1.505 ms |
| Brief spikes | 190.076 | +1.501 ms | +1.503 ms | +1.502 ms |
| Sustained 80% | 189.988 | +1.505 ms | +1.507 ms | +1.509 ms |

All 12 runs locked with zero polarity errors, silent samples, slip, drift or
timestamp gaps. B/C had 31 amplitude mismatches each, consistent with the
existing 32-sample startup ramp. D processed the signal as expected, changing
231,586 of 240,000 levels per run. This is not a bit-perfect path. The earlier
unloaded baseline D with 48 frames of safety returned 213.926 frames compared
to 262.192 after the change (+1.006 ms). Under the spike test the baseline
widened to 76, suffered seven late reads, one source timestamp jump and loss
of correlation. Its delay is invalid for that run. Live's reported output
difference (4.19 minus 2.19 ms) and measured probe delay use different endpoints.
Neither is a guitar-to-headphones measurement.

## Equal-buffer limits

The [48 equal-buffer runs](data/rme-equal.tsv) and [12 split-buffer runs](data/rme-split.tsv)
are separate experiments. For equal buffers each phase ran 4 s, in the order
64, 32, 128 and 256 frames, then A/B/C/D within each size, then unloaded,
spikes and sustained load. Learning persisted across modes. In the TSV
`valid` means the measurement ran to completion with usable lock. Check the
error columns too. A dash in added latency means no usable paired comparison.
Failure windows are retained even where the process returned a failure code.

| Equal frames | Direct | First B spike | D measured added delay after recovery at sustained 80% |
|---|---|---|---:|
| 64 | clean | 30 late reads, 2 timestamp jumps, safety 96 → 136 | 2.357 ms |
| 32 | spike run had 24 source and input timestamp jumps | no late reads, held 96 | 1.515 ms |
| 128 | clean | 10 late reads, 1 jump, safety 160 → 280 | 5.334 ms |
| 256 | clean | 1 late read, 1 jump, safety 288 → 418 | 9.001 ms |

D at 256 also jumped once on spikes with six late reads and safety 418 → 456.
The 32-frame direct spike run shared a process with its measurement receiver.
It cannot establish a fault in RME's driver. At 64/64 unloaded B added 1.523 ms,
then failed on spikes. C and D inherited the larger recovery value. This
ordering cannot isolate a plug-in effect. The failures in bypass establish
that loading an AU is not necessary to trigger them.

With Sound Zero held at 32, [18 repeated starts](data/rme-repeated.tsv)
used a normal chain, three trials each for 64/128/256-frame producers
under spikes and 80% load. Each signal ran for three seconds. All held
96 frames with zero late reads, gaps, polarity errors, silence or drift.
There was no paired direct run in that series.

## Scope of verification

The experiments establish a practical configuration on this Mac, with
**Live at 64 frames and Sound Zero at 32 frames, 48 kHz, RME Short**.
The app doesn't silently change the chosen buffer. Changing Sound Zero's
hardware block while Live was open caused Live to release its output. Set
the hardware block before selecting Sound Zero in Live and before recording.
Testing restored Live to Babyface in/out at 64, tone off, its remembered
Sound Zero buffer of 128, and the original channel enables.

The automated monitored-input attempt through the disposable Live set did
not acquire correlation on either path. No guitar or real project was recorded.
The tests do not establish recording placement, actual monitored round-trip
latency, behavior of a loaded instrument project, or audible parity. No Live
overload indicator was logged independently. The 80% control is a simulated
workload, not measured system utilization. Recheck a real session with the
[passive marker](../AUDIO-CONTINUITY.md#mark-a-crackle-without-recording-audio)
before relying on this for a critical take.

## Follow-up HAL review

Reviewed against the project's own driver, the macOS 26.2 SDK headers and
read-only Core Audio queries on macOS 15.7.9. No change to the installed HAL
driver was required for the scheduling fix.

- **Clock arithmetic.** The host counter was about 1.22 × 10¹³ ticks with
  125/3 ns per tick. Both anchors were below the exact integer limit of
  binary64 (2⁵³). One tick at 48 kHz is 0.002 frames. Truncation of the final
  positive host value costs less than one tick relative to the computed value.
  That does not explain repeated 28-frame deficits. A long-uptime test should
  cover anchors on both sides of 2⁵³, future anchors, period boundaries and
  checked host addition before changing the arithmetic.
- **Ring and client gain.** Atomic sample writes are necessary with the
  current concurrent reader. An epoch check can reject a stale copy but
  cannot legalize a C data race during an overwrite. Client lookup returns at
  the first match. Slot publication also writes current gain outside the I/O
  callback. Profile before weakening synchronization. Zero gain is immediate,
  including the protected unassigned-client and invalid-gain cases. A deliberate
  user mute on a nonzero sample can click. A separate smoothing policy would
  have to preserve immediate protective silence and the generation checks.
  No mute change was necessary to reproduce the measured failure.
- **Rate transitions.** The configuration callback already reads the requested
  safety for rate changes too. A later request can still arrive if the rate
  handshake wins the race against the controller publishing the new offset.
  Test actual rate transitions and count restarts before changing this path.
  All measurements here used fixed 48 kHz. The observed zero timestamp period
  was 4096. SDK 26.2 AudioServerPlugIn.h documents a minimum of 10923.
  Check the discrepancy against supported hosts before changing cadence.
- **Client-visible properties.** The virtual device returned a frame range
  of 15–1536 and both running states while idle. The SDK selector for
  DeviceIsRunningSomewhere is `gone`. Channel name queries succeeded with
  empty strings. The driver's protocol limits do not establish HAL support
  for every buffer up to 4096. Running-state queries take a lifecycle lock
  outside the render path. Clock domain was zero on both devices. Clock
  algorithm and stability selectors were unavailable to the test client.
  There is no basis to claim a shared nonzero domain across device switches
  or free-running fallback.
- **Process isolation.** Moving HAL hosting requires separate validation of
  Mach service registration, authenticated attach, heartbeat loss, clean
  detach, crash recovery and reattachment. A packaging flag alone does not
  demonstrate those behaviors. No host crash was observed in the failure.
