#!/usr/bin/env python3
"""只读核对作者站试打数据（不生成、不分发码表）。"""

import argparse
from collections import Counter, defaultdict
import hashlib
import json
from pathlib import Path


SOURCE_DIGESTS = {
    "v20.json": "a46186e57437e20213a792784014590ac28630e5b16719d3b025432888fddc23",
    "easy.json": "0dfb1e5c3bd058f54a9d9ab5662eca2fafbe1cd04e0ebb743138ff2d7f48acd2",
    "easy-roots.json": "b5689e222287a8a468c9fcb825efe7929be1175c3addd0b87390d4b927f57466",
    "grand.json": "34677d12a9ed4738a21e3046ba32d00085eec0196701a71c1ef452dbded9bfc5",
}
MAJOR = frozenset("abcdfghjklmnpqstvwxyz")
MINOR = frozenset("eruio")


def read_snapshot(path):
    data = path.read_bytes()
    if hashlib.sha256(data).hexdigest() != SOURCE_DIGESTS[path.name]:
        raise ValueError(f"{path.name} differs from the pinned public tryout snapshot")
    return json.loads(data)


def v20_reachable(code):
    return 2 <= len(code) and code[0] in MAJOR and code[1] in MAJOR | MINOR and all(
        ch in MINOR for ch in code[2:])


def inspect(records, root_keys=None):
    groups = defaultdict(set)
    by_length = Counter()
    for row in records:
        key = row.get("key")
        if not key:
            key = "".join(root_keys[radical] for radical in row["comp"])
        if not key.isascii() or not key.isalpha() or not key.islower():
            raise ValueError("a tryout row contains a non-lowercase-ASCII key")
        groups[key].add(row["name"])
        by_length[len(key)] += 1
    prefixes = {key[:count] for key in groups for count in range(1, len(key))}
    continued = [key for key, words in groups.items() if len(words) == 1 and key in prefixes]
    return groups, {
        "rows": len(records), "length_counts": dict(sorted(by_length.items())),
        "distinct_codes": len(groups), "collision_groups": sum(len(words) > 1 for words in groups.values()),
        "two_key_collision_groups": sum(len(key) == 2 and len(words) > 1 for key, words in groups.items()),
        "unique_and_continuable": len(continued), "unique_four_keys_and_continuable": sum(len(key) == 4 for key in continued),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("snapshot_directory", type=Path)
    args = parser.parse_args()
    snapshots = {name: read_snapshot(args.snapshot_directory / name) for name in SOURCE_DIGESTS}
    root_keys = {root["name"]: root["key"] for root in snapshots["easy-roots.json"]}
    v20, a = inspect(snapshots["v20.json"])
    easy, b = inspect(snapshots["easy.json"], root_keys)
    grand, c = inspect(snapshots["grand.json"])
    a["unreachable_codes"] = sum(not v20_reachable(key) for key in v20)
    if a["unreachable_codes"]:
        raise ValueError("published V20 contains unreachable rows under the proposed typing rule")
    expected = {
        "v20": (v20, {"wj": "时", "wji": "显", "wjii": "申", "wjiii": "丫", "hkouuu": "悦",
                      "dk": "的", "ja": "你", "vi": "中", "jlru": "忽"}),
        "easy": (easy, {"ns": "和", "nsj": "种", "jd": "他"}),
        "grand": (grand, {"kd": "大", "kdu": "得", "uv": "有"}),
    }
    for scheme, (matrix, cases) in expected.items():
        for key, character in cases.items():
            matches = matrix.get(key, set())
            if character not in matches:
                raise ValueError(f"{scheme} {key}: expected representative mapping missing")
            if scheme in ("easy", "grand") and matches != {character}:
                raise ValueError(f"{scheme} {key}: expected a unique exact candidate")
    print(json.dumps({"v20": a, "easy": b, "grand": c, "all_reference_mappings_verified": True},
                     ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
