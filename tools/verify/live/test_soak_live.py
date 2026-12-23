#!/usr/bin/env python3
"""Live soak test of the running Sound Zero.app (Stage 1 proof: "30 min, 0 dropouts").

NOT part of the gate: it runs for minutes to hours against the real driver and hardware.

Every few seconds it reads `szctl status --json` and fails on:
  - any new late callback (dropout) in the engine's hardware callback,
  - the engine callback counter stalling (the audio thread stopped),
  - the app leaving ACTIVE (error, driver released) or a new recovery event,
  - (tone mode) the system-input meter not showing the test tone, i.e. audio stopped flowing
    through the driver even though the callbacks kept running.

Modes:
  default    plays a 1 kHz tone at -60 dBFS through the system output (Sound Zero) for the whole
             run, restarting `afplay` every 60 s, so the driver's IO path starts, stops and carries
             audio throughout.
  --passive  plays nothing; watches whatever you are listening to (daily-use soak). The meter
             check is skipped.

Usage: ./tools/verify/live/test_soak_live.py [--minutes 30] [--interval 5] [--passive]
"""

import argparse
import json
import math
import os
import struct
import subprocess
import sys
import tempfile
import time
import wave

SZCTL = os.environ.get("SZCTL_BIN", "szctl")
TONE_DBFS = -60.0
TONE_WINDOW_DB = 6.0  # meter must read TONE_DBFS +- this while the tone plays


COUNTERS = ("session_id", "recovery_count", "total_invalid_blocks", "total_missing_frames",
            "total_deadline_misses", "total_output_gaps", "overloads", "render_overruns")


def changes(before, after):
    failures = [f"{k} changed from {before[k]} to {after[k]}" for k in COUNTERS if before[k] != after[k]]
    if after["callbacks"] <= before["callbacks"]:
        failures.append(f"engine callbacks stalled at {after['callbacks']}")
    return failures


def status():
    out = subprocess.run([SZCTL, "status", "--json"], capture_output=True, text=True, timeout=10)
    if out.returncode != 0:
        raise RuntimeError(f"szctl status failed: {out.stderr.strip()}")
    return json.loads(out.stdout)


def is_active(d):
    t = d.get("telemetry", {})
    return (
        d.get("last_error") is None
        and not d.get("state", {}).get("global_bypass", False)
        and t.get("driver_holding", False)
    )


def system_peak(d):
    for m in d.get("meters", []):
        if m.get("id") == "system":
            return m.get("peak_dbfs")
    return None


def write_tone(path, seconds=60, rate=48000):
    amp = 10 ** (TONE_DBFS / 20.0)
    frames = bytearray()
    for i in range(seconds * rate):
        s = int(round(amp * 32767 * math.sin(2 * math.pi * 1000 * i / rate)))
        frames += struct.pack("<hh", s, s)
    with wave.open(path, "wb") as w:
        w.setnchannels(2)
        w.setsampwidth(2)
        w.setframerate(rate)
        w.writeframes(bytes(frames))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--minutes", type=float, default=30.0)
    ap.add_argument("--interval", type=float, default=5.0)
    ap.add_argument("--passive", action="store_true")
    args = ap.parse_args()

    first = status()
    if not is_active(first):
        print("FAIL: Sound Zero is not ACTIVE (start it and grant output first)", file=sys.stderr)
        return 1
    t0 = first["telemetry"]
    if not all(key in t0 for key in COUNTERS):
        print("FAIL: update the app and driver for continuity telemetry", file=sys.stderr)
        return 1
    previous = t0
    print(
        f"Soak {args.minutes:g} min on {first.get('active_device_uid')} "
        f"({t0['sample_rate']:.0f} Hz, buf={t0['buffer_frames']}, safety={t0['applied_safety_frames']}, "
        f"{'wireless' if t0.get('is_wireless') else 'wired'}), "
        f"{'passive' if args.passive else 'tone at -60 dBFS'}"
    )

    tmp = tempfile.mkdtemp()
    tone = os.path.join(tmp, "tone.wav")
    player = None
    player_started = 0.0
    if not args.passive:
        write_tone(tone)

    failures = []
    samples = tone_samples = tone_ok = 0
    start = time.monotonic()
    end = start + args.minutes * 60
    try:
        while time.monotonic() < end:
            if not args.passive and (player is None or player.poll() is not None):
                player = subprocess.Popen(["afplay", tone])
                player_started = time.monotonic()
            time.sleep(args.interval)
            now = time.monotonic()
            elapsed = f"{(now - start) / 60:6.2f} min"
            try:
                d = status()
            except (RuntimeError, ValueError, subprocess.TimeoutExpired) as e:
                failures.append(f"{elapsed}: {e}")
                continue
            t = d["telemetry"]
            samples += 1
            failures.extend(f"{elapsed}: {reason}" for reason in changes(previous, t))
            previous = t
            if not is_active(d):
                failures.append(f"{elapsed}: not ACTIVE (last_error={d.get('last_error')})")
            # Judge the meter only mid-file, away from afplay's start/stop edges.
            if not args.passive and 2.0 < now - player_started < 57.0:
                tone_samples += 1
                peak = system_peak(d)
                if peak is not None and abs(peak - TONE_DBFS) <= TONE_WINDOW_DB:
                    tone_ok += 1
                else:
                    print(f"  {elapsed}: system meter {peak} dBFS, want {TONE_DBFS:g} +- {TONE_WINDOW_DB:g}")
            if samples % max(1, int(60 / args.interval)) == 0:
                print(f"  {elapsed}: cb={t['callbacks']} drops={t['late_callbacks']} "
                      f"io={'on' if t.get('driver_io_running') else 'off'} "
                      f"system={system_peak(d)} dBFS")
    except KeyboardInterrupt:
        failures.append("interrupted before the full duration")
    finally:
        if player and player.poll() is None:
            player.terminate()
        for f in os.listdir(tmp):
            os.remove(os.path.join(tmp, f))
        os.rmdir(tmp)

    if not samples:
        failures.append("No status samples collected")
    if not args.passive:
        # Allow a few misses around afplay restarts; a broken path misses almost all of them.
        if tone_samples == 0 or tone_ok < 0.9 * tone_samples:
            failures.append(f"tone seen on the system meter in {tone_ok}/{tone_samples} samples (< 90%)")
    print(f"\n{samples} samples over {(time.monotonic() - start) / 60:.1f} min")
    if not args.passive:
        print(f"tone on the system meter in {tone_ok}/{tone_samples} mid-file samples")
    if failures:
        for f in failures:
            print(f"FAIL: {f}", file=sys.stderr)
        return 1
    print("SOAK PASSED: no measured discontinuities, callbacks never stalled, ACTIVE throughout, no recovery events.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
