# Layer 7: Agent Rule & Skill Evals

The aim is to keep a rule in `AGENTS.md` or a skill only if it measurably improves outcomes that deterministic tools (Layers 1–6) cannot catch. No rule has been measured yet.

## How this works

Each eval case in `cases/` defines:
- A task prompt and fixture repository state
- Automated grading checks (gate pass + architectural/behavioral assertions)
- An A/B comparison: **baseline** (no rule) vs **with rule**

Run `./evals/run_evals.py` to check that every case has the required fields. It does not run the cases.
