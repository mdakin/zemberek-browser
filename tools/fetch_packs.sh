#!/usr/bin/env bash
# Downloads prebuilt zemberek_wasm.wasm, zemberek_lite.zmbk, and zemberek_studio.zmbk
# from mdakin/zemberek-rs GitHub Releases into ./testdata.
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT_DIR="${1:-$ROOT_DIR/testdata}"
TAG="${ZEMBEREK_PACK_TAG:-v0.2.0}"
REPO="${ZEMBEREK_RS_REPO:-mdakin/zemberek-rs}"

mkdir -p "$OUT_DIR"

for FILE in zemberek_wasm.wasm zemberek_lite.zmbk zemberek_studio.zmbk; do
  DEST="$OUT_DIR/$FILE"
  if [[ -f "$DEST" ]]; then
    echo "Already present: $DEST"
    continue
  fi
  URL="https://github.com/$REPO/releases/download/$TAG/$FILE"
  echo "Downloading $URL -> $DEST..."
  curl -fL --retry 3 -o "$DEST" "$URL"
done
