#!/usr/bin/env python3
"""Summarize rme_bench JSONL files from a single workload and build."""
import json
from pathlib import Path
import sys


def key(row):
    return (row["frames"], row["load"], row["trial"],
            row["source"] if row["source"] in ("tone", "live") else "probe")


def latency_usable(row):
    t = row["measurement"]
    loop = t.get("loopback")
    if not row["valid"] or not loop or not loop.get("locked"):
        return False
    if row["mode"] != "A" and (row["before"].get("applied_safety_frames") !=
                               row["after"].get("applied_safety_frames")):
        return False
    return not (t.get("gaps") or t.get("wrong_blocks") or any(loop.get(k) for k in (
        "input_gaps", "wrong_blocks", "unmatched", "unlocked_windows", "skip_frames",
        "repeat_frames", "silent", "polarity_errors")))


def summary(rows):
    direct = {}
    for r in rows:
        if r["mode"] == "A" and latency_usable(r):
            if key(r) in direct:
                raise ValueError("ambiguous baseline, use one run per report")
            direct[key(r)] = r["measurement"].get("loopback", {}).get("median_frames")
    for r in rows:
        t = r["measurement"]
        loop = t.get("loopback", {})
        start, end = r["before"], r["after"]
        ref = direct.get(key(r))
        latency = loop.get("median_frames")
        delta = (latency-ref)/48 if latency_usable(r) and ref is not None and latency is not None else None
        late = None
        if r["mode"] != "A" and start.get("session_id") == end.get("session_id") and "late_callbacks" in end and "late_callbacks" in start:
            late = end["late_callbacks"] - start["late_callbacks"]
        yield dict(mode=r["mode"], source=r["source"], client=r["frames"],
                   output=r["frames"] if r["mode"] == "A" else r["hardware"],
                   load=r["load"], trial=r["trial"], valid=r["valid"],
                   safety=end.get("applied_safety_frames") if r["mode"] != "A" else None,
                   median_frames=latency, added_ms=round(delta, 4) if delta is not None else None,
                   late_reads=late, source_gaps=t.get("gaps"), input_gaps=loop.get("input_gaps",t.get("input_gaps")),
                   skips=loop.get("skip_frames"), repeats=loop.get("repeat_frames"),
                   drift=loop.get("drift_frames"), silence=loop.get("silent",t.get("interior_silence_frames")),
                   polarity=loop.get("polarity_errors"), interior=loop.get("interior_errors"),
                   level=loop.get("level_errors"), unmatched=loop.get("unmatched"),
                   unlocked=loop.get("unlocked_windows"), recurrence=t.get("recurrence_errors"))


if __name__ == "__main__":
    if not sys.argv[1:]:
        sys.exit("usage: rme_results.py run.jsonl [matching-run.jsonl ...]")
    rows = [json.loads(line) for path in sys.argv[1:] for line in Path(path).read_text().splitlines()]
    for i, record in enumerate(summary(rows)):
        if not i:
            print(*record, sep="\t")
        print(*(v if v is not None else "-" for v in record.values()), sep="\t")
