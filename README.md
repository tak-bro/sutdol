# sutdol · A/B-tested memory for Claude Code and Codex CLI

[![In two simulated trials, reminders cut repeat mistakes from 10 to 2 per 20 sessions. Human corrections stayed at 1 for win but rose to 9 for guard.](docs/assets/demo.svg)](#reading-the-results)

[![CI](https://github.com/tak-bro/sutdol/actions/workflows/ci.yml/badge.svg)](https://github.com/tak-bro/sutdol/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Rust 1.89+](https://img.shields.io/badge/rust-1.89%2B-orange.svg)](Cargo.toml)
[한국어](README.ko.md)

**In both examples, the same mistake recurred in 2 of 20 sessions, down from 10.** In the second, you had to step in during 9 sessions instead of 1.

sutdol is a self-improving memory for coding agents. It finds recurring failures in your session history,
shows a reminder in some sessions and compares how often the same failure recurs with and without that reminder.
It also tracks how often you have to step in.

[Quickstart](#quickstart) · [How it works](#how-it-works) · [Privacy](#what-leaves-my-machine) · [Commands](#commands) · [FAQ](#faq)

## Quickstart

Install with Rust 1.89 or later on macOS or Linux. Then scan the last seven completed UTC days.

```sh
cargo install --git https://github.com/tak-bro/sutdol --locked sutdol
sutdol scan --days 7
```

For a prebuilt binary, check [Releases](https://github.com/tak-bro/sutdol/releases) for a version with `scan`.
You can verify the downloaded archive with `gh attestation verify <archive.tar.gz> --repo tak-bro/sutdol`.

The scan reads local Claude Code, Codex CLI and pi transcripts. It needs no model or hooks and writes no state.
Here's an example from the [three-agent test](crates/cli/tests/scan.rs).

```text
  ·····●●  Stale edit · 3 sessions · 2 days · 4 events
    Re-read the changed file and reconcile concurrent edits before retrying a write.
```

Four edits failed across three sessions because a file changed after the agent read it.
Each mark represents a day, oldest first. The two filled circles show when it happened.

**No session history yet?** Run `sutdol demo` to try the A/B decision on synthetic data.
From a clone, use `cargo run --locked -- demo` or install with `cargo install --locked --path crates/cli`.

### Try a reminder without an extra model

```sh
sutdol local          # Find repeated failures and start trials
sutdol local init     # Print hook settings and a daily job
```

1. Copy the hooks you need into `~/.claude/settings.json` or `~/.codex/hooks.json`. Keep your other hooks.
   In Codex, trust the new hooks in `/hooks`.
2. Install the printed launchd job on macOS or cron entry on Linux. It runs `sutdol local run` daily at noon.
   To run it by hand, use the same command.
3. Use your agent as usual. After the next daily run, check `sutdol local impact` for repeat mistakes,
   human corrections and how many more sessions each group needs.

For the stale edit above, two separate sessions must hit the same built-in error pattern with the same tool.
The next eligible `Edit` call can then get the reminder. A `Read` call won't trigger it.
The scan groups failures across tools, so a scan suggestion may need more evidence before it enters a trial.

### Choose how sutdol learns

Use one set of sutdol hooks per agent. Running both can show the same advice twice and distort the comparison.

| | Built-in reminders | Model-written lessons |
|---|---|---|
| Daily command | `sutdol local run` | `sutdol run` |
| Evidence | Known errors by tool or shell program | Tool failures and your corrections |
| Lesson text | Fixed advice selected from observed failures | Your model writes a lesson for the relevant project, skill or tool |
| What happens after a win | The reminder stays in the hook | The lesson can move into project memory, a skill or global rules |
| View results | `sutdol local impact` | `sutdol impact` |

### Set up model-written lessons

The default model command uses the Claude CLI with Haiku. Set `IMPROVE_MODEL_CMD` to use another command.
If you only use Codex, set `SUTDOL_SOURCES=codex` for the daily job as well as your shell.

**Before running this mode**, review [where winning lessons go](#where-winning-lessons-go).
It can edit project memory. With a configured repository it can also open issues and merge skill PRs automatically.

```sh
sutdol init      # Print hooks and the daily job for this mode
sutdol doctor    # Check prerequisites after copying the settings
sutdol run       # Read transcripts, write lessons and evaluate trials
sutdol status    # Inspect collected evidence and active lessons
sutdol impact    # Compare shown and hidden sessions
```

Both init commands print instructions and leave your files alone. The schedules capture your current `PATH`.
Pass other environment overrides to the daily job and hooks wherever they apply.

## How it works

![A mistake recurs, a reminder goes to some sessions, and sutdol compares outcomes with the holdout group](docs/assets/how-it-works.png)

Each lesson gets its own experiment. The hook assigns each session to a group for that lesson.
By default, it withholds the reminder in 30% of sessions. Both groups leave a record of the first opportunity to show it.

The hook allows up to 3 reminders and 600 characters per call, with a limit of 12 reminders per session.
A given lesson appears at most once per session. Crowded lists rotate by session so lower-ranked reminders also get
tested.

![A recorded hook call shows a hand-written lesson in session A and withholds it in session B](docs/assets/demo.gif)

The recording uses a hand-written lesson for `gh pr create`. Session B sees nothing.
Its exposure still counts toward the comparison.

### Reading the results

Each eligible session counts once per lesson. sutdol looks for a repeat failure and a human correction
after the first exposure, using only days with completed collection. The unit is a session, so ten retries in
one session count as one recurrence.

These independent examples come from `sutdol demo`. In each column, the group that saw the reminder comes first.

| Verdict | Repeat mistake | Human correction | Interpretation |
|---|---|---|---|
| `wait` | 1/10 vs 10/20 | 1/10 vs 1/20 | At least one group has fewer than 15 sessions |
| `open` | 15/40 vs 16/40 | 1/40 vs 1/40 | No clear difference yet |
| `win` | 3/40 vs 16/40 | 1/40 vs 1/40 | Fewer repeats |
| `guard` | 3/40 vs 16/40 | 9/40 vs 1/40 | Fewer repeats, but you had to intervene more often |
| `loss` | 16/40 vs 3/40 | 1/40 vs 1/40 | More repeats |
| `flat` | 14/280 vs 6/120 | 9/280 vs 4/120 | No win after 400 sessions |

The judge looks at every trial daily, so it uses a sequential test (p < 0.1) that stays valid under repeated looks.
In simulated trials, fewer than 5% of lessons without any effect won. A rise in corrections can block a win.
Two consecutive recorded wins make a lesson a `winner`. Two consecutive losses retire it.
A lesson that has not won after 400 sessions is retired as well, which frees its place for another one.
The same verdict on unchanged counts doesn't count twice. In local mode, expiring old sessions alone
cannot confirm a second win or loss.

The impact commands show both the saved status and the comparison with currently retained exposures.
They never change a verdict. A current `win` beside an `active` lesson can mean it still needs a second win.

### Where winning lessons go

Local winners stay in recall. Local mode never calls a model, edits your project, opens PRs or sends notifications.

In model mode, `retain` extracts facts, `consolidate` groups them into lessons and `judge` evaluates the results.
A pending winner that stops winning needs two consecutive wins again before sutdol applies it.
If the model revises a lesson after its trial begins, the new version inherits the supporting evidence
and starts a fresh trial. Its predecessor keeps the old results.

| Scope | Action in model mode | How to undo it |
|---|---|---|
| `project:` | Writes to the project's `MEMORY.md` under `## Learned` | Delete the line marked `<!-- obs:<id> -->`. A promoted ID stays promoted. |
| `skill:` | Updates `SKILL.md` via PR. After local CI passes, sutdol attempts `gh pr merge --squash --admin`. | Revert the merged change. |
| `tool:`, `bash:`, `hook:` | Opens a draft PR for `claude/rules/learned.md` | Close the PR to decline it, or revert it after merge. |

Skill and global-rule PRs require a checkout configured through `IMPROVE_REPO` or `AGENT_CONFIG` and an authenticated GitHub CLI.
`SUTDOL_MEMORY=0` disables project memory and global rules. Skill PRs and issue routing remain enabled.

Model mode can also suggest a new skill. It looks for the same three consecutive steps across at least three sessions
on at least two days. A skill or slash command covering the sequence rules it out.
If no installed skill mentions all three steps,
sutdol can file a candidate through `LEARN_ISSUE_CMD` with `--no-merge`. It creates at most one new candidate per consolidation run. Candidates never appear as reminders.

## Commands

| Command | What it does |
|---|---|
| `sutdol scan` | Rank recurring patterns by distinct sessions and group corrections by the preceding action |
| `sutdol scan --details` | Include all recurring normalized error signatures. Review for private text before sharing. |
| `sutdol scan --rules` | Print Markdown suggestions for `AGENTS.md` or `CLAUDE.md`. These haven't passed A/B testing. |
| `sutdol demo` | Run the five synthetic examples offline |
| `sutdol local` or `sutdol local run` | Collect local evidence, judge built-in reminders and refresh the hook index |
| `sutdol local init` or `sutdol init` | Print setup instructions for the selected mode |
| `sutdol local hook` or `sutdol hook` | Read agent JSON on stdin. Add `--codex` for Codex CLI. |
| `sutdol local impact` or `sutdol impact` | Read per-lesson A/B results |
| `sutdol doctor` | Check model-mode prerequisites. Exit 1 means a required check failed. |
| `sutdol run` | Run all three model stages. Check stderr even on exit 0 because later stages still run after a failure. |
| `sutdol run --strict` | The same run, but exit 1 when a stage failed, a model call gave no answer or a transcript could not be read. A `partial:` line names each stage's result. |
| `sutdol retain [--rebuild]` | Collect events and facts. Rebuild revisits completed days within the daily extraction budget. |
| `sutdol consolidate` | Update lessons and `recall.json` |
| `sutdol judge` | Record verdicts, apply winners, follow pending PRs and route issues |
| `sutdol status` | Show counts and up to 20 active or winning observations in model mode |

`--days N` and `--today YYYY-MM-DD` select completed UTC days before the given date.
`scan` and `local run` default to 14 days and accept 1–365. The scan calendar appears for windows up to 31 days.
`run` and `retain` default to 3 days.

`sutdol --help` says what each command does and whether it writes. A failed command ends stderr with a `fix:` line
and a `retry:` line. What an agent calling sutdol can rely on is in the [agent contract](docs/agent-contract.md).

## Configuration

All settings are environment variables. The defaults below apply when unset.

| Variable | Default | Purpose |
|---|---|---|
| `SUTDOL_SOURCES` | `claude,codex,pi` | Comma-separated transcript sources |
| `CLAUDE_PROJECTS_DIR` | `~/.claude/projects` | Claude Code transcripts and project memory |
| `CODEX_SESSIONS_DIR` | `$CODEX_HOME/sessions` or `~/.codex/sessions` | Codex transcripts |
| `PI_CODING_AGENT_SESSION_DIR` | `~/.pi/agent/sessions` | pi transcripts |
| `LEARN_STATE_DIR` | `~/.claude/state/learn` | Model state at the root, local trials in `local/` |
| `LEARN_HOLDOUT_PCT` | `30` | Percent withheld per lesson, 0–90. Keep it above zero for comparisons. |
| `LEARN_MODEL` | `haiku` | Model for the default Claude command |
| `IMPROVE_MODEL_CMD` | `claude -p` | Model command that reads the prompt from stdin |
| `SUTDOL_MEMORY` | On | Set to `0` to disable project memory and global rules |
| `IMPROVE_REPO` | `AGENT_CONFIG` if set | Checkout for skill and global-rule PRs |
| `IMPROVE_BASE` | `origin/main` | Base for those PRs |
| `LEARN_ISSUE_CMD` | `python3 <repo>/claude/tools/issue-graph.py` | File bug, configuration and skill-candidate issues |
| `SUTDOL_SKILL_DIRS` | Agent and repository skill folders | Colon-separated directories to search for existing skills |
| `CI_CMD` / `GH_CMD` / `NOTIFY_CMD` | `bash .github/ci/run.sh all` / `gh` / `hwip notify` | CI, GitHub and notification commands |
| `LANE_RUNNER` | Any host | Limit the three model stages to a named host |

By default, sutdol searches `~/.claude/skills`, `~/.agents/skills`, `~/.codex/skills`, `~/.pi/agent/skills`,
and the checkout's `agent-skills` and `claude/skills` directories. See [config.rs](crates/core/src/config.rs) for the full list of defaults.

## FAQ

### What leaves my machine?

`demo`, `scan` and `local` make no model requests. A hook places the selected text in your coding agent's context.
In model mode, the configured command receives scrubbed prompts that can include transcript excerpts.
Redaction covers known secret patterns. GitHub, issue and notification commands can also send data externally.
Treat `scan --details` output and stderr as private because they can contain error text and local paths.

### Where is the data stored?

Use a private `LEARN_STATE_DIR`. Each mode has its own SQLite database (`learn.db`), hook index (`recall.json`)
and exposure log (`exposures.jsonl`). Local mode stores identifiers, timestamps, tool or program names and fixed advice.
It skips prompt and error bodies. Local runs check for existing symlinks to shared state and exclude expired exposures from scoring. Model mode also keeps scrubbed evidence. Promotion failures can leave CI logs
under `~/.claude/state/self-improve/ci-logs/`.

### Which agents can receive reminders?

Claude Code and Codex CLI support hooks. You can use either on its own. pi contributes transcripts only.
To stop, remove sutdol's hooks and daily job.

### Why are there no results yet?

Run `sutdol scan` to check your source paths and date range. An incomplete scan won't export rules.
For a trial, check that the hook and scheduled job use the same mode and state directory.
`status` counts sessions that support a lesson. `impact` counts sessions eligible for comparison.

### What does model mode cost?

It depends on your model provider. Fact extraction offers the model up to 80 events per day across all agents,
in batches of 10. Consolidation makes additional calls. Local trials use no model tokens to generate advice.

### How do I troubleshoot a failed run?

Check stderr and run `sutdol doctor` for model mode. If a transcript is unreadable, check its permissions and retry.
After two failed attempts to apply a lesson, inspect `promote-failed` entries in the SQLite `history` table.

## Benchmark

The [streaming and parallel parsing benchmark](https://github.com/tak-bro/sutdol/pull/9) measured
`sutdol retain --days 14` on a frozen snapshot with a stub model. It measures ingestion time, excluding real model latency.

| Implementation | Median wall time | Peak memory |
|---|---:|---:|
| Single thread, whole files | 50.06 s | 10.32 GB |
| Streaming, up to 8 workers | 3.85 s | 241 MB |

The benchmark ran three times on an Apple M3 Max with 16 CPU cores running macOS 27. The snapshot included 13,415 Claude Code transcripts (2.28 GB, largest file 497 MB),
221 MB of Codex data and 34 MB of pi data. To repeat the benchmark on macOS, set `SUTDOL_BENCH_SNAP`
to a directory containing `claude/`, `codex/` and `pi/`, then run [scripts/bench.sh](scripts/bench.sh).

## Development

```sh
scripts/check.sh      # Format check, Clippy and workspace tests
scripts/oss-score.sh  # Open-source readiness checks
```

sutdol ships as a single Rust binary. The name *sutdol* (숫돌) means whetstone in Korean.

[Contributing](CONTRIBUTING.md) · [Security](SECURITY.md) · [Design notes in Korean](docs/design.ko.md) · [MIT](LICENSE)
