#!/usr/bin/env python3
"""Fit a tiny candidate reranker on paired yima-cli --eval-details JSONL.

No dependencies, network, text output, or production configuration changes.
"""
import argparse
from collections import Counter
from dataclasses import dataclass
import itertools
import json
import math
import random
from pathlib import Path


@dataclass(frozen=True)
class Row:
    target: str
    baseline: tuple[str, ...]
    current: tuple[str, ...]
    scores: tuple[tuple[int, float, float, float], ...]
    status: str
    before_choice: tuple[str, ...] | None = None


def read_details(path):
    rows = {}
    with path.open(encoding="utf-8") as f:
        for line in f:
            if not line.strip():
                continue
            row = json.loads(line)
            key = (row["text"], row["pinyin"])
            if key in rows:
                raise ValueError("duplicate sample identity")
            rows[key] = row
    if not rows:
        raise ValueError("empty evaluation input")
    return rows


def move(items, source, ranks):
    """Rotate eligible positions only; protected slots never change index."""
    result = list(items)
    for i in range(ranks.index(source), 0, -1):
        left, right = ranks[i - 1], ranks[i]
        result[left], result[right] = result[right], result[left]
    return tuple(result)


def pair_rows(base_path, model_path):
    base, model = read_details(base_path), read_details(model_path)
    if base.keys() != model.keys():
        raise ValueError("sample identities differ between paired runs")
    result = []
    for (target, keys), a in base.items():
        b = model[target, keys]
        if ("context" in a and "context" in b and a["context"] != b["context"]) or (
            "error" not in a and "error" not in b and ("context" not in a or "context" not in b)
        ):
            raise ValueError("paired contexts are missing or differ")
        baseline, current = tuple(a.get("candidates", ())), tuple(b.get("candidates", ()))
        scored = b.get("choice", [])
        scores, status, before_choice = (), "unscored", None
        if "error" in a or "error" in b:
            status = "query_error"
        elif len(scored) >= 2:
            matrix = tuple((s["rank"], s["model"], s["lm"], s["prior"]) for s in scored)
            ranks = [s[0] for s in matrix]
            names = [score["text"] for score in scored]
            if (
                ranks == sorted(set(ranks))
                and all(type(i) is int and 0 <= i < len(current) for i in ranks)
                and all(math.isfinite(v) for s in matrix for v in s[1:])
                and len(set(names)) == len(ranks)
            ):
                # Model-enabled candidate construction may differ from the
                # chapter baseline (e.g. contextual pre-ranking). Use recorded
                # original identities for the eligible slots, and retain all
                # other positions of the observed model output.
                prior = list(current)
                for index, name in zip(ranks, names):
                    prior[index] = name
                prior = tuple(prior)
                legacy = max(matrix, key=lambda s: (sum(s[1:]), s[0]))[0]
                if move(prior, legacy, ranks) == current:
                    scores, status, before_choice = matrix, "replayable", prior
                else:
                    status = "observed_order_differs"
            else:
                status = "candidate_alignment_differs"
        result.append(Row(target, baseline, current, scores, status, before_choice))
    return result


def rank(row, weights, margin):
    if not row.scores:
        return row.current
    weights = (weights[0], weights[1], weights[2])
    before = row.before_choice if row.before_choice is not None else row.baseline
    start = row.scores[0]
    total = lambda s: sum(w * v for w, v in zip(weights, s[1:]))
    best = max(row.scores, key=lambda s: (total(s), -s[0]))
    if total(best) <= total(start) + margin:
        return before
    return move(before, best[0], [s[0] for s in row.scores])


def first(rows, weights, margin):
    return sum(rank(row, weights, margin)[:1] == (row.target,) for row in rows)


def fit(rows):
    if not any(row.scores for row in rows):
        raise ValueError("no replayable score records in development split")
    grid = itertools.product((0.25, 0.5, 1.0, 2.0), (0.0, 0.5, 1.0, 2.0),
                             (0.0, 0.5, 1.0, 2.0), (0.0, 0.1, 0.3, 0.6))
    def objective(p):
        weights, margin = p[:3], p[3]
        cost = sum(abs(x - 1.0) for x in weights) + margin
        # A near-default profile wins ties in development accuracy.
        return (first(rows, weights, margin), -cost)
    chosen = max(grid, key=objective)
    return chosen[:3], chosen[3]


def summarize(rows, weights, margin):
    count = len(rows)
    metrics = Counter()
    rr_at10 = Counter()
    for row in rows:
        after = rank(row, weights, margin)
        for name, candidates in (("base", row.baseline), ("current", row.current), ("prototype", after)):
            first_page = candidates[:10]
            if row.target in first_page:
                rr_at10[name] += 1 / (first_page.index(row.target) + 1)
                metrics[f"{name}_recall_at10"] += 1
        current_top = row.current[:1] == (row.target,)
        after_top = after[:1] == (row.target,)
        metrics.update({
            "base_top1": row.baseline[:1] == (row.target,),
            "current_top1": current_top, "prototype_top1": after_top,
            "base_top3": row.target in row.baseline[:3],
            "current_top3": row.target in row.current[:3],
            "prototype_top3": row.target in after[:3],
            "base_recall": row.target in row.baseline,
            "current_recall": row.target in row.current,
            "prototype_recall": row.target in after,
            "prototype_wins": after_top and not current_top,
            "prototype_losses": current_top and not after_top,
        })
    names = ("base", "current", "prototype")
    wins, losses = metrics["prototype_wins"], metrics["prototype_losses"]
    # A paired, deterministic descriptive interval for this sample only. The
    # caller still needs an independently sourced held-out set for acceptance.
    sampling = random.Random(1298)
    draws = sorted(sum(sampling.choices((-1, 0, 1), (losses, count - wins - losses, wins), k=count))
                   / count for _ in range(1000))
    return {"samples": count, "status_counts": dict(Counter(r.status for r in rows)),
            "counts": dict(metrics),
            "recall_at10": {name: metrics[f"{name}_recall_at10"] / count for name in names},
            "mrr_at10": {name: rr_at10[name] / count for name in names},
            "prototype_delta_top1_vs_current": (wins - losses) / count,
            "paired_bootstrap_95_percent": [draws[25], draws[974]]}


def evaluate(dev_base, dev_model, test_base, test_model):
    dev = pair_rows(dev_base, dev_model)
    test = pair_rows(test_base, test_model)
    if {r.target for r in dev} & {r.target for r in test}:
        raise ValueError("target text overlaps development and held-out data")
    if not any(row.scores for row in test):
        raise ValueError("no replayable score records in held-out split")
    weights, margin = fit(dev)
    return {"format": 2, "profile": {"model": weights[0], "lm": weights[1],
             "prior": weights[2], "min_gain": margin}, "development": summarize(dev, weights, margin),
            "held_out": summarize(test, weights, margin), "production_ready": False}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("dev-base", "dev-model", "test-base", "test-model"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    args = parser.parse_args()
    try:
        print(json.dumps(evaluate(args.dev_base, args.dev_model, args.test_base, args.test_model),
                         ensure_ascii=False, indent=2, allow_nan=False))
    except (OSError, ValueError, TypeError, KeyError) as exc:
        parser.exit(1, f"calibration failed: {type(exc).__name__}\n" if isinstance(exc, OSError)
                    else f"calibration failed: {exc}\n")


if __name__ == "__main__":
    main()
