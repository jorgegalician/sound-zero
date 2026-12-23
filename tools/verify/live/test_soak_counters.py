"""Regression cases for continuity failures between read-only status samples."""
from test_soak_live import changes, COUNTERS

baseline = dict.fromkeys(COUNTERS, 0)
baseline["callbacks"] = 42
healthy = dict(baseline, callbacks=43)
assert not changes(baseline, healthy)
for key in COUNTERS:
    assert changes(baseline, dict(healthy, **{key: 1})), key
assert changes(baseline, baseline)
assert changes(healthy, dict(baseline, session_id=2))
