#!/usr/bin/env python3
"""Read-only incident recorder. Enter or SIGUSR1 marks what you just heard."""
import argparse
from collections import deque
import json
import os
from pathlib import Path
import platform
import re
import signal
import subprocess
import sys
import threading
import time

# Only numeric/boolean diagnostics. Never forward app state, names, UIDs or errors.
TIMING = set("""
session_id recovery_count sample_rate driver_sample_rate buffer_frames is_wireless
driver_holding driver_io_running callbacks active_callbacks applied_safety_frames
requested_safety_frames hardware_safety_frames plugin_latency_frames main_latency_frames clock_resets
clock_retries invalid_blocks startup_missing_frames silent_frames total_missing_frames
total_invalid_blocks min_margin_frames min_slack_us max_render_us late_callbacks
output_gaps total_output_gaps overloads render_overruns deadline_misses total_deadline_misses
min_block_frames max_block_frames preroll_frames
""".split())
EVENT = TIMING | set("""
unix_us callback output_sample frames writer_frames settling margin_frames missing_frames
ring_epoch read_invalidated invalid_output output_gap_frames render_us slack_us render_overrun
deadline_miss hardware_overloads virtual_overloads clock_restarted valid_start write_end
entry_interval_us writer_advance_frames
""".split())


def numbers(data, keys):
    return {k: v for k, v in data.items() if k in keys and
            (v is None or isinstance(v, (int, float)))}


def now():
    return time.time_ns() // 1000


def read(*args):
    return json.loads(subprocess.check_output(
        [os.getenv("SZCTL_BIN", "szctl"), *args], stderr=subprocess.DEVNULL, timeout=2))


def sample():
    start = now()
    try:
        d = read("status", "--json")
        result = numbers(d["telemetry"], TIMING)
        result["global_bypass"] = d.get("state", {}).get("global_bypass") is True
        result["error"] = bool(d.get("last_error"))
    except (OSError, KeyError, ValueError, subprocess.SubprocessError):
        result = {"unavailable": True}
    result.update(unix_us=start, query_us=now()-start)
    result["load_1m"] = os.getloadavg()[0]
    return result


def timeline():
    try:
        doc = read("diagnostics")
        t = doc["audio_timeline"]
        identity = {}
        for key, pattern in (("build_number", r"[0-9]{1,10}"),
                             ("source_revision", r"[a-f0-9]{7,40}(-dirty)?")):
            if re.fullmatch(pattern, str(doc.get(key))):
                identity[key] = doc[key]
        return dict(identity, **numbers(t, {"dropped", "evicted"}),
                    events=[numbers(e, EVENT) for e in t["events"]])
    except (OSError, KeyError, ValueError, subprocess.SubprocessError):
        return {"unavailable": True, "events": []}


def report(mark, snapshots, histories, before, after):
    lo, hi = mark - before*1000000, mark + after*1000000
    events = {}
    for h in histories:
        for e in h["events"]:
            if lo <= e["unix_us"] <= hi:
                events.setdefault((e["session_id"], e["callback"], e["invalid_output"]), e)
    return {"mark_unix_us": mark, "macos": platform.mac_ver()[0],
            "window_unix_us": [lo, hi],
            "samples": [s for s in snapshots if lo <= s["unix_us"] <= hi],
            "timeline_status": [{k: v for k, v in h.items() if k != "events"} for h in histories],
            "events": sorted(events.values(), key=lambda e: e["unix_us"])}


def save(directory, data):
    path = directory / f"crackle-{data['mark_unix_us']}.json"
    with os.fdopen(os.open(path, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600), "w") as f:
        json.dump(data, f, indent=2, allow_nan=False)
    print(f"Saved {path}", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, default=Path.cwd())
    parser.add_argument("--before", type=int, default=20, choices=range(1, 121), metavar="1..120")
    parser.add_argument("--after", type=int, default=5, choices=range(1, 31), metavar="1..30")
    args = parser.parse_args()
    args.out.mkdir(mode=0o700, parents=True, exist_ok=True)
    marks = deque(maxlen=32)
    pending = deque()
    samples = deque(maxlen=args.before + args.after + 10)
    histories = deque(maxlen=(args.before + args.after)//5 + 2)
    next_poll = 0

    def keyboard():
        for _ in sys.stdin:
            marks.append(now())

    signal.signal(signal.SIGUSR1, lambda *_: marks.append(now()))
    threading.Thread(target=keyboard, daemon=True).start()
    print(f"Enter to mark, or kill -USR1 {os.getpid()}. Ctrl-C to stop.", flush=True)
    while True:
        start = time.monotonic()
        samples.append(sample())
        if marks or start >= next_poll:
            histories.append(timeline())
            next_poll = start + 5
            while marks:
                mark = marks.popleft()
                pending.append((mark, list(histories)))
                print(f"Marked {mark}. Waiting for the next {args.after}s.", flush=True)
        while pending and now() >= pending[0][0] + args.after * 1000000:
            mark, h = pending.popleft()
            save(args.out, report(mark, samples, h + [timeline()], args.before, args.after))
        time.sleep(max(0, 1 - (time.monotonic() - start)))


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        pass
