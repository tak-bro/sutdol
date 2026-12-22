#!/usr/bin/env bash
# Differential harness: runs agent-config's learn.py and sutdol on one fixture tree and compares the learn.db rows
# (sorted logical rows) and recall.json bytes.
#   scripts/diff-learn.sh <retain|facts|consolidate|recall|judge|act|run|real|all|self-test>
# Last line: "diff-learn <stage>: identical" (exit 0), or the first differing lines and exit 1.
set -uo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
# The reference checkout: AGENT_CONFIG, else an agent-config clone next to this repository's main checkout.
MAIN=$(git -C "$ROOT" rev-parse --path-format=absolute --git-common-dir 2>/dev/null) && MAIN=$(dirname "$MAIN") || MAIN=$ROOT
AGENT_CONFIG=${AGENT_CONFIG:-$MAIN/../agent-config}
# The Python side is a frozen reference: it runs from this agent-config commit (learn.py is retired on agent-config main),
# not from the working checkout. AGENT_CONFIG below then points at the extracted tree, so learn.py, learn-recall.py and
# issue-graph.py's protected list all come from the ref.
LEARN_PY_REF=${LEARN_PY_REF:-83eeea20cea2270f2b0bf8977570265ddafce345}
PIN=
KEEP_T=
T=   # the temp dirs cleanup removes: never taken from the environment
RT=
cleanup() { [ -n "$PIN" ] && rm -rf "$PIN"; [ -n "${RT:-}" ] && rm -rf "$RT"; [ -n "${T:-}" ] && [ -z "$KEEP_T" ] && rm -rf "$T"; return 0; }
trap cleanup EXIT
SUTDOL=$ROOT/target/debug/sutdol
STAGE=${1:-}
TODAY=2026-11-08
NOW=2026-11-08T01:00:00Z

die() { echo "diff-learn $STAGE: $*"; exit 1; }

pin_python() {
  if [ -n "${LEARN_PY_REF_DIR:-}" ]; then   # `all` pinned once; the child stages reuse it
    AGENT_CONFIG=$LEARN_PY_REF_DIR
    LEARN_PY=$AGENT_CONFIG/claude/tools/learn.py
    return 0
  fi
  git -C "$AGENT_CONFIG" cat-file -e "$LEARN_PY_REF^{commit}" 2>/dev/null ||
    { echo "diff-learn: ref $LEARN_PY_REF not in $AGENT_CONFIG (git fetch?)"; exit 1; }
  PIN=$(mktemp -d "${TMPDIR:-/tmp}/diff-learn-ref.XXXXXX") || { echo "diff-learn: mktemp failed"; exit 1; }
  local try step
  for try in 1 2; do
    step=archive
    git -C "$AGENT_CONFIG" archive -o "$PIN/ref.tar" "$LEARN_PY_REF" claude/tools claude/hooks &&
      { step=tar; tar -x -C "$PIN" -f "$PIN/ref.tar"; } && break
    [ "$try" = 1 ] && { echo "diff-learn: git $step failed, retrying in 2 s" >&2; sleep 2; }
    [ "$try" = 2 ] && { echo "diff-learn: git $step failed for $LEARN_PY_REF in $AGENT_CONFIG"; exit 1; }
  done
  rm -f "$PIN/ref.tar"
  AGENT_CONFIG=$PIN
  LEARN_PY=$PIN/claude/tools/learn.py
  [ -f "$LEARN_PY" ] || die "learn.py not found in $LEARN_PY_REF"
}

case $STAGE in
  retain|facts|consolidate|recall|judge|act|run|real|all|self-test) ;;
  *) echo "usage: scripts/diff-learn.sh <retain|facts|consolidate|recall|judge|act|run|real|all|self-test>"; exit 2 ;;
esac

if [ "$STAGE" = all ]; then
  pin_python
  export LEARN_PY_REF_DIR=$PIN
  # recall, judge, act and run differ from learn.py on purpose (docs/design.ko.md): call them by name to see how
  for s in retain facts consolidate real; do
    out=$("$0" "$s") || { echo "$out"; die "stage $s differs"; }
    echo "$out" | tail -n 1
  done
  echo "diff-learn all: identical"
  exit 0
fi

if [ "$STAGE" = real ]; then   # AC-8: retain over the real last 3 finished days, read-only, never the real state dir
  pin_python
  (cd "$ROOT" && cargo build --release -q) || die "cargo build --release failed"
  RT=$(mktemp -d "${TMPDIR:-/tmp}/diff-learn-real.XXXXXX") || die "mktemp failed"
  RHOST=$(/usr/sbin/scutil --get LocalHostName 2>/dev/null || hostname -s)
  RTODAY=$(date -u +%Y-%m-%d)
  mkdir -p "$RT/repo"
  printf '%s\n' '#!/bin/sh' 'cat >/dev/null' 'exit 1' >"$RT/fail.sh"
  for side in a b; do
    mkdir -p "$RT/$side"
    MEM0=()
    if [ "$side" = a ]; then PROG=(python3 "$LEARN_PY"); else PROG=("$ROOT/target/release/sutdol"); MEM0=(SUTDOL_MEMORY=0 SUTDOL_SOURCES=claude); fi
    env ${MEM0[@]+"${MEM0[@]}"} CLAUDE_PROJECTS_DIR="${CLAUDE_PROJECTS_DIR:-$HOME/.claude/projects}" LEARN_STATE_DIR="$RT/$side/state" \
        IMPROVE_STATE_DIR="$RT/$side/si-state" AUTO_HARVEST_STATE_DIR="$RT/$side/ah-state" \
        IMPROVE_MODEL_CMD="sh $RT/fail.sh" NOTIFY_CMD=true LANE_RUNNER="$RHOST" IMPROVE_REPO="$RT/repo" \
        "${PROG[@]}" retain --today "$RTODAY" >"$RT/$side/stdout.txt" 2>"$RT/$side/stderr.txt"
    [ $? -eq 0 ] || { sed -n 1,5p "$RT/$side/stderr.txt"; die "side $side failed"; }
  done
  # sutdol skips Claude Code's re-read notice on purpose (docs/design.ko.md "learn loop") and real transcripts carry it, so the
  # frozen learn.py side drops those rows before the compare (only this stage reads real transcripts). The phrase is
  # retain.rs REREAD_NOTICE (keep in sync); events.text is clipped at 600 chars, Rust sees the whole first line.
  sqlite3 "$RT/a/state/learn.db" "DELETE FROM events WHERE kind = 'error' AND instr(substr(text || char(10), 1, instr(text || char(10), char(10))), 'unchanged since you read it (same size and mtime) — use that copy') > 0" || die "could not drop the re-read notices from the learn.py side"
  for side in a b; do "$HERE/diff-learn/dump.sh" "$RT/$side/state/learn.db" events days >"$RT/$side.dump"; done
  n=$(awk '$0=="== events"{on=1;next} /^== /{on=0} on' "$RT/a.dump" | grep -vc '^(no ')
  [ "$n" -gt 0 ] || die "no events on the real days: nothing was compared"
  if ! diff "$RT/a.dump" "$RT/b.dump" >"$RT/diff.txt"; then
    echo "diff-learn real: first differing lines (< python, > sutdol):"; sed -n 1,20p "$RT/diff.txt"; die "differs"
  fi
  echo "diff-learn real: $n events"
  echo "diff-learn real: identical"
  exit 0
fi

pin_python
HOST=$(/usr/sbin/scutil --get LocalHostName 2>/dev/null || hostname -s)
if [ "$STAGE" != self-test ]; then
  (cd "$ROOT" && cargo build -q) || die "cargo build failed"
fi

T=$(mktemp -d "${TMPDIR:-/tmp}/diff-learn.XXXXXX") || die "mktemp failed"
if [ -n "${DIFF_LEARN_KEEP:-}" ]; then echo "diff-learn: keeping $T"; KEEP_T=1; fi
mkdir -p "$T/projects" "$T/repo"   # the model runs with IMPROVE_REPO as its cwd
python3 "$HERE/diff-learn/fixture.py" "$T/projects" ${DIFF_LEARN_EMPTY:+empty}

cat >"$T/answer.json" <<'JSON'
{"facts": [
 {"event": "{event:0}", "scope": "bash:gh", "situation": "PR 상태 조회", "action": "gh pr view 12", "outcome": "PR 없음 에러", "lesson": "PR 번호는 gh pr list 로 먼저 확인한다", "quote": "Could not resolve to a PullRequest"},
 {"event": "{event:0}", "scope": "bash:gh", "situation": "PR 상태 조회", "action": "gh pr view 12", "outcome": "PR 없음 에러", "lesson": "PR 번호는 gh pr list 로 먼저 확인한다", "quote": "Could not resolve to a PullRequest"},
 {"event": "{event:1}", "scope": "bash:gh", "situation": "  PR\n조회  ", "action": "gh", "outcome": "err", "lesson": "  한 줄로\n정리한다 key sk-ant-api03-abcdefghijklmnop1234 ", "quote": "GraphQL: Could not  resolve"},
 {"event": "{event:2}", "scope": "project:alpha", "situation": "s", "action": "a", "outcome": "o", "lesson": "인용이 원문에 없다", "quote": "this sentence was never in the event"},
 {"event": "{event:3}", "scope": "bash:nowhere", "situation": "s", "action": "a", "outcome": "o", "lesson": "범위가 이 이벤트의 것이 아니다", "quote": "Could not resolve to a PullRequest"},
 {"event": "ffffffffffffffff", "scope": "bash:gh", "situation": "s", "action": "a", "outcome": "o", "lesson": "배치에 없는 이벤트", "quote": "Could not resolve to a PullRequest"},
 {"event": "72fbd5a3cfeaa2fe", "scope": "bash:x.py", "situation": "s", "action": "a", "outcome": "o", "lesson": "다른 배치의 이벤트는 그 배치에서만 받는다", "quote": "ValueError: bad"},
 {"event": "{event:2}", "scope": "project:alpha", "situation": "s", "action": "a", "outcome": "o", "lesson": "짧은 인용은 버린다", "quote": "short"},
 {"event": "{event:2}", "scope": "project:alpha", "situation": "s", "action": "a", "outcome": "o", "lesson": "   ", "quote": "Could not resolve to a PullRequest"},
 "not an object"
]}
JSON
printf '%s\n' '{"ops": [{"op": "create", "observation": "", "text": "PR 번호는 gh pr list 로 먼저 확인한다.", "kind": "lesson", "facts": ["{fact:0}"]}]}' >"$T/answer-ops.json"
# failing model: events only. With no answer file the stub exits 1 on every call, so facts stay empty and `tried`
# stays 0 on both sides.
case $STAGE in retain|real|judge|act|run) rm -f "$T/answer.json" "$T/answer-ops.json" ;; esac
STUB_OPS_SERIES=
if [ "$STAGE" = consolidate ] || [ "$STAGE" = recall ]; then
  rm -f "$T/answer-ops.json"
  python3 "$HERE/diff-learn/ops.py" "$T"   # answer-ops.<k>.json files
  STUB_OPS_SERIES=1
fi

# facts stage: call 1 answers then exits 1 (kept); the last call of the run answers nothing (its day stays open).
STUB_EXIT1_CALLS=
STUB_NOANSWER_CALLS=
if [ "$STAGE" = facts ]; then STUB_EXIT1_CALLS=1; STUB_NOANSWER_CALLS=3; fi

# side_env <side> — env for one side (separate state dirs, same stub, pinned clock and runner).
run_side() {
  local side=$1 prog=$2; shift 2
  local d="$T/$side"
  mkdir -p "$d"
  # the memory layer and the codex/pi sources are sutdol-only (learn.py has neither): off for sutdol so both sides stay comparable
  local mem=(); [ "$prog" = sutdol ] && mem=(SUTDOL_MEMORY=0 SUTDOL_SOURCES=claude)
  env ${mem[@]+"${mem[@]}"} CLAUDE_PROJECTS_DIR="$T/projects" LEARN_STATE_DIR="$d/state" IMPROVE_STATE_DIR="$d/si-state" \
      AUTO_HARVEST_STATE_DIR="$d/ah-state" IMPROVE_MODEL_CMD="python3 $HERE/diff-learn/stub.py" \
      STUB_ANSWER="$T/answer.json" STUB_ANSWER_OPS="$T/answer-ops.json" STUB_LOG="$d/prompts.jsonl" STUB_EXIT1="$STUB_EXIT1_CALLS" STUB_NOANSWER="$STUB_NOANSWER_CALLS" STUB_OPS_SERIES="$STUB_OPS_SERIES" \
      NOTIFY_CMD=true LANE_RUNNER="$HOST" IMPROVE_NOW="$NOW" LEARN_HOLDOUT_PCT=30 AGENT_CONFIG="$AGENT_CONFIG" \
      IMPROVE_REPO="$T/repo" ${ACT_ENV[@]+"${ACT_ENV[@]}"} "$@" >>"$d/stdout.txt" 2>>"$d/stderr.txt"
}

# steps for the stage; each step is a learn subcommand line.
case $STAGE in
  retain|facts|real|self-test) STEPS=("retain --today $TODAY") ;;
  # recall: the consolidate run, then evidence events with extra scopes (a bash/skill one is recalled there too, tool:
  # and project: ones are not; '' and NULL scopes read as []), a winner and a bug-kind active one, then recall again
  recall) STEPS=("retain --today $TODAY" "seed A s7 bash:git 2" "consolidate" "seed B s8 bash:gh 2" "seed C s9 bash:git 1" "consolidate" "seed D s9 bash:gh 1" "consolidate" "sql" "consolidate" "status") ;;
  # consolidate: seed steps add facts of other sessions/scopes between runs; answer-ops.<k> answers the k-th prompt
  consolidate) STEPS=("retain --today $TODAY" "seed A s7 bash:git 2" "consolidate" "seed B s8 bash:gh 2" "seed C s9 bash:git 1" "consolidate" "seed D s9 bash:gh 1" "consolidate") ;;
  # judge: retain makes the days (events_done) and a db; jseed adds observations, evidence, events and exposures; the
  # second run on the same data writes no row; the third has more sessions (a settled verdict decides). Slice 06 compares
  # only the verdict half: promote/route/cleanup/notify arrive with the act stage.
  judge) STEPS=("retain --today $TODAY" "jseed 1" "judge" "judge" "jseed 2" "judge") ;;
  # act: a real bare repo + clone per side (arepo), observations that act (aseed), then three judge runs: the first
  # promotes/routes (a CI that is red once and one that is always red fail), the second retries (one succeeds, one gives
  # up and notifies), the third finds nothing left to try
  act) STEPS=("arepo" "retain --today $TODAY" "aseed" "judge" "judge" "judge") ;;
  # run: the act fixtures, then one `run` (retain, consolidate, judge in a row) instead of the separate steps. retain first
  # only creates the db that aseed needs; the run's own retain finds every day done and retries the facts.
  run) STEPS=("arepo" "retain --today $TODAY" "aseed" "run --today $TODAY") ;;
esac
case $STAGE in
  retain|self-test|real) TABLES=(events days); PRIMARY=events ;;
  facts) TABLES=(events days facts); PRIMARY=facts ;;
  consolidate) TABLES=(events days facts observations evidence history); PRIMARY=observations ;;
  recall) TABLES=(events days facts observations evidence history); PRIMARY=observations ;;
  judge) TABLES=(events days facts observations evidence history verdicts); PRIMARY=verdicts ;;
  act) TABLES=(observations evidence history verdicts); PRIMARY=history ;;
  run) TABLES=(events days facts observations evidence history verdicts); PRIMARY=history ;;
esac

RECALL_SQL="
UPDATE events SET scopes = '[\"bash:git\", \"skill:orch\", \"tool:Read\", \"project:alpha\", \"bash:zz\"]' WHERE id = 'e-A-1';
UPDATE events SET scopes = '[\"bash:git\", \"bash:gh\", \"skill:orch\"]' WHERE id = 'e-B-1';
UPDATE events SET scopes = '' WHERE id = 'e-D-1';
UPDATE events SET scopes = NULL WHERE id = 'e-C-1';
UPDATE observations SET status = 'winner' WHERE text LIKE '%worktree 에서 한다%';
INSERT OR IGNORE INTO observations (id, scope, text, kind, status, created, updated)
  VALUES ('obs-extra-1', 'skill:orch', 'orch 는 worktree 에서 시작한다', 'lesson', 'active', '2026-11-08T01:00:00Z', '2026-11-08T01:00:00Z'),
         ('obs-extra-2', 'bash:git', '네 번째 후보는 잘린다', 'lesson', 'active', '2026-11-08T01:00:00Z', '2026-11-08T01:00:00Z'),
         ('obs-extra-3', 'bash:git', '다섯 번째', 'lesson', 'active', '2026-11-08T01:00:00Z', '2026-11-08T01:00:00Z'),
         ('obs-extra-4', 'bash:git', '여섯 번째', 'config', 'active', '2026-11-08T01:00:00Z', '2026-11-08T01:00:00Z');
INSERT OR IGNORE INTO evidence (obs, fact) VALUES ('obs-extra-1', 'f-A-1'), ('obs-extra-2', 'f-A-2'), ('obs-extra-3', 'f-A-1'),
  ('obs-extra-3', 'f-B-1'), ('obs-extra-4', 'f-A-1');
"
# act_env <side> — git, gh, CI, issue and notify stubs of one side; GIT_* pinned so both sides commit the same SHAs
ACT_ENV=()
act_env() {
  local d="$T/$1"
  printf '#!/bin/sh\nexec python3 %s "$@"\n' "$HERE/diff-learn/act-gh.py" >"$T/gh.sh"; chmod +x "$T/gh.sh"
  ACT_ENV=(IMPROVE_REPO="$d/repo" IMPROVE_BASE=origin/main CI_CMD="sh $HERE/diff-learn/act-ci.sh" GH_CMD="$T/gh.sh"
           GH_LOG="$d/gh.log" ISSUE_RAW_LOG="$d/issue-raw.log" LEARN_ISSUE_CMD="python3 $HERE/diff-learn/act-issue.py" ISSUE_LOG="$d/issue.log"
           NOTIFY_CMD="sh $HERE/diff-learn/act-notify.sh" NOTIFY_LOG="$d/notify.log" CI_LOG="$d/ci.log"
           CI_STATE="$d/ci-state" GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.com GIT_COMMITTER_NAME=t
           GIT_COMMITTER_EMAIL=t@example.com GIT_AUTHOR_DATE=2026-11-08T00:00:00Z GIT_COMMITTER_DATE=2026-11-08T00:00:00Z)
}
drive() { # drive <side> <python|sutdol>
  local side=$1 prog=$2 step code
  for step in "${STEPS[@]}"; do
    if [ "$STAGE" = act ] || [ "$STAGE" = run ]; then act_env "$side"; fi
    if [ "$step" = arepo ]; then mkdir -p "$T/$side"; env "${ACT_ENV[@]}" "$HERE/diff-learn/act-repo.sh" "$T/$side" >/dev/null || exit 1; continue; fi
    if [ "$step" = aseed ]; then python3 "$HERE/diff-learn/act-seed.py" "$T/$side/state" || exit 1; continue; fi
    if [ "$step" = sql ]; then sqlite3 "$T/$side/state/learn.db" "$RECALL_SQL" || exit 1; continue; fi
    if [ "${step%% *}" = jseed ]; then python3 "$HERE/diff-learn/judge-seed.py" "$T/$side/state" ${step#jseed } || exit 1; continue; fi
    if [ "${step%% *}" = seed ]; then "$HERE/diff-learn/seed.sh" "$T/$side/state/learn.db" ${step#seed } || exit 1; continue; fi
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
# recall and judge also compare recall.json bytes and stdout
if [ "$STAGE" = recall ] || [ "$STAGE" = judge ] || [ "$STAGE" = act ] || [ "$STAGE" = run ]; then
  for s in a b; do { echo "== recall.json"; cat "$T/$s/state/recall.json" 2>/dev/null || echo "(no recall.json)"; } >>"$T/$s.dump"; done
  # both consolidate stdout lines + status stdout
  for s in a b; do { echo "== stdout"; cat "$T/$s/stdout.txt"; } >>"$T/$s.dump"; done
fi
if [ "$STAGE" = act ] || [ "$STAGE" = run ]; then
  # what acting left outside learn.db: the stub logs, the promoted commits as the bare repo holds them (the branch is
  # deleted after the merge, the object stays), exposures.jsonl byte for byte after cleanup, shown/ listing
  for s in a b; do
    d="$T/$s"
    {
      for log in gh ci issue notify; do echo "== $log.log"; cat "$d/$log.log" 2>/dev/null || echo "(no $log.log)"; done
      echo "== promoted commits"
      sqlite3 "$d/state/learn.db" "SELECT reason FROM history WHERE status = 'promoted' ORDER BY rowid" | awk '{print $NF}' |
        grep -E '^[0-9a-f]{40}$' | while read -r sha; do git --git-dir "$d/bare.git" show --format=fuller "$sha"; done
      echo "== exposures.jsonl"; cat -A "$d/state/exposures.jsonl" 2>/dev/null || echo "(none)"
      echo "== shown"; ls -1 "$d/state/shown" 2>/dev/null || echo "(none)"
    } >>"$T/$s.dump"
  done
  # the side's own temp dir shows in OS error texts (history reasons, notify): same name on both sides
  if [ "$STAGE" = run ]; then   # run also reports on stderr (model and runner lines)
    for s in a b; do { echo "== stderr"; cat "$T/$s/stderr.txt"; } >>"$T/$s.dump"; done
  fi
  for s in a b; do sed -i.bak "s#$T/$s#<side>#g" "$T/$s.dump"; rm -f "$T/$s.dump.bak"; done
  grep -q '^commit [0-9a-f]\{40\}' "$T/a.dump" || die "no promoted commit from python: the act path was not exercised"
  # sutdol's raw capture argv: "--" sits directly before the last element (the sentence), also for the "--"-led one
  python3 - "$T/b/issue-raw.log" <<'PY' || die "sutdol issue argv: '--' not directly before the sentence"
import json, sys
rows = [json.loads(l) for l in open(sys.argv[1])]
ok = rows and all(r[0] == "capture" and r[-2] == "--" for r in rows) and any(r[-1].startswith("--") for r in rows)
sys.exit(0 if ok else 1)
PY
  grep -q 'issue' "$T/a.dump" && grep -q -- '--no-merge' "$T/a.dump" || die "no issue routed by python"
fi
if [ "$STAGE" = recall ]; then
  # hook contract: learn-recall.py (read-only) fed the same payloads, built from python's recall.json, against each side
  HOOK_PY=$AGENT_CONFIG/claude/hooks/learn-recall.py
  [ -f "$HOOK_PY" ] || die "learn-recall.py not found at $HOOK_PY"
  [ -s "$T/a/state/recall.json" ] || die "no recall.json from python: hook contract not exercised"
  for s in a b; do
    { echo "== hook"; python3 "$HERE/diff-learn/hook.py" "$HOOK_PY" "$T/$s/state" "$T/a/state/recall.json"; } >>"$T/$s.dump"
  done
  grep -q '^== call .*rc=0' "$T/a.dump" || die "hook contract not exercised (no hook call ran)"
fi
# prompts the model saw, nonce-normalized
if [ "$STAGE" != real ] && [ "$STAGE" != retain ] && [ "$STAGE" != judge ] && [ "$STAGE" != act ] && [ "$STAGE" != run ]; then   # no model call on the compared path before slice 03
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
