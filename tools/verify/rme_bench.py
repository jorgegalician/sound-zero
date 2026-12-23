#!/usr/bin/env python3
"""Compare A/B/C/D on an isolated Babyface. Read docs/benchmarks/RME-BENCH.md first."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import time
import uuid

from mark_crackle import read, sample, timeline, now

FRAMES = (64, 32, 128, 256)


def check(condition, message):
    if not condition:
        raise RuntimeError(message)


def command(*args):
    subprocess.run([os.environ.get("SZCTL_BIN", "szctl"), *args], check=True,
                   stdout=subprocess.DEVNULL, timeout=15)


def inspect():
    doc = read("status", "--json")
    state = doc["state"]
    outputs = state["outputs"]
    check((doc.get("active_device_uid") or "").startswith("RMEUSBDevice-192-")
          and doc["telemetry"]["sample_rate"] == 48000 and not doc.get("last_error"),
          "Expected a healthy Babyface Pro at 48 kHz")
    check(len(outputs) == 2 and outputs[0]["is_primary"] and outputs[0]["channels"] == 0
          and outputs[0]["sources"] == ["system"] and outputs[1]["channels"] == 10
          and outputs[1].get("mirror_primary") and not outputs[1]["chain"]
          and not any(i["chain"] for i in state["inputs"]),
          "Expected system-only Main 1/2 and empty ADAT 7/8 mirror")
    check(all(slot["status"] == "Healthy" for slot in outputs[0]["chain"]),
          "Expected only healthy plug-ins in Main")
    return state, doc["telemetry"]


def require_disposable():
    sock = Path(os.environ["SZ_CONTROL_SOCK"]).resolve(strict=True)
    caps = read("capabilities")
    directory = Path(caps["data_dir"]).resolve(strict=True)
    check(sock == Path(caps["socket_path"]).resolve(strict=True)
          and directory == sock.parent and directory.parent == Path("/private/tmp")
          and directory.stat().st_uid == os.getuid() and directory.stat().st_mode & 0o077 == 0,
          "Refusing to edit a non-disposable session")


def run_case(args, mode, frames, load, trial):
    state, t = inspect()
    hardware = args.hardware or frames
    check(t["buffer_frames"] == hardware and t["driver_sample_rate"] == 48000
          and t["applied_safety_frames"] == t["requested_safety_frames"],
          "Hardware rate, block size or safety not settled")
    check(state["global_bypass"] == (mode == "B")
          and bool(state["outputs"][0]["chain"]) == (mode != "C"),
          "Unexpected chain or bypass state")
    source = args.live or ("direct" if mode == "A" else "virtual")
    cmd = [str(args.probe.resolve()), source, str(frames), str(args.seconds), "--isolated-adat7"]
    if load != "idle":
        cmd.append(load)
    before = sample()
    start = now()
    proc = subprocess.run(cmd, stdout=subprocess.PIPE, timeout=args.seconds+15)
    end = now()
    after = sample()
    history = timeline()
    history["events"] = [e for e in history["events"] if start <= e["unix_us"] <= end]
    measurement = json.loads(proc.stdout)
    valid = (proc.returncode == 0 and not before.get("unavailable")
             and not after.get("unavailable") and before.get("session_id") == after.get("session_id")
             and after.get("buffer_frames") == hardware and after.get("sample_rate") == 48000)
    print(json.dumps(dict(mode=mode, source=source, frames=frames,
                          hardware=frames if mode == "A" else hardware,
                          load=load, trial=trial, start_us=start, end_us=end, valid=valid,
                          before=before, after=after, timeline=history, measurement=measurement)),
          flush=True)
    return valid


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("probe", type=Path)
    parser.add_argument("--isolated-adat7", action="store_true", required=True)
    parser.add_argument("--seconds", type=int, default=10, choices=range(1, 121), metavar="1..120")
    parser.add_argument("--frames", type=int, choices=FRAMES, nargs="+", default=FRAMES)
    parser.add_argument("--hardware", type=int, choices=FRAMES, help="Override SZ block only")
    parser.add_argument("--load", choices=["idle", "load80", "spikes"], nargs="+", default=["idle"])
    parser.add_argument("--repeat", type=int, default=1)
    parser.add_argument("--live", choices=["live", "tone"], help="Manually set Live output first")
    parser.add_argument("--modes", default="ABCD", choices=["ABCD", "A", "BCD", "D"])
    args = parser.parse_args()
    check(args.repeat >= 1, "Expected at least one trial")
    if args.live:
        check(len(args.frames) == 1 and args.modes != "ABCD" and args.load == ["idle"],
              "Select A or BCD separately with one Live buffer and use Live for load")
    require_disposable()
    state, t = inspect()
    main_output = state["outputs"][0]
    check(not state["global_bypass"] and main_output["chain"] and not main_output.get("bypassed"),
          "Expected active normal Main chain")
    original = t["buffer_frames"]
    name = "bench-" + uuid.uuid4().hex[:12]
    saved = False
    valid = True
    try:
        if "C" in args.modes:
            command("preset", "save", name)
            saved = True
        for frames in args.frames:
            hardware = args.hardware or frames
            if hardware != inspect()[1]["buffer_frames"]:
                command("buffer", str(hardware))
                time.sleep(3)
            for mode in args.modes:
                if mode == "B":
                    command("bypass", "on")
                elif mode == "C":
                    command("bypass", "off")
                    command("preset", "default")
                elif mode == "D" and saved:
                    command("preset", "load", name)
                time.sleep(1)
                for load in args.load:
                    for trial in range(args.repeat):
                        valid &= run_case(args, mode, frames, load, trial)
                        time.sleep(0.5)
    finally:
        if saved:
            command("bypass", "off")
            command("preset", "load", name)
            command("preset", "delete", name)
        if inspect()[1]["buffer_frames"] != original:
            command("buffer", str(original))
    return 0 if valid else 2


if __name__ == "__main__":
    sys.exit(main())
