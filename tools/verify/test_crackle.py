import json
import unittest
from unittest.mock import patch

import mark_crackle as marker
import rme_bench
import rme_results


class MarkTest(unittest.TestCase):
    def test_window_overlapping_snapshots_and_privacy(self):
        e = dict(session_id=1, callback=8, invalid_output=False, unix_us=5000000,
                 write_end=100, margin_frames=-3, device_uid="private")
        doc = dict(build_number="35", source_revision="abc123456789-dirty",
                   state={"plugin": "private"}, audio_timeline={"dropped": 1, "events": [
                       e, dict(e, unix_us=8000000), dict(e, session_id=2, unix_us=6000000)]})
        with patch.object(marker, "read", return_value=doc):
            h = marker.timeline()
        report = marker.report(5000000, [{"unix_us": 1}], [h, h], 2, 1)
        self.assertEqual(len(report["events"]), 2)
        self.assertEqual(report["events"][0]["margin_frames"], -3)
        self.assertEqual(report["samples"], [])
        self.assertEqual(report["timeline_status"][0]["build_number"], "35")
        self.assertNotIn("private", json.dumps(report))

    def test_missing_service(self):
        with patch.object(marker, "read", side_effect=OSError):
            self.assertTrue(marker.timeline()["unavailable"])
            self.assertTrue(marker.sample()["unavailable"])


class HardwareReportTest(unittest.TestCase):
    def test_matched_reference_only(self):
        def row(mode, latency, valid=True, trial=0):
            return dict(mode=mode, frames=64, hardware=32, load="idle", trial=trial,
                        source="direct" if mode == "A" else "virtual", valid=valid,
                        before={}, after={}, measurement={"loopback": {"median_frames": latency, "locked": True}})
        rows = [row("A", 190), row("B", 262), row("C", 284, False), row("D", 278, trial=1)]
        results = list(rme_results.summary(rows))
        self.assertEqual([r["added_ms"] for r in results], [0, 1.5, None, None])
        self.assertEqual([r["output"] for r in results], [64, 32, 32, 32])
        with self.assertRaises(ValueError):
            list(rme_results.summary(rows + [rows[0]]))

        rows[0]["measurement"]["loopback"]["input_gaps"] = 1
        self.assertTrue(all(r["added_ms"] is None for r in rme_results.summary(rows)))

    def test_refuse_daily_session(self):
        with patch.dict("os.environ", {}, clear=True), self.assertRaises(KeyError):
            rme_bench.require_disposable()

    def test_refuse_hardware_return(self):
        doc = dict(active_device_uid="RMEUSBDevice-192-test", telemetry={"sample_rate": 48000},
                   state={"outputs": [{"is_primary": True, "channels": 0, "sources": ["hardware"]}, {}]})
        with patch.object(rme_bench, "read", return_value=doc), self.assertRaises(RuntimeError):
            rme_bench.inspect()


if __name__ == "__main__":
    unittest.main()
