#!/usr/bin/env python3
"""Stage locked dictionary/model migrations outside the checkout (offline and unsigned)."""

from __future__ import annotations

import argparse
import contextlib
import gzip
import hashlib
import json
import os
import re
import struct
import sys
import tarfile
from dataclasses import dataclass
from pathlib import Path, PurePosixPath

ROOT = Path(__file__).resolve().parents[2]
NEW_MAGIC = b"YIMA\0\0\0\0"
OLD_MAGIC = b"QINGJIAN"
BLOCK = 1 << 20
PLATFORMS = ("windows", "macos", "linux", "android")
MANIFEST = "migration-manifest.json"


@dataclass(frozen=True)
class Asset:
    group: str
    tag: str
    archive_sha: str
    installed: PurePosixPath

    @property
    def migrated(self):
        return self.installed.with_suffix(".ym" if self.group == "dicts" else ".ymm")

    def archive(self, cache):
        ext = ".qjz" if self.group == "dicts" else ".tar.gz"
        return cache / self.group / (self.tag + ext)


def digest(file):
    sha = hashlib.sha256()
    for chunk in iter(lambda: file.read(BLOCK), b""):
        sha.update(chunk)
    return sha.hexdigest()


def assets(root, platform):
    seen = set()
    found = []
    locks = {}
    for group, suffix in (("dicts", ".qj"), ("models", ".qjm")):
        data = (root / "tools/release" / (group + ".lock")).read_bytes()
        locks[group] = hashlib.sha256(data).hexdigest()
        for line_no, line in enumerate(data.decode("utf-8").splitlines(), 1):
            if not (line := line.strip()) or line.startswith("#"):
                continue
            tag, sep, rest = line.partition("=")
            tag = tag.strip()
            pieces = rest.split()
            if not sep or not re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9._-]*", tag) or len(pieces) < 2:
                raise ValueError(f"{group}.lock:{line_no}: malformed lock entry")
            sha, name, *platforms = pieces
            parts = name.split("/")
            if (not re.fullmatch(r"[0-9a-f]{64}", sha)
                or any(not re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9._-]*", p) for p in parts)
                or not name.endswith(suffix)
                or (group == "dicts" and platforms)
                or any(p not in PLATFORMS for p in platforms)):
                raise ValueError(f"{group}.lock:{line_no}: unsafe or unsupported lock entry")
            if group == "dicts":
                parts = ["data", "generated", *parts]
            elif len(parts) < 3 or parts[:2] not in (["data", "generated"], ["data", "models"]):
                raise ValueError(f"{group}.lock:{line_no}: model path outside product assets")
            if platforms and platform not in platforms:
                continue
            candidate = Asset(group, tag, sha, PurePosixPath(*parts))
            key = candidate.migrated.as_posix().casefold()
            if key in seen:
                raise ValueError(f"duplicate destination: {candidate.migrated}")
            seen.add(key)
            found.append(candidate)
    if not found or not any(a.installed.as_posix() == "data/generated/dict.qj" for a in found):
        raise ValueError("base pinyin dictionary is missing from locks")
    return found, locks


@contextlib.contextmanager
def archive_payload(cache, asset):
    # Hash and decode the same opened archive; never extract archive paths.
    path = asset.archive(cache)
    with path.open("rb") as packed:
        if digest(packed) != asset.archive_sha:
            raise ValueError(f"{asset.tag}: cache SHA-256 differs from lock")
        packed.seek(0)
        if asset.group == "dicts":
            with gzip.GzipFile(fileobj=packed) as payload:
                yield payload
        else:
            with tarfile.open(fileobj=packed, mode="r:gz") as archive:
                members = [m for m in archive.getmembers() if m.isfile()]
                exact = [m for m in members if PurePosixPath(m.name).name == asset.installed.name]
                chosen = exact or [m for m in members if PurePosixPath(m.name).suffix == ".qjm"]
                if len(chosen) != 1:
                    raise ValueError(f"{asset.tag}: missing or ambiguous model member")
                with archive.extractfile(chosen[0]) as payload:
                    yield payload


def inspect_container(file, asset):
    size = file.seek(0, 2)
    file.seek(0)
    header = file.read(32)
    if len(header) != 32:
        raise ValueError(f"{asset.tag}: truncated container header")
    magic, version, kind, count, _ = struct.unpack("<8sHHI16s", header)
    allowed = {1, 3, 4, 5, 7, 8} if asset.group == "dicts" else {2, 6, 9}
    if magic != NEW_MAGIC or version != 1 or kind not in allowed or not 1 <= count <= 4096:
        raise ValueError(f"{asset.tag}: unexpected magic, version, kind or section count")
    end_table = 32 + count * 24
    if end_table > size:
        raise ValueError(f"{asset.tag}: truncated section directory")
    sections = {}
    for _ in range(count):
        tag, _, start, length = struct.unpack("<4sIQQ", file.read(24))
        if tag in sections or start < end_table or start % 8 or start + length > size:
            raise ValueError(f"{asset.tag}: malformed container section")
        sections[tag] = (start, length)
    nonempty = sorted((start, start + length) for start, length in sections.values() if length)
    if any(a[1] > b[0] for a, b in zip(nonempty, nonempty[1:])):
        raise ValueError(f"{asset.tag}: overlapping container sections")
    start, length = sections.get(b"META", (0, 0))
    if not 0 < length <= BLOCK:
        raise ValueError(f"{asset.tag}: missing or oversized metadata")
    file.seek(start)
    file.read(length).decode("utf-8")
    return kind


def compare_or_copy(cache, output, asset, create):
    path = output / asset.migrated
    if not create and (path.is_symlink() or not path.is_file() or path.resolve() != path):
        raise ValueError(f"{asset.tag}: candidate is missing or traverses a symlink")
    if create:
        path.parent.mkdir(parents=True, exist_ok=True)
    old_sha = hashlib.sha256()
    new_sha = hashlib.sha256()
    with archive_payload(cache, asset) as payload, path.open("x+b" if create else "rb") as dest:
        prefix = payload.read(8)
        if prefix not in (NEW_MAGIC, OLD_MAGIC):
            raise ValueError(f"{asset.tag}: unsupported source magic")
        old_sha.update(prefix)

        def compare_or_write(chunk):
            new_sha.update(chunk)
            if create:
                dest.write(chunk)
            elif dest.read(len(chunk)) != chunk:
                raise ValueError(f"{asset.tag}: candidate differs from locked payload")
        compare_or_write(NEW_MAGIC)
        size = len(NEW_MAGIC)
        for chunk in iter(lambda: payload.read(BLOCK), b""):
            old_sha.update(chunk)
            compare_or_write(chunk)
            size += len(chunk)
        if not create and dest.read(1):
            raise ValueError(f"{asset.tag}: extra candidate bytes")
        kind = inspect_container(dest, asset)
    return {
        "tag": asset.tag, "kind": kind, "archive_sha256": asset.archive_sha,
        "source": asset.installed.as_posix(), "source_sha256": old_sha.hexdigest(),
        "candidate": asset.migrated.as_posix(), "candidate_sha256": new_sha.hexdigest(),
        "source_magic_hex": prefix.hex(), "size": size,
    }


def run(root, cache, platform, output, create):
    # A candidate can never replace the checkout, package data, or upstream lock/cache.
    if output.is_symlink():
        raise ValueError("output must not be a symlink")
    output = output.resolve()
    if output.is_relative_to(cache) or cache.is_relative_to(output):
        raise ValueError("output must not overlap the source cache")
    if output.is_relative_to(root) or root.is_relative_to(output):
        raise ValueError("output must be outside the checkout and must not contain it")
    selected, locks = assets(root, platform)
    if create:
        output.mkdir()  # refuse even an existing empty directory
    else:
        if not output.is_dir():
            raise ValueError("candidate directory not found")
        expected = {MANIFEST, *(a.migrated.as_posix() for a in selected)}
        present = {p.relative_to(output).as_posix()
                   for p in output.rglob("*") if p.is_symlink() or not p.is_dir()}
        if present != expected or (output / MANIFEST).is_symlink():
            raise ValueError("candidate directory does not match the expected locked inventory")
    manifest = {
        "schema": 1, "platform": platform, "state": "unsigned-review-only",
        "lock_sha256": locks,
        "assets": [compare_or_copy(cache, output, a, create) for a in selected],
    }
    manifest_bytes = (json.dumps(manifest, ensure_ascii=False, indent=2) + "\n").encode("utf-8")
    if create:
        # A failed stage never leaves an apparently valid manifest; use a new directory to retry.
        with (output / MANIFEST).open("xb") as file:
            file.write(manifest_bytes)
    elif (output / MANIFEST).read_bytes() != manifest_bytes:
        raise ValueError("recorded candidate manifest differs from the locked recomputation")
    return len(selected)


def default_cache() -> Path:
    if env := os.environ.get("YIMA_RELEASE_DATA_DIR"):
        return Path(env)
    if (ROOT / "Cargo.toml").is_file() and os.name == "nt":
        import shutil
        primary = Path(r"D:\ProgramData\.Temp")
        try:
            if shutil.disk_usage(primary.anchor).free >= (2 << 30):
                return primary / "yima-release-data"
        except OSError:
            pass
        return Path(r"E:\ProgramData\.Temp\yima-release-data")
    return ROOT / "target/release-data"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("stage", "verify"))
    parser.add_argument("--platform", required=True, choices=PLATFORMS)
    parser.add_argument("--output", required=True, type=Path,
                        help="absolute or relative path outside the checkout; stage refuses existing paths")
    parser.add_argument("--cache", type=Path, default=default_cache(),
                        help="read-only cache containing dicts/ and models/")
    options = parser.parse_args()
    try:
        count = run(ROOT, options.cache.resolve(), options.platform, options.output, options.action == "stage")
    except (OSError, ValueError, EOFError, tarfile.TarError, struct.error) as exc:
        print(f"asset migration failed: {exc}", file=sys.stderr)
        return 1
    print(f"{count} assets {options.action} OK (unsigned review only; no checkout or lock changes)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
