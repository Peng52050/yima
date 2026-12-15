#!/usr/bin/env python3
"""把已经实跑的四臂结果核对后冻结；不从输入日志推算候选、任务数或状态。"""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import tempfile

from paired_quality import (
    SHARED_SETUP, STAGES, ValidationError, digest, load_manifest, parse, read_runs,
    require, validate_cases,
)


def checked_file(root, name):
    path = root / name
    require(not path.is_symlink() and path.is_file(), f"{name}: missing regular input file")
    return path


def hash_file(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def copied_hash(root, name, output):
    source = checked_file(root, name)
    target = output / name
    shutil.copyfile(source, target)
    return hash_file(target)


def freeze(root, output):
    """只写本地新目录；失败不会留下可误用的半成品。"""
    require(not output.exists() and not output.is_symlink(), "output already exists")
    require(output.parent.is_dir(), "output parent does not exist")
    artifacts = root / "artifacts"
    require(artifacts.is_dir() and not artifacts.is_symlink(), "artifacts: missing local directory")
    frozen_cases = parse(checked_file(root, "case-manifest.json").read_bytes())
    require(isinstance(frozen_cases, dict)
            and set(frozen_cases) == {"version", "kind", "review", "cases_sha256"}
            and digest(frozen_cases["cases_sha256"]), "invalid frozen case manifest")
    shared = {key: hash_file(checked_file(artifacts, key)) for key in SHARED_SETUP}
    model = hash_file(checked_file(artifacts, "neural_model"))
    profiles = {"A": None,
                "B": hash_file(checked_file(artifacts, "original_profile")),
                "C": hash_file(checked_file(artifacts, "calibrated_profile"))}
    profiles["D"] = profiles["C"]
    manifest = {key: frozen_cases[key] for key in ("version", "kind", "review")}
    manifest.update(files={}, setup_sha256={})

    with tempfile.TemporaryDirectory(prefix=".replay-freeze-", dir=output.parent) as temp:
        stage_root = Path(temp) / "bundle"
        stage_root.mkdir(mode=0o700)
        case_hash = copied_hash(root, "cases.jsonl", stage_root)
        require(case_hash == frozen_cases["cases_sha256"], "cases: does not match frozen approval manifest")
        manifest["files"]["cases.jsonl"] = case_hash
        for stage in STAGES:
            name = f"{stage}.jsonl"
            setup_name = f"{stage}.setup.json"
            result_hash = copied_hash(root, name, stage_root)
            manifest["files"][name] = result_hash
            setup_hash = copied_hash(root, setup_name, stage_root)
            claim = parse((stage_root / setup_name).read_bytes())
            expected = {
                "arm": stage, "cases_sha256": case_hash, "result_sha256": result_hash,
                "shared": shared, "neural_model_sha256": None if stage == "A" else model,
                "profile_sha256": profiles[stage], "expansion": stage == "D",
            }
            # 明确比较布尔类型，Python 字典会把 true 与 1 当作等值。
            require(isinstance(claim, dict) and claim == expected
                    and claim["expansion"] is expected["expansion"],
                    f"{stage}: runner receipt does not match local replay evidence")
            manifest["setup_sha256"][stage] = setup_hash

        (stage_root / "manifest.json").write_text(
            json.dumps(manifest, indent=2, ensure_ascii=False, allow_nan=False) + "\n", encoding="utf-8")
        current = load_manifest(stage_root)
        corpus, counts = validate_cases(stage_root, current)
        read_runs(stage_root, current, corpus)
        require(not output.exists() and not output.is_symlink(), "output already exists")
        stage_root.rename(output)
    return {"kind": manifest["kind"], "holdout_samples": sum(counts["holdout"].values()),
            "rule_samples": sum(counts["rules"].values()), "arms": len(STAGES), "production_ready": False}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("evidence", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    try:
        print(json.dumps(freeze(args.evidence, args.output), allow_nan=False))
    except ValidationError as exc:
        parser.exit(1, f"freeze rejected: {exc}\n")
    except (OSError, ValueError, KeyError, TypeError) as exc:
        parser.exit(1, f"freeze rejected: {type(exc).__name__}\n")


if __name__ == "__main__":
    main()
