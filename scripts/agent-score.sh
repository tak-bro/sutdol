#!/usr/bin/env bash
# Agent scorecard: is sutdol fit to be called by a coding agent, and is every harness element accounted for?
#   scripts/agent-score.sh [harness|errors|boundary|select|all]
# One line per check ("ok" or "GAP"), last line "gaps=<n>". Exit 0 only when gaps=0.
# The contract it scores is docs/agent-contract.md.
set -uo pipefail
cd "$(dirname "$0")/.."
AXIS=${1:-all}
DOC=docs/agent-contract.md
GAPS=0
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
        for name in $(printf '%s' "$evidence" | tr -d '`' | tr ',' ' '); do
          n=$((n + 1))
          if printf '%s\n' "$list" | grep -Fxq "$name"; then
            names="$names $name"
            count=$((count + 1))
          else
            bad="$bad $name"
          fi
        done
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
    out=$(cargo test --workspace --locked -q -- --exact $names 2>&1)
    if [ $? -ne 0 ]; then
      gap harness "an evidence test fails"
      return
    fi
    passed=$(printf '%s\n' "$out" | sed -n 's/^test result: ok\. \([0-9]*\) passed.*/\1/p' | awk '{s += $1} END {print s + 0}')
    local unique
    unique=$(printf '%s\n' $names | sort -u | wc -l | tr -d ' ')
    if [ "$passed" -eq "$unique" ]; then
      ok harness "$passed evidence tests pass"
    else
      gap harness "$unique evidence tests named, $passed ran"
    fi
  fi
}

todo() { gap "$1" "axis not built yet"; }

case $AXIS in
  harness) harness ;;
  errors) todo errors ;;
  boundary) todo boundary ;;
  select) todo select ;;
  all)
    harness
    todo errors
    todo boundary
    todo select
    ;;
  *)
    echo "usage: scripts/agent-score.sh [harness|errors|boundary|select|all]"
    exit 2
    ;;
esac
echo "gaps=$GAPS"
[ "$GAPS" -eq 0 ]
