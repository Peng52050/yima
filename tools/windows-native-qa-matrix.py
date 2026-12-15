#!/usr/bin/env python3
"""Initialize and check a manual Win10/11 QA evidence matrix, without running the IME."""
import argparse
import csv
import sys
from pathlib import Path

FIELDS = ("os", "route", "ticket", "case", "outcome", "evidence")
CASES = {
    "F09": ("password", "unknown_scope", "private_app", "lose_focus",
            "normal_control", "restart"),
    "A09": ("default_off", "word_navigation", "visual_horizontal",
            "visual_vertical", "pin_and_filter", "rollback", "no_match",
            "blind", "reserved_delimiter", "old_tab"),
    "U06": ("keyboard_focus", "screen_reader", "cross_monitor",
            "clipboard_copy_21", "clipboard_target_rows", "clipboard_retry",
            "clipboard_persist"),
}

def matrix():
    for os in ("win10", "win11"):
        for route in ("tsf", "hook"):
            for i in range(1, 101):
                yield os, route, "F08", f"{i:03d}"
            for ticket in ("F09", "A09"):
                for case in CASES[ticket]:
                    yield os, route, ticket, case
        for theme in ("light", "dark"):
            for width in (640, 820, 1040):
                for scale in (100, 125, 150, 200):
                    yield os, "settings", "U06", f"{theme}_{width}_{scale}"
        for case in CASES["U06"]:
            yield os, "settings", "U06", case

def initialize(dest):
    with dest.open("x", encoding="utf-8-sig", newline="") as out:
        writer = csv.writer(out)
        writer.writerow(FIELDS)
        writer.writerows((*row, "", "") for row in matrix())

def verify(src):
    try:
        with src.open(encoding="utf-8-sig", newline="") as inp:
            reader = csv.reader(inp, strict=True)
            if tuple(next(reader, ())) != FIELDS:
                print("Unexpected CSV header; initialize a new matrix and retain the original.")
                return 2
            expected = set(matrix())
            seen = set()
            bad = []
            counts = {"PASS": 0, "FAIL": 0, "BLOCKED": 0, "PENDING": 0}
            for line, row in enumerate(reader, 2):
                if len(row) != len(FIELDS):
                    bad.append(f"row {line}: expected {len(FIELDS)} columns")
                    continue
                case, outcome, evidence = tuple(row[:4]), row[4].strip(), row[5].strip()
                if case not in expected or case in seen:
                    bad.append(f"row {line}: unexpected or duplicate case {case}")
                    continue
                seen.add(case)
                if not outcome and not evidence:
                    counts["PENDING"] += 1
                elif outcome in ("PASS", "FAIL", "BLOCKED") and evidence:
                    counts[outcome] += 1
                else:
                    bad.append(f"row {line}: set PASS/FAIL/BLOCKED and a local evidence reference")
            missing = len(expected - seen)
            print(f"Expected {len(expected)}, missing {missing}; "
                  + ", ".join(f"{key.lower()} {n}" for key, n in counts.items()))
            for error in bad:
                print(error)
            if missing or bad:
                return 2
            if counts["PASS"] != len(expected):
                print("INCOMPLETE: at least one case has not passed.")
                return 1
            print("Matrix complete. This does not verify the evidence, signatures, or other release gates.")
            return 0
    except (OSError, UnicodeError, csv.Error) as exc:
        print(f"Cannot check the CSV: {exc}", file=sys.stderr)
        return 2

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("init", "check"))
    parser.add_argument("file", type=Path)
    args = parser.parse_args()
    if args.action == "check":
        return verify(args.file)
    try:
        initialize(args.file)
    except OSError as exc:
        print(f"Cannot create a new matrix: {exc}", file=sys.stderr)
        return 2
    return 0

if __name__ == "__main__":
    sys.exit(main())
