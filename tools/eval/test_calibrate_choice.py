import json
from pathlib import Path
import tempfile
import unittest

from calibrate_choice import Row, evaluate, pair_rows, rank


class CalibrationTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)

    def paired(self, label, target, other, *, mismatch=False, reordered=None):
        row = {"text": target, "pinyin": "ab", "context": "合成前文"}
        base = {**row, "candidates": [other, target]}
        model = {
            **row, "candidates": reordered if reordered is not None else [other, target],
            "choice": [
                {"rank": 0, "text": other, "model": -1.0, "lm": 0.0, "prior": 0.0},
                {"rank": 1, "text": target, "model": 0.0, "lm": -1.4, "prior": 0.0},
            ],
        }
        if mismatch:
            model["context"] = "不同的前文"
        paths = [self.root / f"{label}-{i}.jsonl" for i in range(2)]
        for path, data in zip(paths, (base, model)):
            path.write_text(json.dumps(data, ensure_ascii=False) + "\n", encoding="utf-8")
        return paths

    def test_trains_on_dev_and_recovers_disjoint_holdout(self):
        dev = self.paired("dev", "权利", "权力")
        held = self.paired("held", "公式", "公示")
        report = evaluate(*dev, *held)
        self.assertEqual(report["held_out"]["counts"]["prototype_wins"], 1)
        self.assertFalse(report["production_ready"])

    def test_rejects_context_mismatch(self):
        with self.assertRaisesRegex(ValueError, "contexts"):
            pair_rows(*self.paired("dev", "权利", "权力", mismatch=True))

    def test_rejects_leakage_before_fitting(self):
        dev = self.paired("dev", "权利", "权力")
        held = self.paired("held", "权利", "权力")
        with self.assertRaisesRegex(ValueError, "overlaps"):
            evaluate(*dev, *held)

    def test_keeps_unexplained_runtime_protection_or_changes(self):
        (row,) = pair_rows(*self.paired("held", "公式", "公示", reordered=["新候选", "公式"]))
        self.assertEqual(row.status, "observed_order_differs")
        self.assertEqual(rank(row, (2, 0, 0), 0.0), row.current)

    def test_uses_recorded_model_slots_not_separate_chapter_order(self):
        a, b = self.paired("slots", "公式", "公示")
        doc = json.loads(a.read_text())
        doc["candidates"] = ["公式", "公示"]
        a.write_text(json.dumps(doc))
        (row,) = pair_rows(a, b)
        self.assertEqual(row.status, "replayable")
        self.assertEqual(row.baseline, ("公式", "公示"))
        self.assertEqual(rank(row, (1, 1, 1), 0), ("公示", "公式"))

    def test_ranking_does_not_disturb_protected_middle_slot(self):
        row = Row("权利", ("权力", "锁定", "权利"), ("权力", "锁定", "权利"),
                  ((0, -1.0, 0.0, 0.0), (2, 0.0, 0.0, 0.0)), "replayable")
        self.assertEqual(rank(row, (1, 1, 1), 0.0), ("权利", "锁定", "权力"))

    def test_respects_minimum_gain_and_does_not_replace_candidates(self):
        row = Row("权利", ("置顶", "权力", "权利"), ("置顶", "权力", "权利"),
                  ((1, -1.0, 0.0, 0.0), (2, 0.0, 0.0, 0.0)), "replayable")
        self.assertEqual(rank(row, (1, 1, 1), 1.0), row.baseline)
        self.assertEqual(rank(row, (1, 1, 1), 0.5), ("置顶", "权利", "权力"))


if __name__ == "__main__":
    unittest.main()
