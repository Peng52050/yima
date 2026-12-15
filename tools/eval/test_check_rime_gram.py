#!/usr/bin/env python3
"""Offline check-script tests; opt in to the actual Rust inspector via env."""
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest

import check_rime_gram as checker


def rime_fixture():
    blob = bytearray(44 + 4 * 256)
    header = b"Rime::Grammar/1.0"
    blob[:len(header)] = header
    struct.pack_into("<Ii", blob, 36, 256, 4)
    for index, value in [
        (142, 142 | (1 << 10)),
        (162, 45 | (1 << 8) | (1 << 10)),
        (163, (1 << 31) | 114421),
    ]:
        struct.pack_into("<I", blob, 44 + 4 * index, value)
    return blob


class RimeComparisonTests(unittest.TestCase):
    def test_parse_checks_format_and_distinguishes_zero_and_absent(self):
        self.assertEqual(checker.parse_rows("中\t0\n一\t-\n")[2], {"中": 0, "一": None})
        for bad in ["中\t1\n中\t-\n", "中\t2147483648", "中\t+1", "中\t", "中\t1\n\n一\t-"]:
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                checker.parse_rows(bad)

    def test_synthetic_is_only_explicit(self):
        rows = f"{checker.SYNTHETIC_HEADER}\n# model_sha256 {'0' * 64}\n中\t0\n"
        with self.assertRaises(ValueError):
            checker.parse_rows(rows, reference=True)
        self.assertEqual(checker.parse_rows(rows, reference=True, allow_synthetic=True)[1], "synthetic")

    @unittest.skipUnless(os.getenv("YIMA_OCTAGRAM_INSPECTOR"), "actual Rust inspector path not supplied")
    def test_actual_rust_inspector_diagnostic(self):
        with TemporaryDirectory() as d:
            model = Path(d) / "synthetic.gram"
            blob = rime_fixture()
            model.write_bytes(blob)
            model_hash = hashlib.sha256(blob).hexdigest()
            ref = Path(d) / "synthetic.tsv"
            cmd = [sys.executable, checker.__file__, "--model", str(model),
                   "--inspector", os.environ["YIMA_OCTAGRAM_INSPECTOR"], "--reference", str(ref)]

            def run(value, digest=model_hash, diagnostic=True):
                ref.write_text(f"{checker.SYNTHETIC_HEADER}\n# model_sha256 {digest}\n中\t{value}\n一\t-\n",
                               encoding="utf-8")
                return subprocess.run(cmd + (["--diagnostic"] if diagnostic else []),
                                      capture_output=True, encoding="utf-8", timeout=20, check=False)

            passed = run(114421)
            self.assertEqual(passed.returncode, 0, passed.stderr)
            self.assertEqual(json.loads(passed.stdout), {
                "coverage": "diagnostic", "reference_source": "synthetic",
                "exact_matches": 2, "expected_hits": 1, "expected_misses": 1,
                "mismatch_rows": [], "context_scoring_verified": False,
            })
            failed = run(114422)
            self.assertEqual(failed.returncode, 1, failed.stderr)
            self.assertEqual(json.loads(failed.stdout)["mismatch_rows"], [1])
            self.assertEqual(run(114421, "0" * 64).returncode, 2)
            self.assertEqual(run(114421, diagnostic=False).returncode, 2)


if __name__ == "__main__":
    unittest.main()
