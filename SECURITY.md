# Security policy

sutdol reads your coding-agent transcripts, which can hold secrets. Treat a bug that lets a secret reach
`learn.db`, `recall.json`, a model prompt or a pull request as a security bug.

## Reporting

Report privately through this repository's **Security** tab → **Report a vulnerability**. Please do not open a public
issue. Include the sutdol version (`sutdol --version`), what leaked or what an attacker controls, and the smallest input
that shows it.

You will get an answer within 7 days. A fix ships as a patch release, and the advisory names you unless you ask
otherwise.

## What sutdol does to keep secrets out

- Every transcript line it stores goes through `redact::scrub`: vendor API keys, GitHub tokens, JWTs, PEM private keys,
  `NAME_KEY=value` pairs, `Bearer`/`Basic` tokens and URL credentials become `<secret>` or `<redacted>`.
- State files are created with owner-only permissions under `~/.claude/state/learn`.
- The model only ever sees redacted text.

## Supported versions

Only the latest release gets security fixes.
