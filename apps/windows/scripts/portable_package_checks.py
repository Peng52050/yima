"""打包器回归测试：合成输入只用于验证归档流程，不可作为产品数据。"""

import gzip
import hashlib
import importlib.util
from pathlib import Path
import struct
import sys
import tomllib
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
from zipfile import ZipFile

spec = importlib.util.spec_from_file_location("package_portable", Path(__file__).with_name("package-portable.py"))
portable = importlib.util.module_from_spec(spec)
spec.loader.exec_module(portable)


def fake_pe(dll: bool, machine: int = 0x8664) -> bytes:
    data = bytearray(128)
    data[:2] = b"MZ"
    struct.pack_into("<I", data, 60, 64)
    data[64:68] = b"PE\0\0"
    struct.pack_into("<H", data, 68, machine)
    struct.pack_into("<HH", data, 86, 0x0002 | (0x2000 if dll else 0), 0x020B)
    return bytes(data)


class PortablePackageChecks(unittest.TestCase):
    def setUp(self):
        workspace = TemporaryDirectory()
        self.addCleanup(workspace.cleanup)
        self.root = Path(workspace.name)
        self.bins = self.root / "bins"
        self.output = self.root / "output"
        self.rel = self.root / "tools/release"
        for name in portable.BINARIES:
            self.write(f"bins/{name}", fake_pe(name.endswith(".dll")))
        self.write("tools/release/dicts.lock", b"base = sha dict.qj\nwubi = sha schemes/wubi86.qj\n")
        self.write("tools/release/models.lock", b"full = sha data/generated/full.qjm windows\n")
        for path in ("data/generated/dict.qj", "data/generated/schemes/wubi86.qj", "data/generated/full.qjm",
                     "assets/emoji/test.tsv", "assets/levels/test.tsv", "assets/stroke/LICENSE",
                     "LICENSE", "crates/bamboo-slip/LICENSE.md", "crates/bamboo-slip-i18n/LICENSE.md",
                     "crates/yima-render/LICENSE.md"):
            self.write(path)
        catalog = []
        for scheme in ("yima", "yima_yi", "yima_easy", "yima_easy_fixed3"):
            fields = f'id = "{scheme}"\ntype = "code"\n'
            catalog.append("[[scheme]]\n" + fields)
            descriptor = fields + 'table = "table.tsv"\n'
            if scheme == "yima_yi":
                descriptor += 'fixed3_table = "table-fixed3.tsv"\n'
            self.write(f"data/schemes/{scheme}/scheme.toml", descriptor.encode())
            self.write(f"data/schemes/{scheme}/table.tsv")
        self.write("data/schemes/schemes.toml", "".join(catalog).encode())
        self.write("data/schemes/yima_yi/table-fixed3.tsv")
        self.addCleanup(patch.stopall)
        patch.multiple(portable, ROOT=self.root, RELEASE=self.rel).start()

    def write(self, path, data=b"fixture"):
        target = self.root / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(data)

    def test_archives_locked_payload_without_overwriting(self):
        self.write("data/generated/unlocked.qj")
        self.write("user/secret.txt")
        archive_path = portable.package("0.2.1", self.bins, self.output)
        digest = portable.sha256(archive_path)
        with ZipFile(archive_path) as zipped:
            self.assertIsNone(zipped.testzip())
            self.assertEqual(zipped.read("VERSION").strip(), b"0.2.1")
            self.assertIn(b"  bin/yima_tsf.dll", zipped.read("SHA256SUMS"))
            self.assertNotIn("data/generated/unlocked.qj", zipped.namelist())
            self.assertNotIn("user/secret.txt", zipped.namelist())
        with self.assertRaises(FileExistsError):
            portable.package("0.2.1", self.bins, self.output)
        self.assertEqual(portable.sha256(archive_path), digest)

    def test_scheme_catalog_drives_the_portable_payload(self):
        self.write("data/schemes/yima/cache.tmp")
        p = self.root / "data/schemes/yima/scheme.toml"
        p.write_text(p.read_text().replace("table.tsv", "shipped.tsv"))
        self.write("data/schemes/yima/shipped.tsv", b"specified by descriptor")
        packed = portable.package("0.2.1", self.bins, self.output, unsigned_qa=True)
        with ZipFile(packed) as archive:
            prefix = "data/generated/schemes/"
            self.assertIn(prefix + "schemes.toml", archive.namelist())
            self.assertEqual(archive.read(prefix + "yima/shipped.tsv"), b"specified by descriptor")
            self.assertNotIn(prefix + "yima/table.tsv", archive.namelist())
            self.assertNotIn(prefix + "yima/cache.tmp", archive.namelist())

    def test_scheme_catalog_rejects_wrong_id_and_undeclared_scheme(self):
        schemes = self.root / "data/schemes"
        self.write("data/schemes/extra/scheme.toml")
        with self.assertRaisesRegex(ValueError, "目录.*不一致"):
            portable.bundled_scheme_files(schemes)
        (schemes / "extra/scheme.toml").unlink()
        p = schemes / "yima/scheme.toml"
        p.write_text(p.read_text().replace('id = "yima"', 'id = "wrong"'))
        with self.assertRaisesRegex(ValueError, "配置须匹配"):
            portable.bundled_scheme_files(schemes)

    def test_unsigned_qa_cannot_be_confused_with_release(self):
        candidate = portable.package("0.2.1", self.bins, self.output, unsigned_qa=True)
        self.assertTrue(candidate.name.endswith("-UNSIGNED-QA.zip"))
        with ZipFile(candidate) as archive:
            self.assertIn(b"Not a release", archive.read("QA-ONLY.txt"))
            self.assertIn(b"check = false", archive.read("user/config.toml"))
            self.assertIn("更新检查：关", archive.read("README-PORTABLE.txt").decode())

    def test_qa_can_omit_schemes_without_weakening_release_requirements(self):
        archive_path = portable.package("0.2.1", self.bins, self.output,
                                        unsigned_qa=True, without_schemes=True)
        self.assertTrue(archive_path.name.endswith("-UNSIGNED-QA-NO-SCHEMES.zip"))
        with ZipFile(archive_path) as archive:
            self.assertIn("data/generated/dict.qj", archive.namelist())
            self.assertIn("bin/YimaConfig.exe", archive.namelist())
            self.assertFalse(any(name.startswith(("data/schemes/", "data/generated/schemes/"))
                                 for name in archive.namelist()))
        with self.assertRaises(ValueError):
            portable.package("0.2.1", self.bins, self.output, without_schemes=True)

    def lock_base_fixture(self, staged=b"fixture"):
        packed = gzip.compress(staged, mtime=0)
        sha = hashlib.sha256(packed).hexdigest()
        self.write("target/release-data/dicts/base-v1.0.0.qjz", packed)
        base = f"base-v1.0.0 = {sha} dict.qj\n"
        self.write("tools/release/dicts.lock",
                   (base + "wubi = sha schemes/wubi86.qj\nextra = sha dicts/general.qj\n").encode())
        return base

    def test_minimal_qa_is_standalone_and_contains_only_allowlisted_files(self):
        base = self.lock_base_fixture()
        for absent in ("tools/release/models.lock", "data/generated/full.qjm",
                       "data/generated/schemes/wubi86.qj", "assets/emoji/test.tsv"):
            (self.root / absent).unlink()
        self.write("data/generated/dicts/general.qj")
        self.write("data/generated/accidental.qjm")
        self.write("user/secret.txt")
        argv = ["package-portable.py", "0.2.1", str(self.bins), str(self.output),
                "--unsigned-qa", "--minimal-qa"]
        with patch.object(sys, "argv", argv), patch.object(portable.subprocess, "run") as run:
            self.assertEqual(portable.main(), 0)
            run.assert_not_called()
        (archive_path,) = self.output.iterdir()
        self.assertTrue(archive_path.name.endswith("-UNSIGNED-QA-MINIMAL.zip"))
        with ZipFile(archive_path) as archive:
            self.assertEqual(
                set(archive.namelist()),
                {"LICENSE", "README-PORTABLE.txt", "QA-ONLY.txt", "SHA256SUMS", "VERSION", "logs/",
                 "bin/", "data/", "data/assets/", "data/generated/", "data/generated/dict.qj",
                 "licenses/", "licenses/dicts.lock", "licenses/bamboo-slip.md",
                 "licenses/bamboo-slip-i18n.md", "licenses/yima-render.md", "user/", "user/config.toml",
                 "user/schemes/", "user/dicts/", "user/reverse/", "user/fonts/", "user/themes/"}
                | set(portable.BINARIES.values()))
            self.assertEqual(archive.read("data/generated/dict.qj"), b"fixture")
            self.assertEqual(archive.read("licenses/dicts.lock").decode(), base)
            config = tomllib.loads(archive.read("user/config.toml").decode())
            self.assertIs(config["update"]["check"], False)
            self.assertEqual(config["model"], {"enabled": False, "static_lm": "off"})
            notes = archive.read("README-PORTABLE.txt").decode()
            self.assertIn("基础模型：关闭", notes)
            self.assertIn("未附带模型、附加词库", notes)
            self.assertIn("勿覆盖正式安装", notes)
            portable.verify_archive(archive, sorted(archive.namelist()))

    def test_minimal_qa_refuses_missing_or_unverified_base(self):
        self.lock_base_fixture()
        expected_file = self.root / "data/generated/dict.qj"
        expected_cache = self.root / "target/release-data/dicts/base-v1.0.0.qjz"
        expected_file.unlink()
        with self.assertRaisesRegex(ValueError, "缺少"):
            portable.package("0.2.1", self.bins, self.output, unsigned_qa=True, minimal_qa=True)
        self.write("data/generated/dict.qj", b"not the locked base")
        with self.assertRaisesRegex(ValueError, "实际内容不符"):
            portable.package("0.2.1", self.bins, self.output, unsigned_qa=True, minimal_qa=True)
        self.write("data/generated/dict.qj")
        expected_cache.write_bytes(gzip.compress(b"fixture", mtime=1))
        with self.assertRaisesRegex(ValueError, "锁定 SHA-256 不符"):
            portable.package("0.2.1", self.bins, self.output, unsigned_qa=True, minimal_qa=True)
        expected_cache.unlink()
        with self.assertRaisesRegex(ValueError, "缺少锁定"):
            portable.package("0.2.1", self.bins, self.output, unsigned_qa=True, minimal_qa=True)
        self.assertFalse(list(self.output.iterdir()))

    def test_migrated_minimal_qa_uses_only_the_new_verified_base_without_network(self):
        body = struct.pack("<HH", 1, 1) + b"fixture"
        locked = self.lock_base_fixture(b"QINGJIAN" + body)
        migrated = self.root / "candidate/dict.ym"
        self.write("candidate/dict.ym", b"YIMA\0\0\0\0" + body)
        arguments = ["package-portable.py", "0.2.1", str(self.bins), str(self.output),
                     "--unsigned-qa", "--minimal-qa", "--migrated-base", str(migrated)]
        with patch.object(sys, "argv", arguments), patch.object(portable.subprocess, "run") as run:
            self.assertEqual(portable.main(), 0)
            run.assert_not_called()
        (candidate,) = self.output.iterdir()
        self.assertTrue(candidate.name.endswith("-UNSIGNED-QA-MINIMAL-YIMA.zip"))
        with ZipFile(candidate) as archive:
            self.assertEqual(archive.read("data/generated/dict.ym"), migrated.read_bytes())
            self.assertNotIn("data/generated/dict.qj", archive.namelist())
            self.assertFalse(any(name.endswith(".qjm") for name in archive.namelist()))
            self.assertEqual(archive.read("licenses/dicts.lock").decode(), locked)
            self.assertIn("dict.ym", archive.read("README-PORTABLE.txt").decode())
            portable.verify_archive(archive, sorted(archive.namelist()))

    def test_migrated_minimal_rejects_changed_body_and_wrong_container_type(self):
        migrated = self.root / "candidate/dict.ym"
        wordlist = struct.pack("<HH", 1, 2) + b"wrong type"
        dictionary = struct.pack("<HH", 1, 1) + b"fixture"
        for source, target, error in ((wordlist, wordlist, "容器"),
                                      (dictionary, dictionary + b"tamper", "实际内容不符")):
            with self.subTest(error=error):
                self.lock_base_fixture(b"QINGJIAN" + source)
                self.write("candidate/dict.ym", b"YIMA\0\0\0\0" + target)
                with self.assertRaisesRegex(ValueError, error):
                    portable.package("0.2.1", self.bins, self.output, unsigned_qa=True,
                                     minimal_qa=True, migrated_base=migrated)
        self.assertFalse(list(self.output.iterdir()))
        with self.assertRaisesRegex(ValueError, "只允许"):
            portable.package("0.2.1", self.bins, self.output, migrated_base=migrated)

    def test_minimal_profile_cannot_drop_formal_data_or_signature(self):
        with self.assertRaisesRegex(ValueError, "正式发布"):
            portable.package("0.2.1", self.bins, self.output, minimal_qa=True)
        with self.assertRaisesRegex(ValueError, "不能再传"):
            portable.package("0.2.1", self.bins, self.output,
                             unsigned_qa=True, without_schemes=True, minimal_qa=True)
        argv = ["package-portable.py", "0.2.1", str(self.bins), str(self.output)]
        with patch.object(sys, "argv", argv), patch.object(portable.subprocess, "run") as run, \
                patch.object(portable, "verify_windows_signatures") as signature:
            self.assertEqual(portable.main(), 0)
            self.assertEqual(run.call_count, 2)
            self.assertTrue(run.call_args_list[0].args[0][1].endswith("dicts-fetch.py"))
            self.assertTrue(run.call_args_list[1].args[0][1].endswith("models-fetch.py"))
            signature.assert_called_once_with(self.bins)
        with ZipFile(self.output / "yima-0.2.1-windows-x86_64-portable.zip") as archive:
            self.assertIn("data/generated/full.qjm", archive.namelist())
            self.assertIn("data/generated/schemes/wubi86.qj", archive.namelist())
            for scheme in ("yima", "yima_yi", "yima_easy", "yima_easy_fixed3"):
                for name in ("scheme.toml", "table.tsv"):
                    self.assertIn(f"data/generated/schemes/{scheme}/{name}", archive.namelist())
            self.assertIn("data/generated/schemes/yima_yi/table-fixed3.tsv", archive.namelist())
            self.assertNotIn("QA-ONLY.txt", archive.namelist())
            self.assertNotIn("user/schemes/public/symbols.ymsym", archive.namelist())
            self.assertNotIn(b"check = false", archive.read("user/config.toml"))

    def test_configuration_summary_uses_the_packaged_settings(self):
        summary = portable.describe_portable({
            "general": {"theme": "example", "layout": "horizontal", "page_size": 5,
                        "page_keys": "[]", "glass_opacity": 72, "preedit": "both"},
            "model": {"enabled": False}, "update": {"check": False},
        }, "0.2.1", True)
        for text in ("example", "横排", "每页 5 项", "72%", "应用输入框及候选窗",
                     "未签名", "更新检查：关", "基础模型：随包章句"):
            self.assertIn(text, summary)

    def test_archive_checks_digest_not_only_zip_crc(self):
        filename = self.output / "wrong.zip"
        self.output.mkdir()
        with ZipFile(filename, "w") as archive:
            archive.writestr("SHA256SUMS", "0" * 64 + "  data.qj\n")
            archive.writestr("data.qj", b"wrong")
        with ZipFile(filename) as archive:
            with self.assertRaisesRegex(ValueError, "摘要不符"):
                portable.verify_archive(archive, ["SHA256SUMS", "data.qj"])

    def test_missing_dict_preserves_other_packages_and_leaves_no_partial(self):
        (self.root / "data/generated/dict.qj").unlink()
        self.write("output/previous.zip")
        with self.assertRaises(ValueError):
            portable.package("0.2.1", self.bins, self.output)
        self.assertEqual([p.name for p in self.output.iterdir()], ["previous.zip"])

    def test_wrong_architecture_or_characteristics_fails(self):
        self.write("bins/yima_tsf.dll", fake_pe(True, machine=0x014C))
        with self.assertRaisesRegex(ValueError, "PE32"):
            portable.package("0.2.1", self.bins, self.output)
        self.write("bins/yima_tsf.dll", fake_pe(False))
        with self.assertRaisesRegex(ValueError, "EXE/DLL"):
            portable.package("0.2.1", self.bins, self.output)
        self.assertFalse(list(self.output.iterdir()))

    def test_lock_path_traversal_fails(self):
        self.write("tools/release/dicts.lock", b"bad = sha ../outside\n")
        with self.assertRaisesRegex(ValueError, "路径越界"):
            portable.package("0.2.1", self.bins, self.output)
        self.assertFalse(list(self.output.iterdir()))


if __name__ == "__main__":
    unittest.main()
