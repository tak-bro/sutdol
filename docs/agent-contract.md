# Agent contract

sutdol is called by coding agents as often as by people: a scheduled agent runs `sutdol run`, a session hook runs
`sutdol hook`, and an agent debugging its own memory runs `sutdol doctor` or `sutdol status`. This page states what
those callers can rely on. `scripts/agent-score.sh` checks every line of it and prints `gaps=<n>` last.

## A workflow, not an agent

The next step is always decided by code. `sutdol run` is retain, then consolidate, then judge, in that order, once
each. A model is called inside consolidate and retain to write text under a JSON schema. It is given no tools, its
answer never chooses the next step, and a failed or empty answer only leaves that step's text unwritten.

The path can be drawn in advance, so a model-owned loop would add cost and variance and take away the reproducible
A/B verdict. The loop row below is therefore absent on purpose.

## Harness elements

Each element of an agent harness is either present, with tests that prove it, or absent, with the reason.

<!-- harness:start -->
| element | status | evidence |
|---|---|---|
| loop | absent | The stage order is fixed in code and a model answer never picks the next step, so there is no model-owned loop to bound. |
| tools | present | `model::tests::argv_has_compact_schema_and_no_tools` |
| state | present | `store::tests::creates_owner_only_db_with_every_table` |
| history | present | `retain::tests::errors_and_corrections_become_events`, `source::claude_code::tests::walk_order_skips_subagents_observers_and_old_files` |
| memory | present | `project_winner_lands_one_line_and_is_idempotent`, `follow_proposed_lesson_stays_in_recall_json` |
| knowledge | present | `global_winner_opens_a_draft_pr_and_is_proposed` |
| permission | present | `act::tests::protected_paths_match_issue_graph`, `global_unprotected_rules_dir_is_refused`, `refuse_symlinked_memory_file` |
| limits | present | `model::tests::a_child_holding_the_pipes_cannot_outlast_the_deadline`, `hook::rotation_tests::rotating_trials_share_the_call_budget_without_starving_lower_ranks`, `refuse_over_200_lines_writes_nothing` |
| observability | present | `setup::tests::doctor_on_an_empty_home_fails_only_what_blocks_learning`, `project_status_counts_proposed_and_declined_only_when_present` |
<!-- harness:end -->

What each row means here:

- **tools**: the model call passes `--tools ""`, so the model can only return text. sutdol's own actions are its subcommands.
- **state**: `learn.db` under `LEARN_STATE_DIR`, created owner-only.
- **history**: the agents' own transcripts, read and never written.
- **memory**: winning lessons in `recall.json` and in a project's `MEMORY.md`.
- **knowledge**: lessons scoped to a skill or a global rule land in the files agents already read, through a draft pull request.
- **permission**: sutdol never merges a pull request, writes only to protected rule paths through a pull request, and refuses symlinked memory paths.
- **limits**: a deadline on every model call, a per-call and per-session cap on recalled lessons, a 200-line cap on `MEMORY.md`.
- **observability**: `sutdol doctor`, `sutdol status` and `sutdol impact`.

## Failed calls

A call that fails keeps the error line it always had, then adds two lines on stderr:

```text
sutdol: retain failed: Invalid isoformat string: 'nope'
fix: pass --today as YYYY-MM-DD, a UTC date such as 2026-12-19
retry: same error until the fix, then safe to run again
```

- `fix:` names what to change: a flag value, a path, an environment variable, or the next command to run.
- `retry:` says whether calling again unchanged gives another answer. It does only when the cause is outside the
  call, such as another sutdol process holding the state.
- Exit 2 is a usage error: the usage text sits between the error line and `fix:`, and nothing ran.
- Exit 1 is a failure while running. `sutdol doctor` keeps its `ok|warn|fail` lines on stdout and adds the two
  lines on stderr when a check fails.
- `fix:` falls back to `sutdol doctor` for an error sutdol does not recognise, and `retry:` then says the cause is
  unknown instead of promising the same result. Advice that costs something, such as moving `learn.db` aside, is given
  only for SQLite's own error text, never for a message that merely contains a similar word.
- `sutdol run` keeps the reference behaviour: it exits 0, prints one `self-improve: <stage> failed: Error: …` line per
  failed stage and runs the next stage anyway.
- `sutdol run --strict` runs the same way and then tells the caller whether all the work was done. A scheduled agent
  should call this form. It exits 1 after a `partial:` line, followed by `fix:` and `retry:`, when a stage
  - failed (`judge failed`),
  - finished with model calls that gave no answer (`retain degraded (model errors 1)`), or
  - could not read every transcript of the window (`retain incomplete (days unread 3)`, with `, model errors 1`
    added when a model call failed in the same run), or
  - could not land a winning lesson in `MEMORY.md` or as a pull request (`judge incomplete (landings failed 1)`). The count is the failed landings recorded in
    the state while judge ran. If it cannot be read, the line says `judge unchecked (landing history unreadable)`
    and the run still exits 1.

  A full line reads `partial: retain ok, consolidate degraded (model errors 2), judge failed`. Each kind of trouble gets its
  own `fix:` and `retry:` pair (unread transcripts, model calls, landings, the first failed stage), so stderr can end with more
  than one pair.
- A stage this machine is configured not to run shows as `skipped` on that `partial:` line, so "nothing ran" never
  looks like "all done". The exit code stays 0.
- `sutdol hook` is the other exception: it runs inside an agent session, so on any input it exits 0 and prints either one
  JSON line or nothing.

Running a command again is safe: `retain` stores only rows it does not have yet, and a lesson lands once per
observation id.

## Choosing a command

`sutdol --help` has one entry per command, grouped by what it touches: commands that write nothing, commands that
write state under `LEARN_STATE_DIR`, and the hook that runs inside an agent session. It ends with the exit codes.
`llms.txt` lists the same commands.

A stage run on its own (`sutdol retain`, `sutdol consolidate`, `sutdol judge`) exits 1 only on an error. The finer
results above (unread days, model calls without an answer, failed landings) are reported by `run --strict`.
