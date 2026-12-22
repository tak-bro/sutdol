# Contributing to sutdol

Thanks for helping. sutdol is small on purpose: one Rust binary, state in SQLite, no service to run.

## Before you open a pull request

1. Open an issue first for anything bigger than a bug fix, so we can agree on the shape before you write it.
2. Run the local CI. It is the same check GitHub Actions runs:

   ```bash
   scripts/check.sh   # cargo fmt --check · cargo clippy -D warnings · cargo test
   ```

3. Keep behaviour changes and refactors in separate commits.

## Rules the code follows

- **Every learning step is judged by numbers, not by a model.** A change to the judge (`crates/core/src/judge.rs`) needs a
  test that shows the verdict it changes.
- **Retain stays byte-for-byte deterministic.** The same transcripts must give the same `learn.db` rows. A change to
  `retain`, `source/*` or `redact` needs a test that pins the old output, and `scripts/bench.sh` numbers if it touches
  the hot path.
- **Secrets never reach the database.** Anything that stores transcript text goes through `redact::scrub`.
- **Zero warnings.** Fix clippy findings; an `#[allow]` needs a comment that says why.
- No new dependency without a reason in the pull request.

## Parity with the Python reference

sutdol started as a port of a Python tool, and two scripts still compare against it: `scripts/diff-learn.sh` runs both
on the same fixtures and diffs the learn.db rows, and `scripts/hook-vectors.py` regenerates the recall hook's expected
outputs from a retired Python hook in that reference's history. Both need the Python reference checked out (`AGENT_CONFIG`), which is not public. You can skip them: CI does
not run them, and the behaviour they cover is pinned by the committed fixtures (`crates/core/tests/fixtures/`) and the
Rust tests. The deliberate differences from the reference are listed in [docs/design.ko.md](docs/design.ko.md).

## Adding an agent source

Transcripts from another coding agent go behind the `TranscriptSource` trait (`crates/core/src/source/mod.rs`). An
adapter only translates rows into the Claude Code shape retain already reads; see `codex.rs` and `pi.rs`.

## Agent contract

sutdol is called by agents, so its output is part of its interface. [docs/agent-contract.md](docs/agent-contract.md)
states what a caller can rely on, and `scripts/agent-score.sh` checks it: one line per check and `gaps=<n>` last. Keep
it at `gaps=0`. A new command needs a line in `sutdol --help` and in `llms.txt`; a new failure needs a `fix:` and a
`retry:` line after its error line.

## Commit messages

[Conventional Commits](https://www.conventionalcommits.org/) in English: `feat(hook): …`, `fix(retain): …`, `perf: …`.

## License

By contributing you agree that your work is licensed under the [MIT License](LICENSE).
