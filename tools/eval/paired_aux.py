#!/usr/bin/env python3
"""按同一真实按键用例对比末字辅码；只输出分组统计及历史证据状态。"""
import argparse
from collections import Counter
import json
from pathlib import Path

from paired_quality import ValidationError, digest, load_manifest, nat, nonempty, require, rows, token

MODES = ("full_pinyin", "xiaohe")
BANDS = ("1", "2", "3+")


def evaluate(root):
    manifest = load_manifest(root)
    setups = manifest.get("setup_sha256")
    require(isinstance(setups, dict) and set(setups) == {"before", "after"}
            and all(digest(v) for v in setups.values()), "missing A08 run setup fingerprints")
    cases = {}
    known_history = []
    payloads = set()
    for row in rows(root, manifest, "cases.jsonl"):
        ident = row.get("id")
        mode = row.get("mode")
        require(token(ident) and ident not in cases and digest(row.get("fingerprint")),
                "invalid A08 case identity")
        require(mode in MODES and nonempty(row.get("target")) and nonempty(row.get("input")),
                "invalid A08 case input")
        require(row.get("source") in manifest["review"]["sources"], "undeclared A08 source")
        require(isinstance(row.get("context"), str), "missing A08 context")
        payload = tuple(row[k] for k in ("mode", "input", "target", "context"))
        require(payload not in payloads, "duplicate A08 sample")
        payloads.add(payload)
        target = row["target"]
        require(all("\u3400" <= ch <= "\u9fff" or ord(ch) >= 0x20000 and ord(ch) <= 0x323AF
                    for ch in target), "A08 target must be an unsegmented Han word")
        for field in ("base_keys", "guide_keys", "aux_keys", "page_size"):
            require(nat(row.get(field)), "A08 key or page count missing")
        require(row["base_keys"] > 0 and row["page_size"] > 0 and row["aux_keys"] == 1
                and row["guide_keys"] == int(mode == "full_pinyin"), "A08 guide or stroke cost incorrect")
        require(type(row.get("historical")) is bool, "missing historical provenance flag")
        if row["historical"]:
            require(mode == "xiaohe" and len(target) == 2 and token(row.get("history_ref")),
                    "historic cases must identify one reported Xiaohe two-character miss")
            known_history.append(row["history_ref"])
        cases[ident] = row
    require(bool(cases), "empty A08 cases")
    require(len(known_history) == len(set(known_history)) and len(known_history) <= 8,
            "historical references must be unique and at most eight")
    runs = {}
    for stage in ("before", "after"):
        result = {}
        for row in rows(root, manifest, f"{stage}.jsonl"):
            ident = row.get("id")
            require(token(ident) and ident in cases and ident not in result,
                    "unknown or duplicate A08 result")
            case = cases[ident]
            require(row.get("fingerprint") == case["fingerprint"], "A08 paired input differs")
            require(row.get("status") == "ok", "incomplete or failed A08 replay")
            candidates = row.get("candidates")
            require(isinstance(candidates, list) and all(nonempty(c) for c in candidates),
                    "invalid A08 candidate window")
            visible = row.get("first_page")
            require(isinstance(visible, list) and len(visible) <= case["page_size"]
                    and all(nonempty(c) and c in candidates for c in visible),
                    "invalid A08 first page")
            found = case["target"] in candidates
            select = row.get("selection_keys")
            require("selection_keys" in row and (nat(select) if found else select is None),
                    "missing measured A08 selection cost")
            result[ident] = row
        require(result.keys() == cases.keys(), "missing paired A08 result")
        runs[stage] = result
    groups = {mode: {band: Counter() for band in BANDS} for mode in MODES}
    historical = Counter()
    for ident, row in cases.items():
        size = len(row["target"])
        band = str(size) if size < 3 else "3+"
        stats = groups[row["mode"]][band]
        stats["samples"] += 1
        target = row["target"]
        a, b = (runs[stage][ident] for stage in ("before", "after"))
        for stage, run in (("before", a), ("after", b)):
            stats[f"top1_{stage}"] += run["candidates"][:1] == [target]
            stats[f"first_page_{stage}"] += target in run["first_page"]
            stats[f"missing_{stage}"] += target not in run["candidates"]
        if a["selection_keys"] is not None and b["selection_keys"] is not None:
            stats["shared_found"] += 1
            stats["net_saved_keys_for_shared"] += (
                a["selection_keys"] - b["selection_keys"] - row["aux_keys"] - row["guide_keys"]
            )
        stats["new_missing"] += a["selection_keys"] is not None and b["selection_keys"] is None
        stats["recovered"] += a["selection_keys"] is None and b["selection_keys"] is not None
        if row["historical"]:
            historical["supplied"] += 1
            historical["still_missing_after"] += b["selection_keys"] is None
            historical["new_missing_after"] += a["selection_keys"] is not None and b["selection_keys"] is None
    independent = manifest["kind"] == "authorized" and all(
        groups[mode][band]["samples"] for mode in MODES for band in BANDS
    )
    return {"kind": manifest["kind"], "strata": groups, "independent_strata_covered": bool(independent),
            "historical": {**historical, "missing_evidence": 8 - historical["supplied"],
                           "full_historical_replay": historical["supplied"] == 8 and bool(independent)}}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path)
    args = parser.parse_args()
    try:
        print(json.dumps(evaluate(args.bundle), indent=2, allow_nan=False))
    except ValidationError as exc:
        parser.exit(1, f"aux evaluation rejected: {exc}\n")
    except (OSError, ValueError, TypeError, KeyError) as exc:
        parser.exit(1, f"aux evaluation rejected: {type(exc).__name__}\n")


if __name__ == "__main__":
    main()
