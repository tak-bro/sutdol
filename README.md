# sutdol

**A self-improving memory for AI coding agents.** sutdol watches your Claude Code, Codex CLI and pi sessions, turns the
mistakes your agent keeps repeating into one-line lessons, A/B-tests every lesson against a holdout group of sessions,
and keeps only the lessons that measurably cut the mistake. One Rust binary, state in SQLite, nothing leaves your machine
except the redacted text sent to the model you already use.

[![ci](https://github.com/tak-bro/sutdol/actions/workflows/ci.yml/badge.svg)](https://github.com/tak-bro/sutdol/actions/workflows/ci.yml)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)

[한국어](README.ko.md)

## Why

Coding agents forget. The same `gh` flag gets wrong, the same test gets weakened, the same correction gets typed again
tomorrow. The usual fix is a growing `CLAUDE.md` or `AGENTS.md` of rules written on a hunch, and nobody checks whether a
rule helped. sutdol closes that loop with an experiment:

- **The eval is the ceiling.** Every lesson is judged by one question: did the mistake come back less often?
- **The agent never grades itself.** A model writes the lesson text; a holdout A/B test (one-sided, at least 15 sessions
  per arm) decides whether it stays.
- **One number is not enough.** A lesson that lowers the mistake but raises human corrections is blocked by a guard.

## Quickstart

```bash
cargo install --git https://github.com/tak-bro/sutdol --locked sutdol   # or a release binary (gh attestation verify)
sutdol init      # prints the hook settings for Claude Code / Codex and a daily schedule — paste them
sutdol doctor    # one ok / warn / fail line per prerequisite
sutdol run       # retain → consolidate → judge, once (the schedule then runs it daily)
sutdol status    # events, facts, lessons under test
```

You need: the `claude` CLI (lessons are written by `claude -p --model haiku`; any other command works through
`IMPROVE_MODEL_CMD`), and at least one agent whose sessions live on this machine.

## How it works

```mermaid
flowchart LR
  T[Agent transcripts<br/>Claude Code · Codex · pi] -->|retain| E[Events<br/>failed calls · human corrections]
  E -->|consolidate| L[Lessons<br/>one line per scope]
  L -->|recall.json| H{{sutdol hook}}
  H -->|treat: shown| S1[Sessions]
  H -->|holdout: hidden, logged| S2[Sessions]
  S1 & S2 -->|judge: one-sided A/B + correction guard| W[Winner]
  W -->|land| M[MEMORY.md · SKILL.md · rules PR]
```

1. **retain** reads your agent transcripts and stores every failed tool call and every correction a person typed as an
   event, secrets redacted.
2. **consolidate** asks the model to merge facts of one scope (`skill:`, `tool:`, `bash:`, `hook:`, `project:`) into
   a one-line lesson and writes `recall.json`.
3. **sutdol hook** runs before matching tool calls and prompts. Per session it either shows a lesson (treat) or hides it
   (holdout, 30% by default) and logs the exposure either way.
4. **judge** compares how often the mistake came back in each arm. A lesson whose treat arm is better (one-sided p < 0.1) twice in a
   row becomes a `winner`; one that is worse twice in a row is retired; one that wins but raises human corrections is held
   back by the correction guard.
5. **land** writes a winner where the agent will read it: a project lesson into that project's `MEMORY.md`, a skill
   lesson into its `SKILL.md` (pull request), a tool lesson into a global rules file (draft pull request for a person to
   merge).

## Benchmark

`sutdol retain --days 14` on a frozen snapshot of real sessions: 13,415 Claude Code transcripts (2.28 GB, largest file
497 MB) plus Codex (221 MB) and pi (34 MB) sessions. Apple M3 Max, 16 cores, macOS 27, median of 3 runs
(`scripts/bench.sh`). The output rows are identical to a main-branch build without these changes (10,577 rows).

| version | wall time | peak memory |
|---|---|---|
| 0.1.0 before streaming | 50.06 s | 10.32 GB |
| current | **3.85 s** (13.0×) | **241 MB** (43×) |

What changed: transcripts stream a line at a time instead of loading whole, up to 8 threads walk them in parallel
(results merged in listing order), and the secret scrubber skips each regex whose required literal is absent.

## Commands

| command | what it does |
|---|---|
| `sutdol run [--today D] [--days N]` | retain → consolidate → judge. A failing step is reported on stderr and the next one runs (exit 0) |
| `sutdol retain [--today D] [--days N] [--rebuild]` | transcripts → events and facts (default: the last 3 finished days) |
| `sutdol consolidate` | facts → lessons, writes `recall.json` |
| `sutdol judge` | holdout verdicts, lands winners, routes bug and config observations to issues |
| `sutdol status` | counts and the 20 lessons under test (read-only) |
| `sutdol hook [--codex]` | the recall hook: JSON payload on stdin, hook output on stdout, never fails a call |
| `sutdol init` | prints hook settings and a daily schedule for this binary (writes nothing) |
| `sutdol doctor` | checks every prerequisite; exit 1 when learning cannot work |

## Configuration

Everything is an environment variable; nothing is required.

| variable | default | meaning |
|---|---|---|
| `LEARN_STATE_DIR` | `~/.claude/state/learn` | `learn.db`, `recall.json`, `exposures.jsonl` |
| `LEARN_MODEL` | `haiku` | model that writes lessons |
| `LEARN_HOLDOUT_PCT` | `30` | share of sessions in the holdout arm (0–90) |
| `IMPROVE_MODEL_CMD` | `claude -p` | command that gets the prompt on stdin |
| `SUTDOL_SOURCES` | `claude,codex,pi` | which agents to read |
| `CLAUDE_PROJECTS_DIR` | `~/.claude/projects` | Claude Code transcripts and project memory |
| `CODEX_SESSIONS_DIR` | `$CODEX_HOME/sessions`, else `~/.codex/sessions` | Codex sessions |
| `PI_CODING_AGENT_SESSION_DIR` | `~/.pi/agent/sessions` | pi sessions |
| `SUTDOL_MEMORY` | on | `0` turns off landing in `MEMORY.md` and global rules |
| `IMPROVE_REPO` (or `AGENT_CONFIG`) | none | checkout where skill lessons and global rules land as pull requests; none = project lessons only |
| `LEARN_ISSUE_CMD` | `python3 <repo>/claude/tools/issue-graph.py` | command that files a bug or config observation (set it when your `IMPROVE_REPO` has no such script; `sutdol doctor` warns) |
| `GH_CMD` · `CI_CMD` · `NOTIFY_CMD` | `gh` · `bash .github/ci/run.sh all` · `hwip notify` | pull requests, the landing repo's CI (set `CI_CMD` when the repo has no `.github/ci/run.sh`; `sutdol doctor` warns), a notification (only logged when the command is missing) |
| `LANE_RUNNER` | none | run only on the host with this name |

## How sutdol compares

| approach | what decides a rule stays | cost of a bad rule |
|---|---|---|
| hand-written `CLAUDE.md` / `AGENTS.md` | your judgement | stays until someone notices |
| memory store that injects everything it saved | nothing | every session pays its tokens |
| **sutdol** | a holdout A/B test per lesson, plus a guard on human corrections | retired automatically after it loses |

## FAQ

### Does sutdol send my code or transcripts anywhere?
No service is involved. Transcripts are read locally and stored in a local SQLite file. The only text that leaves the
machine is what the model command you configure receives (by default your own `claude` CLI), and every line passes
through the secret scrubber first: API keys, GitHub tokens, JWTs, PEM keys, `NAME_KEY=value` pairs, bearer tokens and URL
credentials are replaced.

### Which coding agents does it support?
Claude Code, Codex CLI and pi are read. Lessons are shown through hooks in Claude Code and Codex; pi sessions are
collected and counted but not shown lessons yet.

### How long until the first lesson wins?
A lesson needs at least 15 sessions in each arm that touch its scope, and two winning verdicts in a row. With daily use
of a busy scope that is usually one to three weeks. `sutdol status` shows how many sessions each lesson has.

### How does it stop a lesson that makes the agent worse?
Two ways. A lesson whose mistake comes back more often in the treat arm than in the holdout (one-sided p < 0.1, twice in
a row) is retired; one with no clear effect stays under test. A lesson that lowers the mistake but raises how often a
person corrects the agent is held back by the correction guard, so lessons that only make the agent avoid a tool do not
win.

### Can I undo a lesson?
Yes. Lines written to `MEMORY.md` carry an `<!-- obs:<id> -->` marker; delete the line and sutdol never writes that id
again. Skill and global-rule lessons arrive as pull requests you can close or revert.

### What does it cost to run?
Fact extraction offers the model at most 80 events per day across all agents (10 per call), with the small model by
default. Parsing is local:
two weeks of heavy use (2.5 GB of transcripts) take about 4 seconds.

### Is Linux supported?
Yes for the binary and CI (macOS and Linux). `scripts/bench.sh` uses the BSD `time -l` of macOS.

## Development

```bash
scripts/check.sh          # cargo fmt --check · clippy -D warnings · tests — the CI gate
scripts/oss-score.sh      # open-source readiness scorecard, last line gaps=<n>
scripts/bench.sh          # retain benchmark on a frozen snapshot (SUTDOL_BENCH_SNAP)
```

See [CONTRIBUTING.md](CONTRIBUTING.md). Security reports: [SECURITY.md](SECURITY.md).

## License

[Apache License 2.0](LICENSE).
