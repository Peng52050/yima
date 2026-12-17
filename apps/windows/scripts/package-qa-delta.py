#!/usr/bin/env python3
"""Package changed Windows QA binaries and the base dictionary; keep other folders empty."""

from __future__ import annotations

import argparse
import hashlib
import importlib.util
import os
from pathlib import Path
import re
import shutil
import tempfile
import tomllib
from zipfile import ZIP_DEFLATED, BadZipFile, ZipFile, ZipInfo

HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location("portable_package", HERE / "package-portable.py")
PORTABLE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(PORTABLE)
BASE_DICT = "data/generated/dict.qj"
BASE_DICT_V2 = "data/generated/dict.ym"
DIRS = (
    "bin/", "data/", "data/assets/", "data/assets/emoji/", "data/assets/levels/",
    "data/assets/stroke/", "data/generated/", "data/generated/codes/",
    "data/generated/dicts/", "data/generated/schemes/", "data/schemes/", "logs/",
    "user/", "user/dicts/", "user/fonts/", "user/models/", "user/reverse/",
    "user/schemes/", "user/themes/",
)


def delta(baseline: Path, baseline_sha256: str, release_dir: Path, dictionary: Path,
          output: Path) -> list[str]:
    if PORTABLE.sha256(baseline) != baseline_sha256:
        raise ValueError("基线 ZIP 的 SHA-256 不符")
    sources = {target: release_dir / filename for filename, target in PORTABLE.BINARIES.items()}
    suffix = dictionary.suffix.lower()
    if suffix not in (".qj", ".ym"):
        raise ValueError("全拼词库必须使用 .qj 或 .ym 扩展名")
    dict_target = BASE_DICT_V2 if suffix == ".ym" else BASE_DICT
    sources[dict_target] = dictionary
    for source in sources.values():
        if source.is_symlink() or not source.is_file() or source.stat().st_size == 0:
            raise ValueError(f"缺失或无效的验收文件：{source}")
        if source.suffix in (".exe", ".dll"):
            PORTABLE.check_pe(source, source.suffix == ".dll")
    if dict_target == BASE_DICT_V2:
        with dictionary.open("rb") as stream:
            if stream.read(8) != b"YIMA\x00\x00\x00\x00":
                raise ValueError(".ym 全拼词库缺少 YIMA 容器头")
    old, current = {}, {name: PORTABLE.sha256(path) for name, path in sources.items()}
    with ZipFile(baseline) as original:
        if (len(set(original.namelist())) != len(original.namelist())
                or "QA-ONLY.txt" not in original.namelist()
                or not re.fullmatch(rb"[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?",
                                    original.read("VERSION").strip())
                or tomllib.loads(original.read("user/config.toml").decode())["update"]["check"] is not False):
            raise ValueError("基线不是预期的未签名 QA ZIP")
        baseline_files = {entry.filename for entry in original.infolist() if not entry.is_dir()}
        if not {BASE_DICT, BASE_DICT_V2} & baseline_files:
            raise ValueError("基线 ZIP 缺少全拼词库")
        if dict_target == BASE_DICT and BASE_DICT_V2 in baseline_files:
            raise ValueError("基线含优先加载的 .ym；不能靠覆盖 .qj 回退，请改用 .ym 或独立验收包")
        for name in sources:
            if name == BASE_DICT_V2 and name not in baseline_files:
                # 旧包即使在 .qj 中已有相同字节，也没有新路径，不能省略。
                old[name] = None
                continue
            with original.open(name) as stream:
                old[name] = hashlib.file_digest(stream, "sha256").hexdigest()
    changed = [name for name in sorted(sources) if old[name] != current[name]]
    if output.exists() or output.is_symlink():
        raise FileExistsError(f"不覆盖已有验收包：{output}")
    output.parent.mkdir(parents=True, exist_ok=True)
    work_temp = os.environ.get("YIMA_WORK_TEMP")
    temp_parent = Path(work_temp) if work_temp else output.parent
    temp_parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=temp_parent, prefix=".yima-delta-") as td:
        partial = Path(td) / output.name
        with ZipFile(partial, "x", compression=ZIP_DEFLATED, compresslevel=9) as archive:
            for name in sorted(DIRS):
                info = ZipInfo(name)
                info.external_attr = (0o40755 << 16) | 0x10
                archive.writestr(info, b"")
            for name in changed:
                archive.write(sources[name], name)
            if changed:
                notes = (
                    "未签名 Windows x64 验收增量包，不能独立运行。\n"
                    "关闭输入法后，复制指定基线的解压目录，只在副本里覆盖。保留原目录及用户数据。\n"
                    f"基线 ZIP：{baseline.name}\n基线 ZIP SHA-256：{baseline_sha256}\n\n"
                    "合并后运行组件和全拼词库的 SHA-256：\n"
                    + "".join(f"{current[name]}  {name}\n" for name in sorted(current))
                )
                archive.writestr("README-QA-DELTA.txt", notes)
        with ZipFile(partial) as archive:
            files = [i.filename for i in archive.infolist() if not i.is_dir()]
            if files != changed + (["README-QA-DELTA.txt"] if changed else []):
                raise ValueError("验收 ZIP 文件清单不符")
            if {i.filename for i in archive.infolist() if i.is_dir()} != set(DIRS):
                raise ValueError("验收 ZIP 目录清单不符")
            for name in changed:
                with archive.open(name) as stream:
                    if hashlib.file_digest(stream, "sha256").hexdigest() != current[name]:
                        raise ValueError(f"验收 ZIP 摘要不符：{name}")
        # Move within the same filesystem. POSIX hard-links avoid overwriting a racing output.
        if os.name == "nt":
            if partial.drive.lower() == output.drive.lower():
                partial.rename(output)
            else:
                shutil.move(str(partial), str(output))
        else:
            try:
                os.link(partial, output)
            except OSError:
                shutil.move(str(partial), str(output))
    return changed


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("baseline_sha256")
    parser.add_argument("release_dir", type=Path)
    parser.add_argument("dictionary", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    try:
        changed = delta(args.baseline, args.baseline_sha256, args.release_dir, args.dictionary, args.output)
    except (OSError, ValueError, KeyError, BadZipFile) as exc:
        parser.exit(1, f"打包中止：{exc}\n")
    print(f"{PORTABLE.sha256(args.output)}  {args.output.name}")
    print(" ".join(changed) if changed else "无文件变化，只保留目录")


if __name__ == "__main__":
    main()
