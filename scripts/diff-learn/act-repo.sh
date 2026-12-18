#!/usr/bin/env bash
# act-repo.sh <side dir> — a bare repo and a clone of it seeded with the same fixture commit. GIT_* name, email and
# dates come from the caller's env, so both sides get the same commit SHA.
set -euo pipefail
d=$1; bare=$d/bare.git; repo=$d/repo
git init -q --bare -b main "$bare"
mkdir -p "$repo" && cd "$repo"
git init -q -b main
skill() { mkdir -p "$(dirname "$1")"; printf '%s' "$2" >"$1"; }
BASE=$'---\nname: orch\ndescription: "Run one task."\n---\n\n# Orch\n\nBody line.\n'
skill agent-skills/orch/SKILL.md "$BASE"
skill claude/skills/orch/SKILL.md "$BASE"$'\nother copy\n'
skill claude/skills/cc/SKILL.md "$BASE"
skill agent-skills/review/SKILL.md "$BASE"
skill agent-skills/security-scan/SKILL.md "$BASE"
skill agent-skills/always/SKILL.md "$BASE"
skill agent-skills/once/SKILL.md "$BASE"
# a section that already exists, between a Korean body and a later section
skill agent-skills/later/SKILL.md $'# 나중\n\n한글 본문 🙂 줄.\n\n## Learned\n\n<!-- note -->\n- 옛 줄 <!-- obs:old -->\n\n\n## Later\n\nmore\n'
skill agent-skills/dup/SKILL.md $'# Dup\n\n## Learned\n- x <!-- obs:obs-m-dup -->\n'
# the section runs to the end of a file without a final newline
skill agent-skills/nonl/SKILL.md $'# Nonl\n\n## Learned\n- x <!-- obs:old -->'
skill .claude/team-protected $'# human-merged\nagent-skills/review/\n'
git add -A
git commit -q -m init
git remote add origin "$bare"
git push -q origin main
# in the checkout the skill_target sees, but not on origin/main the promotion worktree starts from: reading it fails
skill agent-skills/local/SKILL.md "$BASE"
