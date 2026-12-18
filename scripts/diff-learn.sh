#!/usr/bin/env bash
# Differential harness: runs agent-config's learn.py and sutdol on one fixture tree and compares the learn.db rows
# (sorted logical rows) and recall.json bytes.
#   scripts/diff-learn.sh <retain|facts|consolidate|recall|judge|act|real|all|self-test>
# Last line: "diff-learn <stage>: identical" (exit 0), or the first differing lines and exit 1.
set -uo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
AGENT_CONFIG=${AGENT_CONFIG:-$HOME/workspace/tak-bro/agent-config}
LEARN_PY=$AGENT_CONFIG/claude/tools/learn.py
SUTDOL=$ROOT/target/debug/sutdol
STAGE=${1:-}
TODAY=2026-11-08
NOW=2026-11-08T01:00:00Z

die() { echo "diff-learn $STAGE: $*"; exit 1; }

case $STAGE in
  retain|facts|consolidate|recall|judge|act|real|all|self-test) ;;
  *) echo "usage: scripts/diff-learn.sh <retain|facts|consolidate|recall|judge|act|real|all|self-test>"; exit 2 ;;
esac

if [ "$STAGE" = all ]; then
  for s in retain facts consolidate recall judge act real; do
    out=$("$0" "$s") || { echo "$out"; die "stage $s differs"; }
    echo "$out" | tail -n 1
  done
  echo "diff-learn all: identical"
  exit 0
fi

if [ "$STAGE" = real ]; then   # the fixture tree is not the last 3 real days: a green here would be a false AC-8
  echo "diff-learn real: not wired yet (slice 08)"
  exit 1
fi

[ -f "$LEARN_PY" ] || die "learn.py not found at $LEARN_PY (set AGENT_CONFIG)"
HOST=$(/usr/sbin/scutil --get LocalHostName 2>/dev/null || hostname -s)
if [ "$STAGE" != self-test ]; then
  (cd "$ROOT" && cargo build -q) || die "cargo build failed"
fi

T=$(mktemp -d "${TMPDIR:-/tmp}/diff-learn.XXXXXX")
trap 'rm -rf "$T"' EXIT
mkdir -p "$T/projects" "$T/repo"   # the model runs with IMPROVE_REPO as its cwd
python3 "$HERE/diff-learn/fixture.py" "$T/projects" ${DIFF_LEARN_EMPTY:+empty}

printf '%s\n' '{"facts": [{"event": "{event:0}", "scope": "bash:gh", "situation": "PR 상태 조회", "action": "gh pr view 12", "outcome": "PR 없음 에러", "lesson": "PR 번호는 gh pr list 로 먼저 확인한다", "quote": "Could not resolve to a PullRequest"}]}' >"$T/answer.json"
printf '%s\n' '{"ops": [{"op": "create", "observation": "", "text": "PR 번호는 gh pr list 로 먼저 확인한다.", "kind": "lesson", "facts": ["{fact:0}"]}]}' >"$T/answer-ops.json"
# failing model: events only. retain stops before facts (slice 03), so learn.py must find no answer either; its
# facts stay empty and `tried` stays 0 on both sides.
case $STAGE in retain|real) rm -f "$T/answer.json" "$T/answer-ops.json" ;; esac

# side_env <side> — env for one side (separate state dirs, same stub, pinned clock and runner).
run_side() {
  local side=$1 prog=$2; shift 2
  local d="$T/$side"
  mkdir -p "$d"
  env CLAUDE_PROJECTS_DIR="$T/projects" LEARN_STATE_DIR="$d/state" IMPROVE_STATE_DIR="$d/si-state" \
      AUTO_HARVEST_STATE_DIR="$d/ah-state" IMPROVE_MODEL_CMD="python3 $HERE/diff-learn/stub.py" \
      STUB_ANSWER="$T/answer.json" STUB_ANSWER_OPS="$T/answer-ops.json" STUB_LOG="$d/prompts.jsonl" \
      LANE_RUNNER="$HOST" IMPROVE_NOW="$NOW" LEARN_HOLDOUT_PCT=30 AGENT_CONFIG="$AGENT_CONFIG" \
      IMPROVE_REPO="$T/repo" "$@" >"$d/stdout.txt" 2>"$d/stderr.txt"
}

# steps for the stage; each step is a learn subcommand line.
case $STAGE in
  retain|facts|real|self-test) STEPS=("retain --today $TODAY") ;;
  consolidate|recall) STEPS=("retain --today $TODAY" "consolidate") ;;
  judge|act) die "stage not wired yet (fixtures arrive with its slice)" ;;
esac
case $STAGE in
  retain|self-test|real) TABLES=(events days); PRIMARY=events ;;
  facts) TABLES=(events days facts); PRIMARY=facts ;;
  consolidate) TABLES=(events days facts observations evidence history); PRIMARY=observations ;;
  recall) TABLES=(events days facts observations evidence history); PRIMARY=observations ;;
esac

drive() { # drive <side> <python|sutdol>
  local side=$1 prog=$2 step code
  for step in "${STEPS[@]}"; do
    if [ "$prog" = python ]; then run_side "$side" "$prog" python3 "$LEARN_PY" $step
    else run_side "$side" "$prog" "$SUTDOL" $step; fi
    code=$?
    [ "$code" -eq 0 ] || { sed -n 1,5p "$T/$side/stderr.txt"; echo "diff-learn $STAGE: $prog failed (exit $code)"; exit 1; }
  done
}

drive a python
if [ "$STAGE" = self-test ]; then drive b python; else drive b sutdol; fi

dump() { "$HERE/diff-learn/dump.sh" "$T/$1/state/learn.db" "${TABLES[@]}"; }
dump a >"$T/a.dump"
dump b >"$T/b.dump"
# recall stage also compares recall.json bytes
if [ "$STAGE" = recall ]; then
  for s in a b; do { echo "== recall.json"; cat "$T/$s/state/recall.json" 2>/dev/null || echo "(no recall.json)"; } >>"$T/$s.dump"; done
fi
# prompts the model saw, nonce-normalized
if [ "$STAGE" != real ] && [ "$STAGE" != retain ]; then   # no model call on the compared path before slice 03
  for s in a b; do { echo "== prompts"; sed -E 's/[0-9a-f]{12}/<nonce>/g' "$T/$s/prompts.jsonl" 2>/dev/null; } >>"$T/$s.dump"; done
fi

# Guard: an empty primary table on both sides proves nothing.
rows() { awk -v t="== $PRIMARY" '$0==t{on=1;next} /^== /{on=0} on' "$1" | grep -vc '^(no '; }
if [ "$(rows "$T/a.dump")" -eq 0 ] && [ "$(rows "$T/b.dump")" -eq 0 ]; then
  die "stage produced no rows"
fi

if ! diff "$T/a.dump" "$T/b.dump" >"$T/diff.txt"; then
  echo "diff-learn $STAGE: first differing lines (< python, > sutdol):"
  sed -n 1,20p "$T/diff.txt"
  die "differs"
fi
echo "diff-learn $STAGE: identical"
