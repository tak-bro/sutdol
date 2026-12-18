#!/usr/bin/env python3
"""act-seed.py <state_dir> — observations that act (winners, bug/config ones), their evidence sessions, an exposures.jsonl
with old/torn rows and a shown/ dir with old and fresh files, for the act stage (judge cleanup)."""
import os
import sqlite3
import sys
import time

state = sys.argv[1]
# id, scope, kind, status, text, sessions
OBS = [
    ("obs-a-orch", "skill:orch", "lesson", "winner", "orch 는 worktree 에서 시작한다", 2),
    ("obs-b-later", "skill:later", "lesson", "winner", "later 는 끝에 쓴다. ", 2),
    ("obs-c-cc", "skill:cc", "lesson", "winner", "cc 는 claude/skills 쪽이다", 2),
    ("obs-d-review", "skill:review", "lesson", "winner", "리뷰는 파일을 끝까지 읽는다", 2),
    ("obs-e-sec", "skill:security-scan", "lesson", "winner", "보안 스캔은 끝까지 돈다", 2),
    ("obs-f-ci-always", "skill:always", "lesson", "winner", "always 는 CI 가 늘 빨갛다", 2),
    ("obs-g-ci-once", "skill:once", "lesson", "winner", "once 는 CI 가 한 번만 빨갛다", 2),
    ("obs-h-gh", "bash:gh", "lesson", "winner", "PR 번호를 먼저 확인한다", 2),
    ("obs-i-hook", "hook:commit-convention.py", "bug", "active", "훅이 한글 제목을 막는다.", 3),
    ("obs-j-hook2", "hook:other.py", "bug", "active", "훅이 두 세션에서만 보인다", 2),
    ("obs-k-bash", "bash:team.sh", "config", "active", "team.sh 설정이 비었다. . ", 3),
    ("obs-l-missing", "skill:nowhere", "lesson", "winner", "없는 스킬", 2),
    ("obs-m-dup", "skill:dup", "lesson", "winner", "이미 실린 줄", 2),
    ("obs-n-nonl", "skill:nonl", "lesson", "winner", "끝에 개행이 없는 파일", 2),
    ("obs-o-weird", "skill:../x", "lesson", "winner", "이름이 경로인 스킬", 2),
    # a text starting with "--": python's argparse takes it as the positional (it holds a space); sutdol puts `--` before it
    ("obs-r-dash", "hook:dash.py", "bug", "active", "--verbose 플래그를 훅이 막는다", 3),
    ("obs-q-local", "skill:local", "lesson", "winner", "로컬에만 있는 스킬", 2),
    ("obs-p-lessonhook", "hook:x.py", "lesson", "winner", "훅 lesson 은 이슈가 되지 않는다", 3),
]
con = sqlite3.connect(os.path.join(state, "learn.db"))
for oid, scope, kind, status, text, sessions in OBS:
    con.execute("INSERT INTO observations (id, scope, text, kind, status, created, updated) "
                "VALUES (?, ?, ?, ?, ?, 'x', 'x')", (oid, scope, text, kind, status))
    for i in range(sessions):
        con.execute("INSERT INTO facts (id, event, scope, session, day, situation, action, outcome, lesson, quote, "
                    "consolidated) VALUES (?, 'none', ?, ?, '2026-11-06', 's', 'a', 'o', 'l', 'quote q q q', 1)",
                    ("%s-f%d" % (oid, i), scope, "%s-src%d" % (oid, i)))
        con.execute("INSERT INTO evidence (obs, fact) VALUES (?, ?)", (oid, "%s-f%d" % (oid, i)))
con.commit()
con.close()

# exposures: cleanup drops rows older than 30 days before IMPROVE_NOW (2026-11-08 -> cutoff 2026-10-09)
rows = [
    '{"ts": "2026-09-01T00:00:00Z", "session": "s1", "obs": "obs-a-orch", "scope": "x", "arm": "treat"}\n',
    '{"ts": "2026-10-08T23:59:59Z", "session": "s2", "obs": "obs-a-orch", "scope": "x", "arm": "treat"}\n',
    '{"ts": "2026-10-09T00:00:00Z", "session": "s3", "obs": "obs-a-orch", "scope": "x", "arm": "holdout"}\n',
    '{"ts": "2026-11-07T10:00:00Z", "session": "s4", "obs": "obs-a-orch", "scope": "x", "arm": "treat"}\r\n',
    '{"ts": "2026-11-0',   # torn row, then the next one lands on the same line
    '{"ts": 5, "arm": "treat"}\n',
    '{"arm": "treat"}\n',
    '[1, 2]\n',
    '{"ts": "2026-11-07T11:00:00Z", "session": "s5", "obs": "obs-a-orch", "scope": "ü", "arm": "holdout"}\n',
]
os.makedirs(state, exist_ok=True)
with open(os.path.join(state, "exposures.jsonl"), "w", encoding="utf-8", newline="") as f:
    f.write("".join(rows))

shown = os.path.join(state, "shown")
os.makedirs(os.path.join(shown, "old-dir"), exist_ok=True)
old = time.time() - 30 * 86400
for name in ("old-s1", "old-s1.lock", "fresh-s2", "fresh-s2.lock"):
    with open(os.path.join(shown, name), "w") as f:
        f.write("x\n")
for name in ("old-s1", "old-s1.lock", "old-dir"):
    os.utime(os.path.join(shown, name), (old, old))
