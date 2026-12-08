#!/usr/bin/env python3
"""Minimal eval runner scaffold for Layer 7 (AGENTS.md & skills verification)."""

from __future__ import annotations

import json
import pathlib
import sys

CASES_DIR = pathlib.Path(__file__).resolve().parent / "cases"


def main() -> int:
    if not CASES_DIR.exists():
        print("No eval cases directory found.")
        return 0
    cases = sorted(CASES_DIR.glob("*.json"))
    for path in cases:
        data = json.loads(path.read_text(encoding="utf-8"))
        for req in ("id", "rule_under_test", "prompt", "assertions"):
            if req not in data:
                print(f"Invalid eval case {path.name}: missing '{req}'", file=sys.stderr)
                return 1
    print(f"Validated {len(cases)} Layer 7 eval case(s).")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
