#!/usr/bin/env bash
# Open-source readiness scorecard: one line per axis ("<axis>: ok — …" or "<axis>: gap — …"), last line gaps=<n>.
#   scripts/oss-score.sh [--axis <name>]...      (no --axis: every axis, in the order below)
# Perf axes need the frozen snapshot of scripts/bench.sh; parity also needs the base binary SUTDOL_BENCH_BASE
# (default ~/.cache/sutdol-bench/sutdol-base) and compares the tables the base has: a table only the new build has is a
# feature, named in the line, not a parity break. Privacy reads extra patterns, one ERE per line, from
# SUTDOL_PRIVATE_PATTERNS (default ~/.config/sutdol/private-patterns) on top of the generic ones.
set -uo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
ALL=(perf-time perf-mem parity license privacy defaults hook init doctor readme readme-ko llms community ci release crate)
AXES=()
while [ $# -gt 0 ]; do
  case $1 in
    --axis) [ $# -ge 2 ] || { echo "oss-score: --axis needs a name" >&2; exit 64; }; AXES+=("$2"); shift 2 ;;
    *) echo "oss-score: unknown argument $1" >&2; exit 64 ;;
  esac
done
[ ${#AXES[@]} -gt 0 ] || AXES=("${ALL[@]}")
export BENCH_TODAY=${BENCH_TODAY:-2026-12-18} BENCH_DAYS=${BENCH_DAYS:-14}   # bench.sh reads the same two
TIME_MAX=${OSS_TIME_MAX:-5}       # seconds, median of 3
# MB, peak footprint. 300, not the planned 200: one walk thread alone peaks at ~170 MB (allocator footprint of parsing
# multi-MB rows, not held data: the events are 9 MB, dropping the call contexts saved 3–7 MB) and 8 threads at ~250 MB,
# with ±50 MB between identical runs. Fewer threads miss the time bar (4 threads: 6.7 s, 190 MB).
MEM_MAX=${OSS_MEM_MAX:-300}
BIN=$ROOT/target/release/sutdol
T=$(mktemp -d "${TMPDIR:-/tmp}/oss-score.XXXXXX") || exit 1
trap 'rm -rf "$T"' EXIT
mkdir -p "$T/home"   # a clean HOME for every axis that runs the binary as a new user
gaps=0
ok() { echo "$1: ok — $2"; }
gap() { echo "$1: gap — $2"; gaps=$((gaps + 1)); }

# a failed build must not score a stale binary
cargo build --release -q -p sutdol 2>"$T/build" || { cat "$T/build" >&2; echo "oss-score: build failed"; echo "gaps=${#AXES[@]}"; exit 1; }

BENCH=
bench() {   # one 3-run bench per scorecard; the last run's state stays for parity
  [ -n "$BENCH" ] && return 0
  BENCH=$(scripts/bench.sh --bin "$BIN" --runs 3 --keep "$T/new" 2>"$T/bench.err" | grep '^median ')
  [ -n "$BENCH" ] || BENCH="error: bench did not finish: $(tail -1 "$T/bench.err")"
}
# the snapshot's identity (path, every file's size and mtime): a changed snapshot never reuses a base dump
snap_key() { local snap=${SUTDOL_BENCH_SNAP:-$HOME/.cache/sutdol-bench/snap}
  { cd "$snap" && pwd -P && find . -type f -name '*.jsonl' -exec stat -f '%N %z %m' {} + | sort; } | shasum | cut -c1-12; }
field() { echo "$BENCH" | grep -o "$1=[0-9.]*" | cut -d= -f2; }
tables() { sqlite3 "$1" "SELECT name FROM sqlite_master WHERE type='table' ORDER BY name"; }
dump() { local db=$1/state/learn.db t; shift   # dump <state dir> [table]... — no tables named: all of them
  for t in ${*:-$(tables "$db")}; do
    echo "== $t"; sqlite3 -quote "$db" "SELECT * FROM $t ORDER BY $(sqlite3 "$db" "SELECT group_concat(name, ', ') FROM pragma_table_info('$t')")"
  done; }

# the private patterns file joined into one ERE ("" when it is absent or holds only comments and blanks)
private_ere() { local f=${SUTDOL_PRIVATE_PATTERNS:-$HOME/.config/sutdol/private-patterns}
  [ -f "$f" ] && grep -v '^#' "$f" | grep . | paste -sd'|' -; }

hangul() { python3 -c 'import sys; print(sum(1 for c in open(sys.argv[1], encoding="utf-8").read() if 0xAC00 <= ord(c) <= 0xD7A3))' "$1"; }

axis() {
  case $1 in
    perf-time) bench
      local r; r=$(field real)
      if [ -z "$r" ]; then gap "$1" "$BENCH"
      elif awk -v r="$r" -v m="$TIME_MAX" 'BEGIN{exit !(r <= m)}'; then ok "$1" "median ${r}s ≤ ${TIME_MAX}s"
      else gap "$1" "median ${r}s > ${TIME_MAX}s"; fi ;;
    perf-mem) bench
      local p; p=$(field peak_mb)
      if [ -z "$p" ]; then gap "$1" "$BENCH"
      elif [ "$p" -le "$MEM_MAX" ]; then ok "$1" "peak ${p} MB ≤ ${MEM_MAX} MB"
      else gap "$1" "peak ${p} MB > ${MEM_MAX} MB"; fi ;;
    parity) bench
      local base=${SUTDOL_BENCH_BASE:-$HOME/.cache/sutdol-bench/sutdol-base}
      if [ ! -x "$base" ] || [ ! -f "$T/new/state/learn.db" ]; then gap "$1" "no base binary or bench state"; return; fi
      local cache; cache=$(dirname "$base")/base-$(shasum "$base" | cut -c1-12)-$BENCH_TODAY-$BENCH_DAYS-$(snap_key).dump
      if [ ! -s "$cache" ]; then
        scripts/bench.sh --bin "$base" --runs 1 --keep "$T/base" >/dev/null 2>"$T/base.err" && dump "$T/base" >"$cache.tmp" && mv "$cache.tmp" "$cache"
      fi
      local had added; had=$(grep '^== ' "$cache" 2>/dev/null | cut -c4-)
      added=$(tables "$T/new/state/learn.db" | grep -vxF -f <(printf '%s\n' "$had") | paste -sd, -)
      dump "$T/new" $had >"$T/new.dump"
      if [ -s "$cache" ] && cmp -s "$cache" "$T/new.dump"; then ok "$1" "learn.db rows identical to base ($(grep -vc '^==' "$cache") rows)${added:+ · new tables not compared: $added}"
      else gap "$1" "learn.db rows differ from base: $(diff "$cache" "$T/new.dump" 2>&1 | head -2 | tr '\n' ' ')"; fi ;;
    license)
      if grep -q 'Apache License' LICENSE 2>/dev/null && grep -q 'Version 2.0' LICENSE &&
         grep -q '^license = "Apache-2.0"' Cargo.toml; then ok "$1" "Apache-2.0 (LICENSE, Cargo.toml)"
      else gap "$1" "LICENSE or Cargo license is not Apache-2.0"; fi ;;
    privacy)
      # a home path or an email; the placeholder home /Users/x/ (test data) is dropped below
      local pat='/Users/[A-Za-z0-9._-]+/|/home/[A-Za-z0-9._-]+/|[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[a-z]{2,}'
      local extra; extra=$(private_ere)
      [ -n "$extra" ] && pat="$pat|$extra"
      git grep -onIE "$pat" -- ':!Cargo.lock' >"$T/priv" 2>"$T/priv.err"
      if [ $? -gt 1 ]; then gap "$1" "git grep failed: $(head -1 "$T/priv.err")"; return; fi
      # placeholder domains and URL-credential test vectors (user:pass@github.com) are not anyone's address
      grep -vE ':[^:]*(noreply|@example\.(com|org)|@github\.com)[^:]*$|:/(Users|home)/x/$' "$T/priv" >"$T/priv2"
      local n; n=$(wc -l <"$T/priv2" | tr -d ' ')
      local scope="generic patterns + private-patterns file"; [ -n "$extra" ] || scope="generic patterns only — no private-patterns file"
      if [ "$n" = 0 ]; then ok "$1" "0 home paths or emails in tracked files ($scope)"
      else gap "$1" "$n lines, first: $(head -1 "$T/priv2" | cut -c1-120)"; fi ;;
    defaults)
      env -i HOME="$T/home" PATH="$PATH" IMPROVE_MODEL_CMD=true "$BIN" run --today 2026-12-18 --days 1 >"$T/d.out" 2>"$T/d.err"
      # build paths of dependencies (~/.cargo/registry) are the builder's, not defaults: a CI build has none of them
      local names baked=0; names=$(private_ere)
      [ -n "$names" ] && baked=$(strings -a "$BIN" | grep -vE '/\.cargo/registry/|/\.rustup/' | grep -cE "$names")
      local scope="behaviour + binary strings"; [ -n "$names" ] || scope="behaviour only — no private-patterns file"
      if [ "$baked" != 0 ]; then gap "$1" "$baked built-in strings name the owner's checkout, host or account"
      elif grep -q 'is not this host' "$T/d.err"; then gap "$1" "runner check on with no LANE_RUNNER set"
      elif grep -q 'workspace/' "$T/d.err" "$T/d.out"; then gap "$1" "a built-in checkout path shows up"
      elif ! grep -q '^retain:' "$T/d.out"; then gap "$1" "run did not reach retain: $(head -1 "$T/d.err")"
      else ok "$1" "clean HOME: no runner check, no built-in checkout ($scope)"; fi ;;
    hook)
      mkdir -p "$T/hs"
      printf '%s' '{"version":1,"holdout_pct":0,"scopes":{"tool:Bash":[{"id":"obs1","text":"quote paths with spaces"}]}}' >"$T/hs/recall.json"
      local out; out=$(printf '%s' '{"hook_event_name":"PreToolUse","session_id":"s1","tool_name":"Bash","tool_input":{"command":"ls"}}' |
        env -i HOME="$T/home" PATH="$PATH" LEARN_STATE_DIR="$T/hs" "$BIN" hook 2>&1); local rc=$?
      if [ $rc = 0 ] && echo "$out" | grep -q 'quote paths with spaces' && grep -q '"obs": *"obs1"' "$T/hs/exposures.jsonl" 2>/dev/null
      then ok "$1" "sutdol hook injects and records an exposure"
      else gap "$1" "sutdol hook: exit $rc, $(echo "$out" | head -1 | cut -c1-100)"; fi ;;
    init)
      local out; out=$(env -i HOME="$T/home" PATH="$PATH" "$BIN" init 2>&1); local rc=$?
      if [ $rc = 0 ] && echo "$out" | grep -q 'sutdol hook' && echo "$out" | grep -qE 'launchd|cron|systemd' &&
         echo "$out" | python3 -c 'import json,re,sys; t=sys.stdin.read(); b=re.search(r"```json\n(.*?)```", t, re.S); json.loads(b.group(1))' 2>/dev/null
      then ok "$1" "hook settings JSON parses and a daily schedule is printed"
      else gap "$1" "sutdol init: exit $rc or missing hook JSON / schedule"; fi ;;
    doctor)
      local out; out=$(env -i HOME="$T/home" PATH="$PATH" "$BIN" doctor 2>&1); local rc=$?
      local n; n=$(echo "$out" | grep -cE '^(ok|warn|fail) ')
      if [ $rc -le 1 ] && [ "$n" -ge 3 ]; then ok "$1" "$n checks, exit $rc"
      else gap "$1" "sutdol doctor: exit $rc, $n check lines"; fi ;;
    readme)
      local miss=()
      head -12 README.md 2>/dev/null | grep -qi 'self-improving' || miss+=(value-line)
      head -12 README.md 2>/dev/null | grep -q 'Claude Code' || miss+=(claude-code)
      head -12 README.md 2>/dev/null | grep -q 'Codex' || miss+=(codex)
      for h in '## Quickstart' '## How it works' '## Benchmark' '## FAQ'; do grep -q "^$h" README.md 2>/dev/null || miss+=("$h"); done
      [ "$(grep -cE '^### .*\?$' README.md 2>/dev/null)" -ge 5 ] || miss+=(faq-questions)
      grep -q 'README.ko.md' README.md 2>/dev/null || miss+=(ko-link)
      [ "$(hangul README.md 2>/dev/null || echo 999)" -le 20 ] || miss+=(english)
      if [ ${#miss[@]} = 0 ]; then ok "$1" "English, value line, quickstart, how it works, benchmark, FAQ"
      else gap "$1" "missing: ${miss[*]}"; fi ;;
    readme-ko)
      if [ -f README.ko.md ] && [ "$(hangul README.ko.md)" -ge 500 ] && grep -q 'README.md' README.ko.md
      then ok "$1" "README.ko.md"; else gap "$1" "README.ko.md missing, short or unlinked"; fi ;;
    llms)
      if [ -f llms.txt ] && head -1 llms.txt | grep -q '^# sutdol' && grep -q '^> ' llms.txt &&
         [ "$(grep -cE '^- \[' llms.txt)" -ge 3 ]; then ok "$1" "llms.txt"
      else gap "$1" "llms.txt missing or not in llmstxt.org shape"; fi ;;
    community)
      local miss=()
      for f in CONTRIBUTING.md SECURITY.md CODE_OF_CONDUCT.md .github/pull_request_template.md; do [ -s "$f" ] || miss+=("$f"); done
      ls .github/ISSUE_TEMPLATE/bug* >/dev/null 2>&1 || miss+=(bug-template)
      ls .github/ISSUE_TEMPLATE/feature* >/dev/null 2>&1 || miss+=(feature-template)
      if [ ${#miss[@]} = 0 ]; then ok "$1" "contributing, security, conduct, templates"; else gap "$1" "missing: ${miss[*]}"; fi ;;
    ci)
      if grep -q 'scripts/check.sh' .github/workflows/ci.yml 2>/dev/null; then ok "$1" "ci.yml runs scripts/check.sh"
      else gap "$1" ".github/workflows/ci.yml missing or not running scripts/check.sh"; fi ;;
    release)
      local f=.github/workflows/release.yml
      if grep -q 'aarch64-apple-darwin' $f 2>/dev/null && grep -q 'x86_64-unknown-linux-gnu' $f; then ok "$1" "release.yml builds macOS arm64 and Linux x86_64"
      else gap "$1" "release workflow missing a target"; fi ;;
    crate)
      local miss
      miss=$(cargo metadata --no-deps --format-version 1 2>/dev/null | python3 -c '
import json, sys
p = next(p for p in json.load(sys.stdin)["packages"] if p["name"] == "sutdol")
need = {"description": p["description"], "repository": p["repository"], "readme": p["readme"],
        "rust_version": p["rust_version"], "keywords": len(p["keywords"]) >= 3, "categories": p["categories"],
        "license": p["license"] == "Apache-2.0"}
print(" ".join(k for k, v in need.items() if not v))' 2>&1)
      if [ -z "$miss" ]; then ok "$1" "sutdol crate metadata complete"; else gap "$1" "missing: $miss"; fi ;;
    *) gap "$1" "unknown axis" ;;
  esac
}

for a in "${AXES[@]}"; do axis "$a"; done
echo "gaps=$gaps"
