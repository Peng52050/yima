#!/usr/bin/env python3
"""Compare a trusted upstream Rime exact-key snapshot with Yima's offline inspector.

This check never tests contextual scoring or enables a model.
"""
import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys

PINNED_REF = "57d18b9f58e5284bd891d559f6bdd16cf60341e9"
HEADER = "# librime-octagram " + PINNED_REF
SYNTHETIC_HEADER = "# synthetic .gram fixture (not upstream evidence)"


def parse_rows(text, reference=False, allow_synthetic=False):
    lines = text.split("\n")
    if lines and lines[-1] == "":
        lines.pop()
    digest = None
    source = None
    if reference:
        if len(lines) < 3 or lines[0] not in ({HEADER, SYNTHETIC_HEADER} if allow_synthetic else {HEADER}) or not re.fullmatch(
            r"# model_sha256 [0-9a-f]{64}", lines[1]
        ):
            raise ValueError("missing pinned reference and model SHA-256 header")
        digest = lines[1].split()[-1]
        source = "synthetic" if lines[0] == SYNTHETIC_HEADER else PINNED_REF
        lines = lines[2:]
    rows = {}
    for index, line in enumerate(lines, 1):
        key, sep, value = line.partition("\t")
        if not sep or not key or len(key.encode("utf-8")) > 512 or any(
            ord(c) < 32 or ord(c) == 127 for c in key
        ):
            raise ValueError(f"invalid key at row {index}")
        if key in rows:
            raise ValueError(f"duplicate key at row {index}")
        if value == "-":
            rows[key] = None
        elif not re.fullmatch(r"(0|[1-9][0-9]{0,9})", value) or int(value) > 0x7fffffff:
            raise ValueError(f"invalid raw Darts value at row {index}")
        else:
            rows[key] = int(value)
    if not rows:
        raise ValueError("no reference or observed rows")
    return digest, source, rows


def digest_model(model):
    with model.open("rb") as reader:
        sha = hashlib.sha256()
        while chunk := reader.read(2**20):
            sha.update(chunk)
        return sha.hexdigest()


def compare(inspector, model, keys):
    observed = {}
    # Each argument is bounded. Small batches stay below the Windows command-line limit.
    for offset in range(0, len(keys), 24):
        batch = keys[offset : offset + 24]
        result = subprocess.run(
            [str(inspector), str(model), *batch],
            check=False,
            capture_output=True,
            text=True,
            encoding="utf-8",
            timeout=90,
        )
        if result.returncode != 0:
            raise ValueError(f"offline inspector exited with status {result.returncode}")
        _, _, rows = parse_rows(result.stdout)
        if list(rows) != batch:
            raise ValueError("inspector returned missing, unexpected, or out-of-order keys")
        observed.update(rows)
    return observed


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--inspector", type=Path, required=True)
    parser.add_argument("--model", type=Path, required=True)
    parser.add_argument("--reference", type=Path, required=True)
    parser.add_argument("--diagnostic", action="store_true", help="permit reduced coverage")
    args = parser.parse_args()
    try:
        digest, source, expected = parse_rows(
            args.reference.read_text(encoding="utf-8"),
            reference=True,
            allow_synthetic=args.diagnostic,
        )
        hits = sum(v is not None for v in expected.values())
        misses = len(expected) - hits
        if args.diagnostic and min(hits, misses) < 1:
            raise ValueError("diagnostics require at least one hit and one miss")
        if not args.diagnostic and min(hits, misses) < 100:
            raise ValueError("need at least 100 exact hits and 100 misses for acceptance")
        if digest_model(args.model) != digest:
            raise ValueError("model SHA-256 differs from the reference")
        observed = compare(args.inspector.resolve(), args.model.resolve(), list(expected))
        if digest_model(args.model) != digest:
            raise ValueError("model changed while inspecting")
        mismatch_rows = [n for n, k in enumerate(expected, 1) if observed[k] != expected[k]]
        print(json.dumps({
            "coverage": "diagnostic" if args.diagnostic else "required_exact_keys",
            "reference_source": source,
            "exact_matches": len(expected) - len(mismatch_rows),
            "expected_hits": hits,
            "expected_misses": misses,
            "mismatch_rows": mismatch_rows,
            "context_scoring_verified": False,
        }))
        return 1 if mismatch_rows else 0
    except (OSError, UnicodeError, ValueError, subprocess.TimeoutExpired) as exc:
        print(f"reference check failed: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
