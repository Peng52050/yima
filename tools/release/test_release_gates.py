"""用离线合成数据检验草稿和文件校验，不接触 GitHub 发布。"""

import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

import releases_json


def load_script(filename):
    spec = importlib.util.spec_from_file_location(filename, Path(__file__).with_name(filename))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


models = load_script("models-fetch.py")
TAG = "v1.2.3"
PART_TAG = "hanzhang-fixed-v1.0.0"
DIGEST = "a" * 64


class ReleaseGates(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.meta = self.root / TAG
        self.meta.mkdir()
        self.name = "yima-1.2.3-windows-x86_64-portable.zip"
        (self.meta / "SHA256SUMS").write_text(f"{DIGEST}  {self.name}\n", encoding="utf-8")
        (self.meta / "build-info.json").write_text(json.dumps({"commit": "b" * 40}))
        self.log = {"1.2.3": {"date": "2026-12-15", "channel": "stable", "notes": [], "mirrors": []}}
        self.draft = {"draft": True, "tag_name": TAG, "assets": [
            {"name": self.name, "browser_download_url": "https://github.com/example/repo/releases",
             "size": 123, "digest": f"sha256:{DIGEST}"},
        ]}

    def build(self, drafts, tag=TAG):
        return releases_json.build(self.log, drafts, "example/repo", self.root, tag)

    def test_only_current_draft_enters_signed_index(self):
        ignored = {"draft": True, "tag_name": "v1.2.4"}
        result = self.build([ignored, self.draft])
        self.assertEqual(len(result["releases"]), 1)
        self.assertEqual(result["releases"][0]["assets"][0]["sha256"], DIGEST)
        self.assertEqual(self.build([self.draft], None)["releases"], [])

    def test_missing_checksum_or_draft_blocks_before_signature(self):
        with self.assertRaisesRegex(ValueError, "draft not found"):
            self.build([])
        with self.assertRaisesRegex(ValueError, "exactly one draft"):
            self.build([{**self.draft, "draft": False}])
        (self.meta / "SHA256SUMS").unlink()
        with self.assertRaisesRegex(ValueError, "inconsistent digest"):
            self.build([self.draft])

    def test_mirror_parts_are_bounded_and_bound_to_archive(self):
        name = f"{PART_TAG}.tar.gz.part1"
        part = {"name": name, "bytes": 32, "sha256": DIGEST}
        manifest = {"tag": PART_TAG, "archive": {"bytes": 32, "sha256": DIGEST}, "parts": [part]}
        self.assertEqual(models.checked_parts(manifest, PART_TAG, DIGEST), [part])
        for parts in ([{**part, "name": "../bad"}], [{**part, "bytes": 1}], [part, part]):
            with self.assertRaises(ValueError):
                models.checked_parts({**manifest, "parts": parts}, PART_TAG, DIGEST)
        with self.assertRaises(ValueError):
            models.checked_parts(manifest, PART_TAG, "b" * 64)


if __name__ == "__main__":
    unittest.main()
