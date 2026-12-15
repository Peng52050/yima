"""Regression checks for the unsigned Windows QA delta (synthetic payloads)."""

import importlib.util
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from zipfile import ZipFile

from portable_package_checks import fake_pe

spec = importlib.util.spec_from_file_location("package_qa_delta", Path(__file__).with_name("package-qa-delta.py"))
delta_tool = importlib.util.module_from_spec(spec)
spec.loader.exec_module(delta_tool)


class QaDeltaChecks(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.bins = self.root / "bins"
        self.bins.mkdir()
        self.dictionary = self.root / "dict.qj"
        self.dictionary.write_bytes(b"dict")
        self.base = self.root / "baseline.zip"
        self.out = self.root / "delta.zip"
        with ZipFile(self.base, "x") as archive:
            archive.writestr("VERSION", "0.2.1\n")
            archive.writestr("QA-ONLY.txt", "not a release")
            archive.writestr("user/config.toml", "[update]\ncheck = false\n")
            archive.writestr(delta_tool.BASE_DICT, self.dictionary.read_bytes())
            archive.writestr("data/generated/zhangju-full.qjm", b"optional")
            for name, path in delta_tool.PORTABLE.BINARIES.items():
                binary = fake_pe(name.endswith(".dll"))
                (self.bins / name).write_bytes(binary)
                archive.writestr(path, binary)
        self.sha = delta_tool.PORTABLE.sha256(self.base)

    def pack(self, sha=None):
        return delta_tool.delta(self.base, sha or self.sha, self.bins, self.dictionary, self.out)

    def test_no_change_keeps_only_empty_directories(self):
        self.assertEqual(self.pack(), [])
        with ZipFile(self.out) as archive:
            self.assertEqual(set(archive.namelist()), set(delta_tool.DIRS))
            self.assertTrue(all(i.is_dir() and i.file_size == 0 for i in archive.infolist()))

    def test_only_changed_candidates_are_included_and_overlay_matches(self):
        self.dictionary.write_bytes(b"new dict")
        (self.bins / "YimaConfig.exe").write_bytes(fake_pe(False) + b"new")
        self.assertEqual(self.pack(), ["bin/YimaConfig.exe", "data/generated/dict.qj"])
        with ZipFile(self.out) as archive, ZipFile(self.base) as baseline:
            self.assertEqual({n for n in archive.namelist() if not n.endswith("/")},
                             {"bin/YimaConfig.exe", "data/generated/dict.qj", "README-QA-DELTA.txt"})
            combined = self.root / "combined"
            baseline.extractall(combined)
            archive.extractall(combined)
            self.assertEqual((combined / "data/generated/dict.qj").read_bytes(), b"new dict")
            self.assertEqual((combined / "bin/YimaConfig.exe").read_bytes(), fake_pe(False) + b"new")
            self.assertEqual((combined / "bin/YimaServer.exe").read_bytes(), fake_pe(False))
            self.assertEqual((combined / "data/generated/zhangju-full.qjm").read_bytes(), b"optional")
            self.assertIn(self.sha, archive.read("README-QA-DELTA.txt").decode())

    def set_baseline_dictionary(self, path, payload):
        replacement = self.base.with_suffix(".next")
        with ZipFile(self.base) as before, ZipFile(replacement, "x") as after:
            for name in before.namelist():
                if name not in (delta_tool.BASE_DICT, delta_tool.BASE_DICT_V2):
                    after.writestr(name, before.read(name))
            after.writestr(path, payload)
        replacement.replace(self.base)
        self.sha = delta_tool.PORTABLE.sha256(self.base)

    def test_new_path_is_included_even_when_old_path_holds_identical_bytes(self):
        payload = b"YIMA\x00\x00\x00\x00dict"
        self.set_baseline_dictionary(delta_tool.BASE_DICT, payload)
        self.dictionary = self.root / "dict.ym"
        self.dictionary.write_bytes(payload)
        self.assertEqual(self.pack(), [delta_tool.BASE_DICT_V2])
        with ZipFile(self.out) as archive, ZipFile(self.base) as baseline:
            self.assertEqual(archive.read(delta_tool.BASE_DICT_V2), baseline.read(delta_tool.BASE_DICT))
            self.assertNotIn(delta_tool.BASE_DICT, archive.namelist())
            self.assertIn(delta_tool.BASE_DICT_V2, archive.read("README-QA-DELTA.txt").decode())

    def test_new_path_with_same_hash_is_omittable_only_from_new_baseline(self):
        payload = b"YIMA\x00\x00\x00\x00dict"
        self.set_baseline_dictionary(delta_tool.BASE_DICT_V2, payload)
        self.dictionary = self.root / "dict.ym"
        self.dictionary.write_bytes(payload)
        self.assertEqual(self.pack(), [])

    def test_old_delta_cannot_override_preferred_new_dictionary(self):
        self.set_baseline_dictionary(delta_tool.BASE_DICT_V2, b"YIMA\x00\x00\x00\x00dict")
        with self.assertRaisesRegex(ValueError, "优先加载"):
            self.pack()
        self.assertFalse(self.out.exists())

    def test_new_extension_cannot_disguise_missing_container_header(self):
        self.dictionary = self.root / "dict.ym"
        self.dictionary.write_bytes(b"QINGJIANold")
        with self.assertRaisesRegex(ValueError, "YIMA"):
            self.pack()
        self.assertFalse(self.out.exists())

    def test_bad_baseline_and_binaries_are_rejected_without_partial_output(self):
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            self.pack("0" * 64)
        (self.bins / "yima_tsf.dll").write_bytes(fake_pe(True, machine=0x014C))
        with self.assertRaisesRegex(ValueError, "PE32"):
            self.pack()
        self.assertFalse(self.out.exists())

    def test_does_not_overwrite_output(self):
        self.out.write_bytes(b"existing")
        with self.assertRaises(FileExistsError):
            self.pack()
        self.assertEqual(self.out.read_bytes(), b"existing")


if __name__ == "__main__":
    unittest.main()
