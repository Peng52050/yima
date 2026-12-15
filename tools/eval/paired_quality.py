#!/usr/bin/env python3
"""在本机校验冻结输入，并对已经实际运行的 A/B/C/D 做正式成对统计。"""
import argparse
from collections import Counter, defaultdict
from datetime import date
import hashlib
import io
import json
from pathlib import Path
import random
import re
import sys
import unicodedata

SCHEMES = ("full_pinyin", "shuangpin", "wubi", "ding", "mixed")
STAGES = ("A", "B", "C", "D")
SPLITS = ("train", "dev", "holdout")
PROTECTIONS = {"pinned", "explicit_selection", "private", "frozen_page", "short_code", "unique", "rule_behavior"}
SHARED_SETUP = ("engine", "dictionary", "trigram", "base_config", "replay_protocol")


class ValidationError(ValueError):
    """只携带公开错误类型、文件角色或行号，不泄露样本文本。"""


def require(condition, message):
    if not condition:
        raise ValidationError(message)


def digest(value):
    return isinstance(value, str) and re.fullmatch(r"[a-f0-9]{64}", value) is not None


def token(value):
    return isinstance(value, str) and re.fullmatch(r"[A-Za-z0-9_.-]{1,80}", value) is not None


def pairs(items):
    result = dict(items)
    require(len(result) == len(items), "duplicate JSON field")
    return result


def parse(data):
    return json.loads(data, object_pairs_hook=pairs)


def rows(root, manifest, name):
    data = (root / name).read_bytes()
    require(hashlib.sha256(data).hexdigest() == manifest["files"].get(name), f"{name}: digest mismatch")
    for line_no, line in enumerate(io.StringIO(data.decode("utf-8")), 1):
        try:
            row = parse(line)
            require(isinstance(row, dict), "expected row object")
        except (ValidationError, ValueError) as exc:
            raise ValidationError(f"{name}:{line_no}: invalid JSON object") from exc
        yield row


def nonempty(value):
    return isinstance(value, str) and bool(value.strip())


def nat(value):
    return type(value) is int and value >= 0


def load_manifest(root):
    manifest = parse((root / "manifest.json").read_bytes())
    require(isinstance(manifest, dict) and type(manifest.get("version")) is int and manifest["version"] == 1, "invalid manifest version")
    require(manifest.get("kind") in {"authorized", "synthetic"}, "invalid corpus kind")
    require(isinstance(manifest.get("files"), dict), "missing file digests")
    auth = manifest.get("review")
    require(isinstance(auth, dict), "missing review record")
    require(isinstance(auth.get("sources"), dict) and bool(auth["sources"]), "missing source records")
    require(all(token(k) and token(v) for k, v in auth["sources"].items()), "invalid source evidence reference")
    if manifest["kind"] == "authorized":
        require(token(auth.get("approval")) and auth.get("deidentified") is True
                and auth.get("independent_holdout") is True, "missing maintainer approval assertions")
    return manifest


def validate_cases(root, manifest):
    corpus = {}
    sources, sessions, fingerprints, payloads = {}, {}, {}, {}
    periods = defaultdict(list)
    counts = defaultdict(Counter)
    for row in rows(root, manifest, "cases.jsonl"):
        case_id, source, session = (row.get(k) for k in ("id", "source", "session"))
        split, scheme, fp = (row.get(k) for k in ("split", "scheme", "fingerprint"))
        require(all(token(k) for k in (case_id, source, session)), "invalid opaque case/source/session ID")
        require(case_id not in corpus, "duplicate case ID")
        require(source in manifest["review"]["sources"], "undeclared source")
        require(split in (*SPLITS, "rules") and scheme in SCHEMES, "invalid split or scheme")
        require(digest(fp) and nonempty(row.get("target")) and nonempty(row.get("input")), "invalid sample or fingerprint")
        require(isinstance(row.get("context"), str) and type(row.get("ambiguous")) is bool,
                "missing context or ambiguity label")
        require(nat(row.get("keys")) and row["keys"] > 0, "invalid physical key count")
        tag = row.get("protection")
        require(tag is None or isinstance(tag, str) and tag in PROTECTIONS, "unknown protection kind")
        require("protection" in row, "missing protection label")
        if tag is not None:
            require(digest(row.get("expected_state")), "protected case needs golden state fingerprint")
        if split == "rules":
            require(tag is not None, "rules require golden protection state")
        for groups, key, message in (
            (sources, source, "source leakage"),
            (sessions, session, "session leakage"),
        ):
            require(groups.setdefault(key, split) == split, message)
        require(fingerprints.setdefault(fp, split) == split, "input fingerprint leakage")
        # 同一完整样本不能靠换 ID、换来源、换摘要或 Unicode 兼容写法跨集合。
        payload = tuple(unicodedata.normalize("NFKC", row[k]).casefold().strip()
                        for k in ("input", "context", "target"))
        require(payloads.setdefault(payload, split) == split, "sample payload leakage")
        try:
            day = date.fromisoformat(row["day"])
            require(day.isoformat() == row["day"], "invalid timestamp")
        except (ValueError, TypeError, KeyError) as exc:
            raise ValidationError("invalid timestamp") from exc
        periods[split].append(day)
        counts[split][scheme] += 1
        corpus[case_id] = row
    require(all(periods[s] for s in (*SPLITS, "rules")), "missing required split")
    for earlier, later in zip(SPLITS, SPLITS[1:]):
        require(max(periods[earlier]) < min(periods[later]), "overlapping or reversed split dates")
    if manifest["kind"] == "authorized":
        require(sum(counts["holdout"].values()) >= 10_000, "holdout threshold: 10000")
        require(all(counts["holdout"][s] >= 1000 for s in SCHEMES), "holdout per-scheme threshold: 1000")
        require(all(counts["rules"][s] >= 100 for s in SCHEMES), "rule per-scheme threshold: 100")
        # 重复样本可用于调参，但不能把同一输入反复计入正式门槛。
        for split in ("holdout", "rules"):
            items = [r for r in corpus.values() if r["split"] == split]
            unique = {(r["scheme"], *(unicodedata.normalize("NFKC", r[k]).casefold().strip()
                        for k in ("input", "context", "target"))) for r in items}
            require(len(unique) == len(items), f"duplicate payload within {split}")
        require({r["protection"] for r in corpus.values() if r["split"] == "rules"} >=
                {"pinned", "explicit_selection", "private", "frozen_page"}, "missing mandatory rule categories")
    return corpus, counts


def validate_run_setup(root, manifest):
    """核对四臂实际清单；不把字面 SHA-256 声明当作已校验的证据。"""
    setup = manifest.get("setup_sha256")
    require(isinstance(setup, dict) and set(setup) == set(STAGES)
            and all(digest(value) for value in setup.values()), "missing frozen run setup fingerprints")
    arms = {}
    for stage in STAGES:
        name = f"{stage}.setup.json"
        try:
            data = (root / name).read_bytes()
        except OSError as exc:
            raise ValidationError(f"{name}: missing run setup") from exc
        require(hashlib.sha256(data).hexdigest() == setup[stage], f"{name}: setup digest mismatch")
        try:
            arm = parse(data)
        except (ValueError, TypeError) as exc:
            raise ValidationError(f"{name}: invalid setup JSON") from exc
        require(isinstance(arm, dict) and set(arm) == {"arm", "cases_sha256", "result_sha256", "shared",
                                                      "neural_model_sha256", "profile_sha256", "expansion"}
                and arm["arm"] == stage, f"{name}: invalid setup fields or arm")
        require(digest(arm["cases_sha256"]) and arm["cases_sha256"] == manifest["files"].get("cases.jsonl")
                and digest(arm["result_sha256"]) and arm["result_sha256"] == manifest["files"].get(f"{stage}.jsonl"),
                f"{name}: setup does not bind this corpus and result")
        shared = arm["shared"]
        require(isinstance(shared, dict) and set(shared) == set(SHARED_SETUP)
                and all(digest(value) for value in shared.values()), f"{name}: invalid common setup")
        require(arm["expansion"] is (stage == "D"), f"{name}: unexpected expansion switch")
        require(all(arm[key] is None if stage == "A" else digest(arm[key])
                    for key in ("neural_model_sha256", "profile_sha256")), f"{name}: invalid model or profile")
        arms[stage] = arm
    require(all(arms[s]["shared"] == arms["A"]["shared"] for s in "BCD"), "common replay inputs differ across arms")
    require(arms["B"]["neural_model_sha256"] == arms["C"]["neural_model_sha256"] == arms["D"]["neural_model_sha256"],
            "neural model differs across B/C/D")
    calibrated = arms["C"]["profile_sha256"]
    require(arms["B"]["profile_sha256"] != calibrated and arms["D"]["profile_sha256"] == calibrated,
            "B must use the original profile and C/D the same distinct calibrated profile")


def read_runs(root, manifest, corpus):
    runs = {}
    expected = {i for i, row in corpus.items() if row["split"] in {"holdout", "rules"}}
    validate_run_setup(root, manifest)
    for stage in STAGES:
        result = {}
        for row in rows(root, manifest, f"{stage}.jsonl"):
            i = row.get("id")
            require(token(i) and i in expected and i not in result, f"{stage}: unknown or duplicate result ID")
            require(row.get("fingerprint") == corpus[i]["fingerprint"], f"{stage}: input fingerprint differs")
            for key in ("before", "visible", "final"):
                value = row.get(key)
                require(isinstance(value, list) and all(nonempty(item) for item in value),
                        f"{stage}: invalid or missing {key} candidates")
            require(row.get("status") == "ok", f"{stage}: incomplete or failed replay")
            require(nat(row.get("tasks")), f"{stage}: missing measured task count")
            if corpus[i]["protection"] is not None:
                require(digest(row.get("state")), f"{stage}: missing protected state")
            result[i] = row
        require(set(result) == expected, f"{stage}: paired result missing case")
        runs[stage] = result
    return runs


def rr(target, candidates):
    return 1.0 / (candidates.index(target) + 1) if target in candidates[:10] else 0.0


def metrics(cases, results):
    size = len(cases)
    return {
        "samples": size,
        "top1": sum(r["final"][:1] == [c["target"]] for c, r in zip(cases, results)) / size,
        "recall_at10": sum(c["target"] in r["final"][:10] for c, r in zip(cases, results)) / size,
        "pre_recall_at10": sum(c["target"] in r["before"][:10] for c, r in zip(cases, results)) / size,
        "first_page": sum(c["target"] in r["visible"] for c, r in zip(cases, results)) / size,
        "mrr_at10": sum(rr(c["target"], r["final"]) for c, r in zip(cases, results)) / size,
        "tasks_per_100_keys": 100 * sum(r["tasks"] for r in results) / sum(c["keys"] for c in cases),
    }


def bootstrap(sessions):
    # 每次有放回地抽整段会话，保留同一会话内样本相关性。
    groups = list(sessions)
    if len(groups) < 2:
        return None
    rng = random.Random(1298)
    draws = []
    for _ in range(2000):
        draw = rng.choices(groups, k=len(groups))
        draws.append(sum(delta for delta, _ in draw) / sum(n for _, n in draw))
    draws.sort()
    return [draws[49], draws[1949]]


def compare(cases, left, right):
    old = [left[c["id"]] for c in cases]
    new = [right[c["id"]] for c in cases]
    a, b = metrics(cases, old), metrics(cases, new)
    org_correct = wins = losses = 0
    by_scheme = defaultdict(lambda: [0, 0])
    sessions = defaultdict(lambda: [0, 0])
    for c, x, y in zip(cases, old, new):
        good_a, good_b = (r["final"][:1] == [c["target"]] for r in (x, y))
        delta = int(good_b) - int(good_a)
        org_correct += good_a
        wins += delta == 1
        losses += delta == -1
        by_scheme[c["scheme"]][0] += delta
        by_scheme[c["scheme"]][1] += 1
        if c["ambiguous"]:
            key = (c["source"], c["session"])
            sessions[key][0] += delta
            sessions[key][1] += 1
    change = {scheme: delta / count for scheme, (delta, count) in by_scheme.items()}
    ambiguous = sum(n for _, n in sessions.values())
    delta = sum(d for d, _ in sessions.values())
    interval = bootstrap(sessions[k] for k in sorted(sessions))
    gates = {
        "ambiguous_gain": ambiguous > 0 and 100 * delta >= ambiguous,
        "positive_session_ci": interval is not None and interval[0] > 0,
        "mrr_not_lower": b["mrr_at10"] >= a["mrr_at10"] - 1e-12,
        "scheme_top1": set(by_scheme) == set(SCHEMES)
                       and all(500 * d >= -n for d, n in by_scheme.values()),
        "wrong_change": org_correct > 0 and 200 * losses <= org_correct,
    }
    return {"gates": gates, "wins": wins, "losses": losses, "original_correct": org_correct,
            "corrections_per_1000": 1000 * wins / len(cases),
            "wrong_change_rate": losses / org_correct if org_correct else None,
            "top1_delta_by_scheme": change,
            "ambiguous_delta": delta / ambiguous if ambiguous else None,
            "ambiguous_sessions": len(sessions), "paired_session_ci95": interval}


def evaluate(root):
    manifest = load_manifest(root)
    corpus, counts = validate_cases(root, manifest)
    runs = read_runs(root, manifest, corpus)
    samples = [r for _, r in sorted(corpus.items()) if r["split"] == "holdout"]
    violations = {stage: sum(runs[stage][i].get("state") != c["expected_state"]
                             for i, c in corpus.items()
                             if c["split"] in {"holdout", "rules"} and c["protection"] is not None)
                  for stage in STAGES}
    comparisons = {f"{a}_to_{b}": compare(samples, runs[a], runs[b])
                   for a, b in zip(STAGES, STAGES[1:])}
    quality = all(comparisons["B_to_C"]["gates"].values()) and not any(violations[s] for s in "ABC")
    # D 也必须没有硬规则误改，并相对 C 不退化；不要求重复达到 C 对 B 的增益门槛。
    expansion = quality and violations["D"] == 0 and all(
        comparisons["C_to_D"]["gates"][name] for name in ("mrr_not_lower", "scheme_top1", "wrong_change")
    )
    authorized = manifest["kind"] == "authorized"
    return {
        "kind": manifest["kind"], "counts": counts, "protected_violations": violations,
        "metrics": {stage: metrics(samples, [runs[stage][r["id"]] for r in samples]) for stage in STAGES},
        "comparisons": comparisons, "setup_sha256": manifest["setup_sha256"],
        "calibration_thresholds_met": authorized and quality,
        "expansion_nonregression_met": authorized and expansion, "production_ready": False,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path)
    parser.add_argument("--require-quality", action="store_true",
                        help="不允许合成数据或未达标报告当作正式通过（退出 2）")
    args = parser.parse_args()
    try:
        report = evaluate(args.bundle)
    except ValidationError as exc:
        parser.exit(1, f"evaluation rejected: {exc}\n")
    except (OSError, ValueError, TypeError, KeyError) as exc:
        parser.exit(1, f"evaluation rejected: {type(exc).__name__}\n")
    print(json.dumps(report, indent=2, allow_nan=False))
    if args.require_quality and not report["calibration_thresholds_met"]:
        sys.exit(2)


if __name__ == "__main__":
    main()
