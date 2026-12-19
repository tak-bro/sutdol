#!/usr/bin/env bash
# Retain benchmark on a frozen transcript snapshot.
#   scripts/bench.sh [--bin <sutdol>] [--runs N] [--keep <dir>]
# The snapshot is SUTDOL_BENCH_SNAP (default ~/.cache/sutdol-bench/snap) with claude/, codex/ and pi/ roots; the run is
# `sutdol retain --today $BENCH_TODAY --days $BENCH_DAYS` with a stub model, so it measures parsing, not model calls.
# One line per run, then the last line: "median real=<s> peak_mb=<MB> events=<n>". --keep <dir> replaces <dir>/state
# with the last run's state.
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
BIN=$ROOT/target/release/sutdol
RUNS=3
KEEP=
while [ $# -gt 0 ]; do
  case $1 in
    --bin) BIN=$2; shift 2 ;;
    --runs) RUNS=$2; shift 2 ;;
    --keep) KEEP=$2; shift 2 ;;
    *) echo "bench: unknown argument $1" >&2; exit 64 ;;
  esac
done
SNAP=${SUTDOL_BENCH_SNAP:-$HOME/.cache/sutdol-bench/snap}
[ -d "$SNAP/claude" ] || { echo "bench: no snapshot at $SNAP (set SUTDOL_BENCH_SNAP)" >&2; exit 2; }
[ -x "$BIN" ] || { echo "bench: no binary at $BIN" >&2; exit 2; }
T=$(mktemp -d "${TMPDIR:-/tmp}/sutdol-bench.XXXXXX")
trap 'rm -rf "$T"' EXIT
printf '#!/bin/sh\ncat >/dev/null\necho "[]"\n' >"$T/model"; chmod +x "$T/model"
export IMPROVE_MODEL_CMD=$T/model CLAUDE_PROJECTS_DIR=$SNAP/claude CODEX_SESSIONS_DIR=$SNAP/codex \
  PI_CODING_AGENT_SESSION_DIR=$SNAP/pi SUTDOL_SOURCES=claude,codex,pi
reals=(); peaks=(); events=
for i in $(seq 1 "$RUNS"); do
  rm -rf "$T/state" "$T/si"
  LEARN_STATE_DIR=$T/state IMPROVE_STATE_DIR=$T/si /usr/bin/time -l "$BIN" retain --today "${BENCH_TODAY:-2026-12-18}" \
    --days "${BENCH_DAYS:-14}" >"$T/out" 2>"$T/err" || { cat "$T/err" >&2; exit 1; }
  real=$(awk '/ real /{print $1}' "$T/err")
  peak=$(awk '/peak memory footprint/{print $1}' "$T/err")
  [ -n "$real" ] && [ -n "$peak" ] || { echo "bench: no real time or peak memory line in run $i (needs BSD /usr/bin/time -l)" >&2; exit 1; }
  events=$(grep -o 'events +[0-9]*' "$T/out" | tail -1 | grep -o '[0-9]*$' || true)
  [ -n "$events" ] || { echo "bench: no 'retain: events +N' line in run $i" >&2; exit 1; }
  echo "run $i real=$real peak_mb=$((peak / 1000000)) events=$events"
  reals+=("$real"); peaks+=("$peak")
done
mid=$(( (RUNS - 1) / 2 ))
real=$(printf '%s\n' "${reals[@]}" | sort -n | sed -n "$((mid + 1))p")
peak=$(printf '%s\n' "${peaks[@]}" | sort -n | sed -n "$((mid + 1))p")
if [ -n "$KEEP" ]; then   # only the state/ it owns is replaced, never the --keep directory itself
  mkdir -p "$KEEP"; rm -rf "${KEEP:?}/state"; cp -R "$T/state" "$KEEP/state"
fi
echo "median real=$real peak_mb=$((peak / 1000000)) events=$events"
