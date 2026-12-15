#!/usr/bin/env bash
# 仅生成、验证、上传本次草稿的签名索引；不能在此处将草稿转正。
# tools/release/publish-releases-json.sh <本次发布的标签> <输出目录>
set -euo pipefail

TAG="$1"
OUT_DIR="$2"
PYTHON="${PYTHON:-python3}"
REPO="${GITHUB_REPOSITORY:?GITHUB_REPOSITORY 未设}"
TMP="$(mktemp -d)"
trap 'rm -rf -- "$TMP"' EXIT

gh api "repos/$REPO/releases" --paginate > "$TMP/releases.api.json"
META="$TMP/meta"
for tag in $(gh release list --limit 100 --json tagName --jq '.[].tagName' | grep -E '^(macos-|windows-|linux-|android-)?v[0-9]' | grep -Fxv "$TAG" || true); do
  mkdir -p "$META/$tag"
  gh release download "$tag" --pattern SHA256SUMS --pattern build-info.json --dir "$META/$tag" || true
done
mkdir -p "$META/$TAG" "$OUT_DIR"
cp "$OUT_DIR/SHA256SUMS" "$OUT_DIR/build-info.json" "$META/$TAG/"
"$PYTHON" tools/release/releases_json.py --repo "$REPO" \
  --api-json "$TMP/releases.api.json" --meta-dir "$META" --draft-tag "$TAG" --out "$OUT_DIR/releases.json"

# 分离签名 releases.json.sig：软件内检查更新按内置公钥验，验不过就当没查到；私钥在 YIMA_INDEX_SIGNING_KEY
cargo run --release --locked -q -p yima-release-sign -- sign "$OUT_DIR/releases.json"
cargo run --release --locked -q -p yima-release-sign -- verify "$OUT_DIR/releases.json"

gh release upload "$TAG" "$OUT_DIR/releases.json" "$OUT_DIR/releases.json.sig" --clobber
