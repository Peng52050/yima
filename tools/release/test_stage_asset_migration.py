import gzip
import hashlib
import io
import json
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path


class AssetMigrationTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.work = Path(self.temp.name)
        self.root = self.work / "repo"
        scripts = self.root / "tools/release"
        scripts.mkdir(parents=True)
        self.cli = scripts / "stage-asset-migration.py"
        shutil.copyfile(Path(__file__).with_name(self.cli.name), self.cli)
        self.output = self.work / "candidate"
        self.original = self.container(b"QINGJIAN", 1)
        self.base = self.root / "target/release-data/dicts/base-test.qjz"
        self.base.parent.mkdir(parents=True)
        self.base.write_bytes(gzip.compress(self.original))
        self.model = self.root / "target/release-data/models/zhangju-test.tar.gz"
        self.model.parent.mkdir()
        with tarfile.open(self.model, "w:gz") as tar:
            body = self.container(b"YIMA\0\0\0\0", 9)
            info = tarfile.TarInfo("upstream/different-model-name.qjm")
            info.size = len(body)
            tar.addfile(info, io.BytesIO(body))
        self.dict_lock = scripts / "dicts.lock"
        self.model_lock = scripts / "models.lock"
        self.update_locks()
        self.installed = self.root / "data/generated/dict.qj"
        self.installed.parent.mkdir(parents=True)
        self.installed.write_bytes(self.original)

    @staticmethod
    def container(magic, kind):
        metadata = b'name = "migration test"\n'
        return (struct.pack("<8sHHI16s", magic, 1, kind, 1, bytes(16))
                + struct.pack("<4sIQQ", b"META", 0, 56, len(metadata)) + metadata)

    def update_locks(self, name="dict.qj"):
        self.dict_lock.write_text(f"base-test = {self.sha(self.base)} {name}\n")
        self.model_lock.write_text(
            f"zhangju-test = {self.sha(self.model)} data/generated/zhangju-full.qjm windows linux\n"
            f"skip-android = {'0' * 64} data/generated/zhangju-lite.qjm android\n"
        )

    @staticmethod
    def sha(path):
        return hashlib.sha256(path.read_bytes()).hexdigest()

    def command(self, action, ok=True, output=None):
        result = subprocess.run([sys.executable, str(self.cli), action, "--platform", "windows",
                                 "--output", str(output or self.output)],
                                capture_output=True, text=True, timeout=30)
        if ok:
            self.assertEqual(result.returncode, 0, result.stderr)
        else:
            self.assertNotEqual(result.returncode, 0, result.stdout)
        return result

    def test_roundtrip_and_locks_unchanged(self):
        before = [self.sha(p) for p in (self.dict_lock, self.model_lock, self.base, self.model)]
        self.command("stage")
        self.command("verify")
        converted = self.output / "data/generated/dict.ym"
        self.assertEqual(converted.read_bytes(), b"YIMA\0\0\0\0" + self.original[8:])
        self.assertTrue((self.output / "data/generated/zhangju-full.ymm").is_file())
        self.assertFalse((self.output / "data/generated/zhangju-lite.ymm").exists())
        manifest = json.loads((self.output / "migration-manifest.json").read_bytes())
        self.assertEqual(manifest["state"], "unsigned-review-only")
        self.assertEqual(manifest["assets"][0]["candidate_sha256"], self.sha(converted))
        self.assertEqual(self.installed.read_bytes(), self.original)
        self.assertEqual(before, [self.sha(p) for p in (self.dict_lock, self.model_lock, self.base, self.model)])

    def test_rejects_inplace_existing_lock_path_traversal_and_bad_archive(self):
        self.command("stage", ok=False, output=self.root / "data/generated/new")
        self.output.mkdir()
        sentinel = self.output / "keep.txt"
        sentinel.write_bytes(b"do not overwrite")
        self.command("stage", ok=False)
        self.assertEqual(sentinel.read_bytes(), b"do not overwrite")
        self.update_locks("../dict.qj")
        self.command("stage", ok=False, output=self.work / "other")
        self.assertFalse((self.work / "other").exists())
        self.update_locks()
        self.base.write_bytes(b"unexpected replacement")
        self.command("stage", ok=False, output=self.work / "corrupt")
        self.assertFalse((self.work / "corrupt/migration-manifest.json").exists())

    def test_verified_inventory_and_locked_bytes_not_self_reported(self):
        self.command("stage")
        converted = self.output / "data/generated/dict.ym"
        original = converted.read_bytes()
        converted.write_bytes(original[:-1] + b" ")
        manifest_file = self.output / "migration-manifest.json"
        manifest = json.loads(manifest_file.read_bytes())
        manifest["assets"][0]["candidate_sha256"] = self.sha(converted)
        manifest_file.write_text(json.dumps(manifest))
        self.command("verify", ok=False)
        converted.write_bytes(original)
        self.command("verify", ok=False)
        (self.output / "untracked.ym").write_bytes(b"out-of-plan")
        self.command("verify", ok=False)

    def test_valid_archive_wrong_container_rejected(self):
        self.base.write_bytes(gzip.compress(self.container(b"QINGJIAN", 9)))
        self.update_locks()
        self.command("stage", ok=False)
        self.assertFalse((self.output / "migration-manifest.json").exists())


if __name__ == "__main__":
    unittest.main()
