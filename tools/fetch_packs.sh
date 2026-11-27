#!/usr/bin/env bash
# Downloads prebuilt zemberek_lite.zmbk and zemberek_step2.zmbk packs from GitHub Releases into ./testdata.
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT_DIR="${1:-$ROOT_DIR/testdata}"
TAG="${ZEMBEREK_PACK_TAG:-v0.2.6}"
REPO="${ZEMBEREK_BROWSER_REPO:-mdakin/zemberek-browser}"

mkdir -p "$OUT_DIR"

for FILE in zemberek_lite.zmbk zemberek_step2.zmbk; do
  DEST="$OUT_DIR/$FILE"
  if [[ -f "$DEST" ]]; then
    echo "Already present: $DEST"
    continue
  fi
  URL="https://github.com/$REPO/releases/download/$TAG/$FILE"
  echo "Downloading $URL -> $DEST..."
  curl -fL --retry 3 -o "$DEST" "$URL"
done
