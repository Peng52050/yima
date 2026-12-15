#!/usr/bin/env python3
"""用固定词库和合成短语在同一宿主对照逐键延迟；候选变化即拒绝比较。"""
import argparse
import hashlib
import json
from pathlib import Path
import platform
import statistics
import subprocess
import time

FIELDS = ("load_us", "phrases_load_us", "p50_ns", "p95_ns", "p99_ns", "max_ns", "process_ms")


def sha(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def run(binary, dictionary, size, rounds):
    started = time.monotonic_ns()
    done = subprocess.run([binary, dictionary, str(size), str(rounds)],
                          capture_output=True, text=True, timeout=90, check=True)
    result = json.loads(done.stdout)
    result["process_ms"] = (time.monotonic_ns() - started) / 1_000_000
    return result


def compare(before, after, dictionary, rounds, repeats):
    result = {"dictionary_sha256": sha(dictionary),
              "binary_sha256": {"before": sha(before), "after": sha(after)},
              "host": f"{platform.system()} {platform.machine()}",
              "rounds_per_process": rounds, "repeats": repeats, "cases": {}}
    for size in (0, 10_000, 100_000):
        rows = {"before": [], "after": []}
        for repeat in range(repeats):
            arms = (("before", before), ("after", after))
            for arm, binary in arms if repeat % 2 == 0 else reversed(arms):
                rows[arm].append(run(binary, dictionary, size, rounds))
        signatures = {(row["samples"], row["parse_errors"], row["candidate_digest"])
                      for arm in rows.values() for row in arm}
        if len(signatures) != 1:
            raise ValueError(f"{size}: query counts, errors, or candidate order changed")
        medians = {arm: {key: statistics.median(r[key] for r in runs) for key in FIELDS}
                   for arm, runs in rows.items()}
        result["cases"][str(size)] = {"median": medians, "runs": rows}
    return result


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("before", type=Path)
    p.add_argument("after", type=Path)
    p.add_argument("dictionary", type=Path)
    p.add_argument("--rounds", type=int, default=20, choices=range(1, 201), metavar="1..200")
    p.add_argument("--repeats", type=int, default=5, choices=range(3, 16), metavar="3..15")
    args = p.parse_args()
    try:
        report = compare(args.before.resolve(), args.after.resolve(), args.dictionary.resolve(),
                         args.rounds, args.repeats)
    except (OSError, subprocess.SubprocessError, ValueError, KeyError) as exc:
        p.exit(1, f"benchmark rejected: {exc}\n")
    print(json.dumps(report, indent=2, allow_nan=False))


if __name__ == "__main__":
    main()
