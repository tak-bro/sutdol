#!/usr/bin/env python3
"""Writes the fixture transcript tree for diff-learn.sh: fixture.py <projects_dir> [empty].

Covers errors, corrections, a rejected tool use, Korean/emoji/CRLF text, a subagent file and a claude-mem observer
project (both must be skipped). Every file's mtime is set inside the retain window (--today 2026-11-08, 3 days).
"""
import json
import os
import sys
import calendar

root = sys.argv[1]
empty = len(sys.argv) > 2 and sys.argv[2] == "empty"
MTIME = calendar.timegm((2026, 11, 7, 12, 0, 0))


def write(project, session, rows, sub=None):
    d = os.path.join(root, project, *([session, sub] if sub else []))
    os.makedirs(d, exist_ok=True)
    path = os.path.join(d, ("agent-1" if sub else session) + ".jsonl")
    with open(path, "w", encoding="utf-8") as f:
        for r in rows:
            f.write((r if isinstance(r, str) else json.dumps(r, ensure_ascii=False)) + "\n")
    os.utime(path, (MTIME, MTIME))


def tool_use(ts, tid, name, inp):
    return {"type": "assistant", "timestamp": ts, "uuid": "a-" + tid,
            "message": {"id": "m-" + tid, "role": "assistant",
                        "content": [{"type": "tool_use", "id": tid, "name": name, "input": inp}]}}


def tool_error(ts, tid, text):
    return {"type": "user", "timestamp": ts, "uuid": "r-" + tid,
            "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": tid, "is_error": True,
                                                      "content": text}]}}


def human(ts, text, uuid):
    return {"type": "user", "timestamp": ts, "uuid": uuid, "origin": {"kind": "human"},
            "message": {"role": "user", "content": text}}


def say(ts, text="ok"):
    return {"type": "assistant", "timestamp": ts, "uuid": "s-" + ts,
            "message": {"role": "assistant", "content": [{"type": "text", "text": text}]}}


def day(session, d):
    t = d + "T10:0%d:00Z"
    return [
        human(t % 0, "<command-name>/orch</command-name><command-args>x</command-args>", session + "-h0"),
        tool_use(t % 1, session + "-k1", "Skill", {"skill": "02-implement"}),
        tool_use(t % 2, session + "-b1", "Bash", {"command": "rtk gh pr view 12 --json state"}),
        tool_error(t % 3, session + "-b1", "Exit code 1\nGraphQL: Could not resolve to a PullRequest"),
        tool_use(t % 4, session + "-b2", "Bash", {"command": "git commit -m 'x'"}),
        tool_error(t % 5, session + "-b2",
                   "PreToolUse:Bash hook error: [~/.claude/hooks/commit-convention.py]: subject must be English"),
        say(t % 6),
        human(t % 7, "아니 그거 말고 영어로 커밋해 🙂", session + "-h1"),
        # CRLF error text with a Korean line and a token that must be redacted
        tool_use(t % 8, session + "-b3", "Bash", {"command": "cd /tmp && git status"}),
        tool_error("%sT10:09:00Z" % d, session + "-b3",
                   "Exit code 128\r\nfatal: not a git repository (또는 상위 디렉터리) 🙂\r\nkey sk-ant-api03-abcdefghijklmnop1234\r\n"),
        # a streamed duplicate row
        tool_error("%sT10:09:00Z" % d, session + "-b3",
                   "Exit code 128\r\nfatal: not a git repository (또는 상위 디렉터리) 🙂\r\nkey sk-ant-api03-abcdefghijklmnop1234\r\n"),
        tool_use("%sT10:10:00Z" % d, session + "-w1", "Write", {"file_path": "/x/a.py", "content": "BODY"}),
        tool_error("%sT10:10:01Z" % d, session + "-w1",
                   "The user doesn't want to proceed with this tool use. The tool use was rejected "
                   "(eg. if it was a file edit, the new_string was NOT written to the file). "
                   "the user said: 그 파일 말고 다른 곳에 써줘"),
        "not json at all",
    ]


if not empty:
    write("-Users-x-workspace-alpha", "s1", day("s1", "2026-11-07"))
    write("-Users-x-workspace-alpha", "s2", day("s2", "2026-11-06"))
    write("-Users-x-workspace-beta", "s3", [tool_use("2026-11-07T09:00:00Z", "s3-b1", "Bash", {"command": "python3 x.py"}),
                                           tool_error("2026-11-07T09:00:01Z", "s3-b1",
                                                      "Exit code 1\nTraceback (most recent call last):\n  File \"x.py\", line 1\nValueError: bad 값")])
    write("-Users-x-workspace-alpha", "s1", day("sub", "2026-11-07"), sub="subagents")
    write("-claude-mem-observer-sessions", "obs1", day("obs", "2026-11-07"))
