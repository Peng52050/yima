"""小型合成样本只验证程序与拒绝门槛，不作为模型或辅码成效证据。"""
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from paired_aux import evaluate as aux_evaluate
from paired_quality import SCHEMES, SHARED_SETUP, STAGES, ValidationError, compare, evaluate


def sha(value):
    return hashlib.sha256(value.encode()).hexdigest()


class PairedTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.cases = []
        self.runs = {stage: [] for stage in STAGES}
        self.sources = {s: f"synthetic-{s}" for s in ("train", "dev", "holdout", "rules")}
        for split, day in (("train", "2025-01-01"), ("dev", "2025-02-01"), ("holdout", "2025-03-01"),
                           ("rules", "2025-04-01")):
            for scheme in SCHEMES:
                for idx in range(4):
                    label = f"{split}-{scheme}-{idx}"
                    expected = sha(label + " expected")
                    case = {"id": label, "split": split, "input": label, "scheme": scheme,
                            "target": "正", "context": "合成", "fingerprint": sha(label), "day": day,
                            "keys": 4, "source": split, "session": label, "ambiguous": idx > 0,
                            "protection": "pinned" if split == "rules" else None,
                            "expected_state": expected}
                    self.cases.append(case)
                    if split not in {"holdout", "rules"}:
                        continue
                    for stage in STAGES:
                        rank = ["正", "误"] if idx == 0 or stage in "CD" else ["误", "正"]
                        self.runs[stage].append({"id": label, "fingerprint": sha(label), "state": expected,
                                                 "before": ["误", "正"], "visible": rank, "final": rank,
                                                 "tasks": int(stage != "A"), "status": "ok"})

    def write(self, kind="synthetic"):
        datasets = {"cases": self.cases, **self.runs}
        manifest = {"kind": kind, "version": 1, "review": {
            "approval": "synthetic-reference", "sources": self.sources, "deidentified": True,
            "independent_holdout": True},
            "setup_sha256": {}, "files": {}}
        for label, data in datasets.items():
            text = "".join(json.dumps(r, ensure_ascii=False) + "\n" for r in data)
            name = f"{label}.jsonl"
            (self.root / name).write_bytes(text.encode())
            manifest["files"][name] = sha(text)
        if set(self.runs) == set(STAGES):
            for stage in STAGES:
                setup = {"arm": stage, "cases_sha256": manifest["files"]["cases.jsonl"],
                         "result_sha256": manifest["files"][f"{stage}.jsonl"],
                         "shared": {key: sha(key) for key in SHARED_SETUP}, "expansion": stage == "D",
                         "neural_model_sha256": None if stage == "A" else sha("neural"),
                         "profile_sha256": None if stage == "A" else sha("original" if stage == "B" else "calibrated")}
                text = json.dumps(setup)
                (self.root / f"{stage}.setup.json").write_bytes(text.encode())
                manifest["setup_sha256"][stage] = sha(text)
        else:
            manifest["setup_sha256"] = {s: sha(s) for s in self.runs}
        (self.root / "manifest.json").write_text(json.dumps(manifest), encoding="utf8")

    def rewrite_setup(self, stage, change):
        path = self.root / f"{stage}.setup.json"
        setup = json.loads(path.read_bytes())
        change(setup)
        data = json.dumps(setup)
        path.write_bytes(data.encode())
        manifest_path = self.root / "manifest.json"
        manifest = json.loads(manifest_path.read_bytes())
        manifest["setup_sha256"][stage] = sha(data)
        manifest_path.write_text(json.dumps(manifest), encoding="utf8")

    def test_missing_or_changed_setup_cannot_be_ignored(self):
        self.write()
        path = self.root / "B.setup.json"
        path.write_bytes(path.read_bytes() + b"\n")
        with self.assertRaisesRegex(ValidationError, "setup digest mismatch"):
            evaluate(self.root)
        path.unlink()
        with self.assertRaisesRegex(ValidationError, "missing run setup"):
            evaluate(self.root)

    def test_setup_must_bind_the_exact_corpus_and_own_results(self):
        for key, value in (("cases_sha256", sha("other corpus")), ("result_sha256", sha("other result")),
                           ("arm", "A")):
            with self.subTest(key=key):
                self.write()
                self.rewrite_setup("C", lambda s: s.update({key: value}))
                with self.assertRaisesRegex(ValidationError, "bind this corpus|invalid setup fields"):
                    evaluate(self.root)

    def test_rehashed_setup_cannot_mix_base_model_profile_or_switch(self):
        changes = [
            ("D", lambda s: s["shared"].update(engine=sha("new engine")), "common replay inputs differ"),
            ("C", lambda s: s.update(neural_model_sha256=sha("other model")), "neural model differs"),
            ("D", lambda s: s.update(profile_sha256=sha("other profile")), "same distinct calibrated profile"),
            ("B", lambda s: s.update(profile_sha256=sha("calibrated")), "same distinct calibrated profile"),
            ("C", lambda s: s.update(expansion=True), "unexpected expansion switch"),
            ("D", lambda s: s.update(expansion=1), "unexpected expansion switch"),
            ("A", lambda s: s.update(neural_model_sha256=sha("unexpected")), "invalid model or profile"),
        ]
        for stage, change, expected in changes:
            with self.subTest(expected=expected):
                self.write()
                self.rewrite_setup(stage, change)
                with self.assertRaisesRegex(ValidationError, expected):
                    evaluate(self.root)

    def test_aggregate_and_cli_deny_synthetic_acceptance(self):
        self.write()
        report = evaluate(self.root)
        quality = report["comparisons"]["B_to_C"]
        self.assertEqual(quality["paired_session_ci95"], [1.0, 1.0])
        self.assertEqual(quality["original_correct"], 5)
        self.assertEqual(quality["wins"], 15)
        self.assertTrue(all(quality["gates"].values()))
        self.assertEqual(report["metrics"]["C"]["tasks_per_100_keys"], 25)
        self.assertEqual(report["metrics"]["C"]["mrr_at10"], 1)
        self.assertEqual(report["metrics"]["B"]["mrr_at10"], 0.625)
        self.assertFalse(report["calibration_thresholds_met"])
        proc = subprocess.run([sys.executable, str(Path(__file__).with_name("paired_quality.py")),
                               str(self.root), "--require-quality"], capture_output=True)
        self.assertEqual(proc.returncode, 2)
        self.assertNotIn("holdout-full_pinyin", proc.stdout.decode())

    def test_refuses_formal_quotas_even_with_assertions(self):
        self.write(kind="authorized")
        with self.assertRaisesRegex(ValidationError, "10000"):
            evaluate(self.root)

    def test_source_and_session_leak_even_when_input_differs(self):
        for label in ("source", "session"):
            old = self.cases[-5][label]
            with self.subTest(label=label):
                self.cases[-5][label] = self.cases[0][label]
                self.write()
                with self.assertRaisesRegex(ValidationError, f"{label} leakage"):
                    evaluate(self.root)
                self.cases[-5][label] = old

    def test_same_payload_with_new_identity_and_time_overlap(self):
        held = next(r for r in self.cases if r["split"] == "holdout")
        original = held["input"]
        held["input"] = self.cases[0]["input"].upper()
        self.write()
        with self.assertRaisesRegex(ValidationError, "sample payload leakage"):
            evaluate(self.root)
        held["input"] = original
        held["day"] = "2025-02-01"
        self.write()
        with self.assertRaisesRegex(ValidationError, "split dates"):
            evaluate(self.root)

    def test_missing_pair_digest_and_different_input(self):
        item = self.runs["D"].pop()
        self.write()
        with self.assertRaisesRegex(ValidationError, "missing case"):
            evaluate(self.root)
        self.runs["D"].append({**item, "fingerprint": sha("wrong")})
        self.write()
        with self.assertRaisesRegex(ValidationError, "input fingerprint differs"):
            evaluate(self.root)
        (self.root / "D.jsonl").write_text("", encoding="utf8")
        with self.assertRaisesRegex(ValidationError, "digest mismatch"):
            evaluate(self.root)

    def test_failed_run_is_not_an_empty_candidate_success(self):
        self.runs["D"][-1].update(status="timeout", before=[], visible=[], final=[], tasks=0)
        self.write()
        with self.assertRaisesRegex(ValidationError, "failed replay"):
            evaluate(self.root)

    def test_protected_state_compared_to_golden_not_top1(self):
        self.runs["C"][-1]["state"] = sha("invalid projected state")
        self.write()
        report = evaluate(self.root)
        self.assertTrue(all(report["comparisons"]["B_to_C"]["gates"].values()))
        self.assertEqual(report["protected_violations"]["C"], 1)

    def test_loss_uses_original_correct_and_one_session_does_not_prove_ci(self):
        cases = []
        left, right = {}, {}
        for idx in range(10):
            case = {"id": str(idx), "target": "正", "scheme": SCHEMES[idx % 5], "keys": 1,
                    "source": "fixture", "session": "same", "ambiguous": True}
            cases.append(case)
            a = ["正"] if idx < 2 else ["误"]
            b = ["误"] if idx in (0, 5) else ["正"]
            for result, rank in ((left, a), (right, b)):
                result[case["id"]] = {"before": rank, "visible": rank, "final": rank, "tasks": 1}
        report = compare(cases, left, right)
        self.assertEqual(report["wrong_change_rate"], 0.5)
        self.assertFalse(report["gates"]["wrong_change"])
        self.assertFalse(report["gates"]["scheme_top1"])
        self.assertIsNone(report["paired_session_ci95"])
        self.assertFalse(report["gates"]["positive_session_ci"])

    def aux_fixture(self):
        self.cases, self.runs = [], {"before": [], "after": []}
        for mode in ("full_pinyin", "xiaohe"):
            for target in ("中", "中国", "中国人"):
                key = f"{mode}-{len(target)}"
                self.cases.append({"id": key, "mode": mode, "target": target, "input": key,
                                   "context": "", "source": "holdout", "fingerprint": sha(key),
                                   "base_keys": 3, "guide_keys": int(mode == "full_pinyin"),
                                   "aux_keys": 1, "page_size": 1, "historical": False})
                self.runs["before"].append({"id": key, "fingerprint": sha(key), "candidates": ["误", target],
                                             "first_page": ["误"], "selection_keys": 2, "status": "ok"})
                self.runs["after"].append({"id": key, "fingerprint": sha(key), "candidates": [target, "误"],
                                            "first_page": [target], "selection_keys": 1, "status": "ok"})

    def test_aux_independent_mode_cost_and_unavailable_historical_cases(self):
        self.aux_fixture()
        self.write()
        report = aux_evaluate(self.root)
        self.assertEqual(report["strata"]["full_pinyin"]["2"]["net_saved_keys_for_shared"], -1)
        self.assertEqual(report["strata"]["xiaohe"]["2"]["net_saved_keys_for_shared"], 0)
        self.assertEqual(report["strata"]["xiaohe"]["2"]["first_page_after"], 1)
        self.assertEqual(report["historical"]["missing_evidence"], 8)
        self.assertFalse(report["historical"]["full_historical_replay"])
        self.assertFalse(report["independent_strata_covered"])

    def test_aux_misses_dont_make_up_selection_cost(self):
        self.aux_fixture()
        self.runs["after"][4].update(candidates=[], first_page=[], selection_keys=None)
        self.write()
        report = aux_evaluate(self.root)
        stats = report["strata"]["xiaohe"]["2"]
        self.assertEqual(stats["new_missing"], 1)
        self.assertEqual(stats["shared_found"], 0)
        self.cases[0]["guide_keys"] = 0
        self.write()
        with self.assertRaisesRegex(ValidationError, "guide or stroke"):
            aux_evaluate(self.root)


if __name__ == "__main__":
    unittest.main()
