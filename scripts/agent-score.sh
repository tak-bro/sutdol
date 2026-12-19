#!/usr/bin/env bash
# Agent scorecard: is sutdol fit to be called by a coding agent, and is every harness element accounted for?
#   scripts/agent-score.sh [harness|errors|boundary|select|all]
# One line per check ("ok" or "GAP"), last line "gaps=<n>". Exit 0 only when gaps=0.
# The contract it scores is docs/agent-contract.md.
set -uo pipefail
cd "$(dirname "$0")/.." || exit 1
AXIS=${1:-all}
DOC=docs/agent-contract.md
GAPS=0
T=
PROJECTS=
trap '[ -n "$T" ] && rm -rf "$T"' EXIT
ok() { echo "ok   $1 — $2"; }
gap() { echo "GAP  $1 — $2"; GAPS=$((GAPS + 1)); }

# The nine elements of an agent harness. Each needs a row in the contract's harness table:
# "present" with tests that exist and pass, or "absent" with the reason it is left out on purpose.
ELEMENTS="loop tools state history memory knowledge permission limits observability"

harness() {
  local table list names="" count=0 el row status evidence name
  table=$(sed -n '/<!-- harness:start -->/,/<!-- harness:end -->/p' "$DOC" 2>/dev/null)
  if [ -z "$table" ]; then
    gap harness "no harness table in $DOC"
    return
  fi
  list=$(cargo test --workspace --locked -q -- --list 2>/dev/null | sed -n 's/: test$//p')
  if [ -z "$list" ]; then
    gap harness "cargo test --list printed no tests"
    return
  fi
  for el in $ELEMENTS; do
    row=$(printf '%s\n' "$table" | grep "^| $el |" | head -1)
    if [ -z "$row" ]; then
      gap "$el" "no row in the harness table"
      continue
    fi
    status=$(printf '%s' "$row" | awk -F'|' '{gsub(/^ +| +$/, "", $3); print $3}')
    evidence=$(printf '%s' "$row" | awk -F'|' '{gsub(/^ +| +$/, "", $4); print $4}')
    case $status in
      absent)
        if [ "${#evidence}" -ge 40 ]; then ok "$el" "absent on purpose"; else gap "$el" "absent without a reason"; fi
        ;;
      present)
        local bad="" n=0
        set -f # evidence is a list of test names, never a glob
        for name in $(printf '%s' "$evidence" | tr -d '`' | tr ',' ' '); do
          n=$((n + 1))
          if grep -Fxq "$name" <<<"$list"; then
            names="$names $name"
            count=$((count + 1))
          else
            bad="$bad $name"
          fi
        done
        set +f
        if [ "$n" -eq 0 ]; then
          gap "$el" "present without a test"
        elif [ -n "$bad" ]; then
          gap "$el" "no such test:$bad"
        else
          ok "$el" "$n test(s)"
        fi
        ;;
      *) gap "$el" "status must be present or absent, got '$status'" ;;
    esac
  done
  if [ "$count" -gt 0 ]; then
    local out passed
    # shellcheck disable=SC2086 # the names are split on purpose
    if ! out=$(cargo test --workspace --locked -q -- --exact $names 2>&1); then
      gap harness "an evidence test fails"
      return
    fi
    passed=$(printf '%s\n' "$out" | sed -n 's/^test result: ok\. \([0-9]*\) passed.*/\1/p' | awk '{s += $1} END {print s + 0}')
    local unique
    unique=$(tr ' ' '\n' <<<"$names" | sed '/^$/d' | sort -u | wc -l | tr -d ' ')
    if [ "$passed" -eq "$unique" ]; then
      ok harness "$passed evidence tests pass"
    else
      gap harness "$unique evidence tests named, $passed ran"
    fi
  fi
}

BIN=${SUTDOL_BIN:-target/debug/sutdol}
build() {
  if [ -n "${SUTDOL_BIN:-}" ]; then
    [ -x "$BIN" ] && return 0
    gap build "SUTDOL_BIN is not an executable: $BIN"
    return 1
  fi
  cargo build --locked -q || { gap build "cargo build failed"; return 1; }
}

# One temp directory for the whole run; the EXIT trap removes it.
sandbox() {
  [ -n "$T" ] && return 0
  T=$(mktemp -d "${TMPDIR:-/tmp}/agent-score.XXXXXX") || { T=; gap "$1" "mktemp failed"; return 1; }
  mkdir -p "$T/home"
}

# Runs sutdol in an empty home: no model, state in $STATE, Claude Code transcripts in $PROJECTS (a directory that
# does not exist unless the caller made one). Sets OUT, ERR and CODE.
call() {
  local out_file=$T/out err_file=$T/err
  env -i HOME="$T/home" PATH=/usr/bin:/bin LEARN_STATE_DIR="$STATE" CLAUDE_PROJECTS_DIR="${PROJECTS:-$T/none}" \
    CODEX_SESSIONS_DIR="$T/none" PI_CODING_AGENT_SESSION_DIR="$T/none" IMPROVE_MODEL_CMD=false \
    "$BIN" "$@" >"$out_file" 2>"$err_file" </dev/null
  CODE=$?
  OUT=$(cat "$out_file")
  ERR=$(cat "$err_file")
}

# failing <name> <exit> <first stderr line starts with> <fix must mention> -- <args>
# A failed call keeps its error line and then says what to change and whether a retry gives another answer.
failing() {
  local name=$1 want=$2 first=$3 mention=$4 why="" fix
  [ "${5:-}" = -- ] || { gap "$name" "probe is missing its -- separator"; return; }
  shift 5
  call "$@"
  fix=$(printf '%s\n' "$ERR" | grep '^fix: ' | head -1)
  [ "$CODE" -eq "$want" ] || why="$why exit $CODE not $want;"
  case $(printf '%s\n' "$ERR" | head -1) in
    "$first"*) ;;
    *) why="$why first line is not '$first';" ;;
  esac
  [ "$(printf '%s' "$fix" | wc -w | tr -d ' ')" -ge 4 ] || why="$why no fix: line;"
  case $fix in
    *"$mention"*) ;;
    *) why="$why fix: does not mention '$mention';" ;;
  esac
  grep -q '^retry: ' <<<"$ERR" || why="$why no retry: line;"
  if [ -z "$why" ]; then ok "$name" "exit $want, fix and retry"; else gap "$name" "${why% }"; fi
}

errors() {
  build || return
  sandbox errors || return
  STATE=$T/state
  failing unknown-command 2 "sutdol: unknown argument: bogus" "sutdol --help" -- bogus
  failing bad-flag 2 "sutdol run: error: --days: invalid int value: 'x'" "sutdol --help" -- run --days x
  failing local-usage 2 "sutdol local: " "sutdol --help" -- local bogus
  failing scan-usage 2 "sutdol scan: " "sutdol --help" -- scan --bogus
  failing bad-date 1 "sutdol: retain failed: Invalid isoformat string: 'nope'" "YYYY-MM-DD" -- retain --today nope
  failing no-transcripts 1 "sutdol local: missing transcript directory" "SUTDOL_SOURCES" -- local
  failing doctor 1 "" "fail" -- doctor
  grep -q '^fail ' <<<"$OUT" || gap doctor "no fail line on stdout"
  STATE=$T/corrupt
  mkdir -p "$STATE"
  echo garbage >"$STATE/learn.db"
  failing status-corrupt 1 "sutdol: status failed: file is not a database" "learn.db" -- status
  failing judge-corrupt 1 "sutdol: judge failed: file is not a database" "learn.db" -- judge
  failing impact-corrupt 1 "sutdol: impact failed: file is not a database" "learn.db" -- impact
  STATE=$T/linked
  mkdir -p "$STATE" "$T/elsewhere"
  ln -s "$T/elsewhere" "$STATE/local"
  failing local-linked 1 "sutdol local: refusing linked local state" "symlink" -- local
  # The hook runs inside an agent session: whatever it is fed, it says nothing and exits 0.
  STATE=$T/state
  local hook_out
  if hook_out=$(printf 'not json' | env -i HOME="$T/home" PATH=/usr/bin:/bin LEARN_STATE_DIR="$STATE" "$BIN" hook 2>&1) && [ -z "$hook_out" ]; then ok hook "bad input: silent, exit 0"; else gap hook "bad input is not silent"; fi
  if hook_out=$(printf '{}' | env -i HOME="$T/home" PATH=/usr/bin:/bin LEARN_STATE_DIR="$STATE" "$BIN" hook 2>&1) && [ -z "$hook_out" ]; then ok hook-empty "no lesson to show: silent, exit 0"; else gap hook-empty "an empty payload is not silent"; fi
}

# passing <test name>...: the named tests exist and pass.
passing() {
  local list name
  list=$(cargo test --workspace --locked -q -- --list 2>/dev/null | sed -n 's/: test$//p')
  if [ -z "$list" ]; then
    gap tests "cargo test --list printed no tests"
    return
  fi
  for name in "$@"; do
    if ! grep -Fxq "$name" <<<"$list"; then
      gap "$name" "no such test"
    elif cargo test --workspace --locked -q -- --exact "$name" >/dev/null 2>&1; then
      ok "$name" "test passes"
    else
      gap "$name" "test fails"
    fi
  done
}

# The order of the stages belongs to the code, and a caller can tell a run that did not do all its work.
boundary() {
  build || return
  sandbox boundary || return
  mkdir -p "$T/b-corrupt"
  echo garbage >"$T/b-corrupt/learn.db"
  STATE=$T/b-corrupt
  failing strict-run 1 "self-improve: retain failed: Error: file is not a database" "learn.db" -- run --strict
  if grep -q '^partial: retain failed, consolidate failed, judge failed$' <<<"$ERR"; then
    ok strict-partial "names each stage's result"
  else
    gap strict-partial "no partial: line naming the three stages"
  fi
  call run
  if [ "$CODE" -eq 0 ] && ! grep -qE '^(partial|fix|retry): ' <<<"$ERR" && [ "$(grep -c '^self-improve: .* failed: Error: ' <<<"$ERR")" -eq 3 ]; then
    ok plain-run "unchanged: exit 0, one line per failed stage"
  else
    gap plain-run "plain run changed (exit $CODE)"
  fi
  # retain can end without an error and still not have read anything: no transcript directory
  STATE=$T/b-unread
  failing strict-unread 1 "" "transcript directory" -- run --strict
  grep -q '^partial: retain incomplete (days unread ' <<<"$ERR" || gap strict-unread "no partial: line for the unread days"
  STATE=$T/b-state
  PROJECTS=$T/b-projects
  mkdir -p "$PROJECTS"
  call run --strict
  PROJECTS=
  if [ "$CODE" -eq 0 ] && ! grep -q '^partial: ' <<<"$ERR"; then
    ok strict-clean "exit 0, no partial: line"
  else
    gap strict-clean "a clean strict run exits $CODE or prints partial:"
  fi
  passing the_stage_order_does_not_depend_on_the_model model::tests::argv_has_compact_schema_and_no_tools \
    tests::strict_summary_names_every_stage_and_flags_failures_and_model_errors \
    strict_run_reports_a_retain_that_did_not_finish a_failed_landing_is_counted_for_strict_runs \
    tests::strict_is_a_flag_only_where_a_flag_can_stand
}

COMMANDS="scan status impact doctor demo init run retain consolidate judge local hook"

# A caller can pick the right command from the help text alone, and the docs agents read agree with it.
select_axis() {
  build || return
  sandbox select || return
  local cmd line help missing=""
  STATE=$T/s-state
  call --help
  help=$OUT
  [ "$CODE" -eq 0 ] || gap help "--help exits $CODE"
  for cmd in $COMMANDS; do
    # the entry's own words: its line without the command and its [flags], plus the deeper-indented lines under it
    line=$(awk -v c="$cmd" '
      found && /^        +[^ ]/ { print; next }
      found { exit }
      $0 ~ "^  " c "( |$)" { found = 1; sub("^  " c, ""); gsub(/\[[^]]*\]/, ""); print }' <<<"$help" | tr '\n' ' ')
    if [ "$(wc -w <<<"$line" | tr -d ' ')" -ge 4 ]; then
      ok "help:$cmd" "described"
    else
      gap "help:$cmd" "--help does not say what it does"
    fi
    grep -q "\`sutdol $cmd" llms.txt || missing="$missing $cmd"
  done
  if [ -z "$missing" ]; then ok llms.txt "lists every command"; else gap llms.txt "does not list:$missing"; fi
  for line in "Exit codes: 0 done, 1 failed while running, 2 usage error" "fix:" "retry:" "run --strict"; do
    grep -qF -- "$line" <<<"$help" || gap help "--help does not mention '$line'"
  done
  for line in llms.txt README.md README.ko.md CONTRIBUTING.md docs/design.ko.md; do
    if grep -q 'agent-contract.md' "$line"; then ok "$line" "points at the contract"; else gap "$line" "no pointer to docs/agent-contract.md"; fi
  done
  grep -q -- '--strict' llms.txt || gap llms.txt "does not mention run --strict"
  # "Read only" in the help is a promise: none of these may create the state directory.
  for cmd in scan status impact doctor demo init; do
    STATE=$T/ro-$cmd
    call "$cmd"
    if [ -e "$STATE" ]; then gap "read-only:$cmd" "created $STATE"; else ok "read-only:$cmd" "wrote no state"; fi
  done
}

case $AXIS in
  harness) harness ;;
  errors) errors ;;
  boundary) boundary ;;
  select) select_axis ;;
  all)
    harness
    errors
    boundary
    select_axis
    ;;
  *)
    echo "usage: scripts/agent-score.sh [harness|errors|boundary|select|all]"
    exit 2
    ;;
esac
echo "gaps=$GAPS"
[ "$GAPS" -eq 0 ]
