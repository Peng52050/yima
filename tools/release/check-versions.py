#!/usr/bin/env python3
"""从 Cargo 解析后的工作区元数据校验发版号，兼容 version.workspace。"""

import argparse
import json
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
PLATFORMS = {
    "macos": ("yima-macos", "yima-settings"),
    "windows": ("yima-windows-launcher", "yima-windows-server", "yima-windows-tsf",
                "yima-windows-settings", "yima-settings"),
    "linux": ("yima-linux-server", "yima-linux-ibus", "yima-settings"),
    "android": ("yima-android",),
    "clipboard": ("yima-clipboard-app",),
}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("version")
    parser.add_argument("platforms", choices=tuple(PLATFORMS), nargs="+")
    args = parser.parse_args()
    if not re.fullmatch(r"(?:0|[1-9]\d*)(?:\.(?:0|[1-9]\d*)){2}"
                        r"(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?", args.version) or re.search(
                            r"(?:^|[.-])dev(?:[.-]|$)", args.version
                        ):
        parser.error("版本需为不含 dev 的 SemVer")
    result = subprocess.run(
        ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"],
        cwd=ROOT, check=True, capture_output=True, text=True, encoding="utf-8",
    )
    workspace = json.loads(result.stdout)
    members = set(workspace["workspace_members"])
    versions = {package["name"]: package["version"] for package in workspace["packages"]
                if package["id"] in members}
    selected = dict.fromkeys(name for platform in args.platforms for name in PLATFORMS[platform])
    errors = [f"{name}: {versions.get(name, '不在工作区中')}（预期 {args.version}）"
              for name in selected if versions.get(name) != args.version]
    if errors:
        print("\n".join(errors), file=sys.stderr)
        return 1
    print(f"{args.version}: {', '.join(selected)}")
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except subprocess.CalledProcessError as error:
        print(error.stderr or str(error), file=sys.stderr)
        sys.exit(error.returncode or 1)
