"""Verify Windows installer migration path coverage without building an installer."""

import importlib.util
from pathlib import Path, PureWindowsPath
import re
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
MIGRATION = Path(__file__).with_name("stage-asset-migration.py")
SPEC = importlib.util.spec_from_file_location("asset_migration", MIGRATION)
MOD = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = MOD
SPEC.loader.exec_module(MOD)

ENTRY = re.compile(
    r'^Source: "\{#(?P<root>Repo|ReviewMigratedRoot)\}\\(?P<file>data\\generated\\[^"]+)";'
    r'\s+DestDir: "\{app\}\\(?P<dest>[^"]+)"; Flags: ignoreversion$'
)


def select_script(text, review):
    """Interpret only the explicitly allowed migration branches; other directives remain intact."""
    enabled = [True]
    opened = []
    lines = []
    for line in text.splitlines():
        s = line.strip()
        if s.startswith(("#ifdef ", "#ifndef ")):
            kind, name = s.split(maxsplit=1)
            migration = name == "ReviewMigratedRoot"
            opened.append(migration)
            enabled.append((review == (kind == "#ifdef")) if migration else True)
        elif s == "#else":
            if opened[-1]:
                enabled[-1] = not enabled[-1]
        elif s == "#endif":
            enabled.pop()
            opened.pop()
        elif all(enabled):
            lines.append(line)
    if opened:
        raise AssertionError("unterminated installer conditional")
    return lines


def asset_mapping(lines, expected_root):
    mapping = {}
    for line in lines:
        source_field = line.partition(";")[0]
        folder = chr(92).join(("", "data", "generated", ""))
        if not any(source_field.startswith(f'Source: "{{#{root}}}{folder}')
                   for root in ("Repo", "ReviewMigratedRoot")):
            continue
        m = ENTRY.fullmatch(line)
        if not m or m["root"] != expected_root:
            raise AssertionError(f"unreviewed source or root: {line}")
        source = PureWindowsPath(m["file"])
        target = PureWindowsPath(m["dest"]) / source.name
        key = source.as_posix()
        if key in mapping:
            raise AssertionError(f"duplicate installer source: {key}")
        mapping[key] = target.as_posix()
    return mapping


class WindowsLayout(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.script = (ROOT / "apps/windows/installer/yima.iss").read_text(encoding="utf-8-sig")
        cls.build = (ROOT / "apps/windows/installer/build.ps1").read_text(encoding="utf-8-sig")
        cls.assets, _ = MOD.assets(ROOT, "windows")

    def test_all_locked_resources_install_at_the_expected_new_paths(self):
        mapped = asset_mapping(select_script(self.script, True), "ReviewMigratedRoot")
        expected = {a.migrated.as_posix() for a in self.assets}
        self.assertEqual(len(expected), 12)
        self.assertEqual(mapped, {f: f for f in expected})
        self.assertNotIn("*", "".join(mapped))

    def test_default_is_still_the_legacy_release_layout(self):
        mapped = asset_mapping(select_script(self.script, False), "Repo")
        expected = {a.installed.as_posix() for a in self.assets}
        expected.remove("data/generated/codes/stroke.qj")
        expected.add("data/generated/codes/*.qj")
        self.assertEqual(mapped, {f: f for f in expected})
        self.assertIn("OutputBaseFilename=yima-{#AppVersion}-windows-x86_64-setup",
                      select_script(self.script, False))

    def test_review_mode_cannot_predelete_legacy_resources_or_match_release_names(self):
        review = select_script(self.script, True)
        self.assertNotIn("[InstallDelete]", review)
        self.assertIn(r"OutputDir={#Repo}\target\installer\migration-review", review)
        self.assertIn(
            "OutputBaseFilename=review-only-yima-{#AppVersion}-windows-x86_64-MIGRATION-UNSIGNED", review
        )
        self.assertIn("[InstallDelete]", select_script(self.script, False))

    def test_explicit_review_verifies_twice_and_cannot_sign_or_reuse_a_build(self):
        self.assertEqual(self.build.count("& python @reviewVerifyArgs"), 2)
        self.assertIn("if ($Sign -or $SkipBuild)", self.build)
        self.assertIn("test_windows_migration_layout.py", self.build)
        self.assertIn("'verify', '--platform', 'windows', '--output', $ReviewMigratedRoot", self.build)
        self.assertIn('"--define=ReviewMigratedRoot=$ReviewMigratedRoot"', self.build)
        self.assertLess(self.build.rfind("& python @reviewVerifyArgs"), self.build.index("& $iscc @issArgs"))

    def test_wrong_destination_and_duplicate_are_not_equivalent(self):
        review = select_script(self.script, True)
        matching = next(line for line in review if r"\data\generated\dict.ym" in line)
        wrong = [s.replace(r'DestDir: "{app}\data\generated"', r'DestDir: "{app}\wrong"')
                 if s == matching else s for s in review]
        self.assertNotEqual(asset_mapping(review, "ReviewMigratedRoot"),
                            asset_mapping(wrong, "ReviewMigratedRoot"))
        with self.assertRaisesRegex(AssertionError, "duplicate installer source"):
            asset_mapping(review + [matching], "ReviewMigratedRoot")


if __name__ == "__main__":
    unittest.main()
