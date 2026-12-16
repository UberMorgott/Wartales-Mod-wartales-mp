"""Offline regression for timestamp joins, incomplete frames and scene boundaries."""
import json
import tempfile
import unittest
from pathlib import Path

from summarize import summarize


class ProfileTest(unittest.TestCase):
    def test_capture(self):
        def frame(i, a, b, valid=True):
            return dict(frame=i, start=a, end=b, zones=[[1, b-a-1, 1], [3, b-a-2, b-a-2]],
                        valid=valid, dropped=0, alloc=[128, 2], heap_bytes=4096)

        rows = [
            dict(pid=42, qpc_hz=1000, zones=["frame", "update"]),
            dict(gc_hook=True, stw_hook=True),
            frame(1, 0, 100), frame(2, 100, 110), frame(3, 110, 160),
            dict(gc=95, end=112, stw_lower=13),
            dict(gc=155, end=175, stw_lower=15),
            dict(gc=190, end=210, stw_lower=16),
            dict(gc=210, end=230, stw_lower=20),
            frame(4, 160, 200, False), frame(5, 200, 300),
            dict(gpu=3, ns=8000000), dict(gpu=4, ns=0),
        ]
        with tempfile.TemporaryDirectory() as tmp:
            trace = Path(tmp) / "profile-42.jsonl"
            trace.write_text("".join(json.dumps(r) + "\n" for r in rows))
            trace.with_suffix(".marks").write_text("100 S01\n200 stop\n")
            a, b, summary = summarize(trace, "S01")
            self.assertEqual((a["gc_overlap_ms"], b["gc_overlap_ms"]), (7, 25))
            self.assertEqual((summary["gc_count"], summary["gc_total_ms"]), (3, 42))
            self.assertEqual(summary["stw_lower_ms"]["p50"], 8)
            self.assertEqual((a["gpu_ms"], b["gpu_ms"]), (8, None))
            self.assertIsNone(b["calls_and_self_ms"])
            self.assertEqual((summary["frames"], summary["invalid"]), (3, 1))
            self.assertEqual(summary["fps"], {"avg": 30, "1%low": 20, "0.1%low": 20})
            self.assertEqual(summary["frame_ms"]["p50"], 40)
            self.assertEqual(summary["stw_lower_ms"]["max"], 15)
            self.assertEqual(summary["allocs_s"], 60)
            self.assertEqual(summary["per_valid_frame"]["update"]["calls"], 3)
            with self.assertRaises(ValueError):
                list(summarize(trace, "S02"))


if __name__ == "__main__":
    unittest.main()
