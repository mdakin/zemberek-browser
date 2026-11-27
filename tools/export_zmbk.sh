#!/usr/bin/env bash
# Compiles and runs ZmbkExporter.java against a local zemberek-nlp checkout (default: ../zemberek-nlp)
# and writes zemberek_lite.zmbk, zemberek_step2.zmbk, and parity fixtures into ./testdata.
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ZEMBEREK_NLP_DIR="${1:-$ROOT_DIR/../zemberek-nlp}"
OUT_DIR="${2:-$ROOT_DIR/testdata}"

if [[ ! -f "$ZEMBEREK_NLP_DIR/pom.xml" ]]; then
  echo "Error: zemberek-nlp checkout not found at $ZEMBEREK_NLP_DIR" >&2
  echo "Usage: $0 [/path/to/zemberek-nlp] [output-testdata-dir]" >&2
  exit 1
fi

echo "[1/3] Building zemberek-nlp classes & classpath from $ZEMBEREK_NLP_DIR..."
DEP_CP_FILE="$(mktemp /tmp/zmbk_dep_cp.XXXXXX.txt)"
BUILD_DIR="$(mktemp -d /tmp/zmbk_exporter_classes.XXXXXX)"
trap 'rm -rf "$DEP_CP_FILE" "$BUILD_DIR"' EXIT

(
  cd "$ZEMBEREK_NLP_DIR"
  mvn -pl experiment -am compile dependency:build-classpath -Dmdep.outputFile="$DEP_CP_FILE" -q
)

DEP_CP="$(tr '\n' ':' < "$DEP_CP_FILE")"
REACTOR_CP="$ZEMBEREK_NLP_DIR/normalization/target/classes:$ZEMBEREK_NLP_DIR/experiment/target/classes:$ZEMBEREK_NLP_DIR/morphology/target/classes:$ZEMBEREK_NLP_DIR/lm/target/classes:$ZEMBEREK_NLP_DIR/tokenization/target/classes:$ZEMBEREK_NLP_DIR/core/target/classes:$DEP_CP"

echo "[2/3] Compiling tools/ZmbkExporter.java..."
javac --release 21 -cp "$REACTOR_CP" -d "$BUILD_DIR" "$ROOT_DIR/tools/ZmbkExporter.java"

echo "[3/3] Exporting .zmbk packs & parity fixtures into $OUT_DIR..."
EXTRA_JVM_ARGS=()
if [[ -n "${NO_SMOOTH_PERCEPTRON:-}" ]]; then
  EXTRA_JVM_ARGS+=("-Dzmbk.noSmoothPerceptron=$NO_SMOOTH_PERCEPTRON")
fi

java -Xmx6g "${EXTRA_JVM_ARGS[@]}" -cp "$BUILD_DIR:$REACTOR_CP" ZmbkExporter "$ZEMBEREK_NLP_DIR" "$OUT_DIR"
