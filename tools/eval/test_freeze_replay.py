"""只用合成回放检验冻结流程和拒绝路径。"""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import test_paired_quality as fixtures
from freeze_replay import freeze
from paired_quality import SHARED_SETUP, ValidationError, evaluate


class FreezeTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        base = Path(self.temp.name)
        self.root, self.out = base / "raw", base / "frozen"
        self.root.mkdir()
        # 与评测入口用同一小型合成集合，四组回放的结果与回执分别保留。
        fixture = fixtures.PairedTests()
        fixture.setUp()
        self.addCleanup(fixture.doCleanups)
        fixture.root = self.root
        fixture.write()
        manifest = json.loads((self.root / "manifest.json").read_bytes())
        (self.root / "manifest.json").unlink()
        self.case_manifest = {k: manifest[k] for k in ("kind", "version", "review")}
        self.case_manifest["cases_sha256"] = manifest["files"]["cases.jsonl"]
        (self.root / "case-manifest.json").write_text(json.dumps(self.case_manifest), encoding="utf-8")
        artifacts = self.root / "artifacts"
        artifacts.mkdir()
        for name, content in {**{key: key for key in SHARED_SETUP}, "neural_model": "neural",
                              "original_profile": "original", "calibrated_profile": "calibrated"}.items():
            (artifacts / name).write_text(content, encoding="utf-8")

    def test_cli_freezes_verified_files_without_copying_artifacts(self):
        run = subprocess.run([sys.executable, str(Path(__file__).with_name("freeze_replay.py")),
                              str(self.root), str(self.out)], check=True, capture_output=True)
        self.assertEqual(json.loads(run.stdout), {
            "kind": "synthetic", "holdout_samples": 20, "rule_samples": 20, "arms": 4, "production_ready": False})
        report = evaluate(self.out)
        self.assertFalse(report["calibration_thresholds_met"])
        self.assertEqual((self.out / "D.jsonl").read_bytes(), (self.root / "D.jsonl").read_bytes())
        self.assertFalse((self.out / "artifacts").exists())
        if os.name == "posix":
            self.assertEqual(self.out.stat().st_mode & 0o077, 0)

    def test_byte_changed_model_or_result_cannot_be_frozen(self):
        for path in ("artifacts/neural_model", "D.jsonl"):
            with self.subTest(path=path):
                p = self.root / path
                raw = p.read_bytes()
                p.write_bytes(raw + b"\n")
                with self.assertRaisesRegex(ValidationError, "runner receipt"):
                    freeze(self.root, self.out)
                self.assertFalse(self.out.exists())
                p.write_bytes(raw)

    def test_cases_are_not_resealed_after_change(self):
        p = self.root / "cases.jsonl"
        p.write_bytes(p.read_bytes() + b"\n")
        with self.assertRaisesRegex(ValidationError, "frozen approval manifest"):
            freeze(self.root, self.out)
        self.assertFalse(self.out.exists())

    def test_incomplete_replay_even_with_matching_receipt_is_rejected(self):
        p = self.root / "D.jsonl"
        rows = p.read_text(encoding="utf-8").splitlines()
        row = json.loads(rows[0])
        row["status"] = "timeout"
        rows[0] = json.dumps(row)
        data = "\n".join(rows) + "\n"
        p.write_bytes(data.encode())
        setup = self.root / "D.setup.json"
        metadata = json.loads(setup.read_bytes())
        metadata["result_sha256"] = fixtures.sha(data)
        setup.write_text(json.dumps(metadata), encoding="utf-8")
        with self.assertRaisesRegex(ValidationError, "incomplete or failed replay"):
            freeze(self.root, self.out)
        self.assertFalse(self.out.exists())

    def test_existing_output_and_linked_input_are_not_touched(self):
        self.out.mkdir()
        keep = self.out / "keep"
        keep.write_bytes(b"existing")
        with self.assertRaisesRegex(ValidationError, "output already exists"):
            freeze(self.root, self.out)
        self.assertEqual(keep.read_bytes(), b"existing")
        if os.name == "posix":
            p = self.root / "D.jsonl"
            p.rename(self.root / "backup")
            p.symlink_to(self.root / "backup")
            with self.assertRaisesRegex(ValidationError, "missing regular input"):
                freeze(self.root, self.out.with_name("other"))
