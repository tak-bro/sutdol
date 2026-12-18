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


def write(project, session, rows, sub=None, mtime=None):
    d = os.path.join(root, project, *([session, sub] if sub else []))
    os.makedirs(d, exist_ok=True)
    path = os.path.join(d, ("agent-1" if sub else session) + ".jsonl")
    with open(path, "w", encoding="utf-8") as f:
        for r in rows:
            if isinstance(r, bytes):
                f.flush()
                f.buffer.write(r + b"\n")
            else:
                f.write((r if isinstance(r, str) else json.dumps(r, ensure_ascii=False)) + "\n")
    os.utime(path, (mtime or MTIME, mtime or MTIME))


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


def rejected(ts, tid, feedback=None, text=None):
    base = ("The user doesn't want to proceed with this tool use. The tool use was rejected. " if text is None else text)
    return tool_error(ts, tid, base + (("the user said: " + feedback) if feedback else ""))


def extra(d):
    """Branches the basic day does not reach: every correction rule family, after-reject/repeat, id-less and list
    errors, JSON issues, secrets, hook/skill/command scopes, Code Mode noise, meta/bang/suggestion/paste messages."""
    t = d + "T11:%02d:00Z"
    long_paste = "붙여넣기 " * 5001
    return [
        human(t % 0, "<command-name>/Review:Go!</command-name>\n<command-args>x</command-args>", "x-h0"),
        tool_use(t % 1, "x-k1", "Skill", {"skill": "03-review"}),
        tool_use(t % 2, "x-b1", "Bash", {"command": "FOO=1 python3 -m pytest -q && echo done"}),
        tool_error(t % 3, "x-b1", "Exit code 1"),
        tool_use(t % 4, "x-b2", "Bash", {"command": "rtk export X=1 && cd d; gh api x"}),
        {"type": "user", "timestamp": t % 5, "message": {"content": [
            {"type": "tool_result", "is_error": True, "content": "no id on this one 🙂"}]}},
        {"type": "user", "timestamp": t % 6, "message": {"content": [
            {"type": "tool_result", "tool_use_id": 7, "is_error": True, "content": "numeric id"}]}},
        {"type": "user", "timestamp": t % 7, "message": {"content": [
            {"type": "tool_result", "tool_use_id": "x-b2", "is_error": True,
             "content": [{"type": "text", "text": "Exit code 2"}, {"type": "image"}, {"type": "text", "text": "gh: not found"}]}]}},
        tool_error(t % 8, "x-j1", '[{"message": "Invalid input: expected string", "path": ["a"]}, {"x": 1}]'),
        tool_error(t % 9, "x-s1", "curl failed: Authorization: Bearer abcdefghijklmnop1234 "
                   "https://user:pa55word@example.com/x API_TOKEN='a b' sk-proj-abcdefghijklmnopqrstu"),
        tool_error(t % 10, "x-h2", "PreToolUse:Edit hook error: [~/.claude/hooks/block-edit.sh]: blocked 3f2c1a9b-1234-5678-9abc-def012345678"),
        tool_error(t % 11, "repl_1", "File has not been read yet. Read it first."),
        tool_error(t % 12, "repl-error-2", "ShellError: Command failed with exit code 2:\n"),
        tool_error(t % 13, "repl-error-3", "ShellError: Command failed with exit code 2: real cause"),
        tool_error(t % 14, "x-k9", "-----BEGIN PRIVATE KEY-----\nMIIabcd1234\n-----END PRIVATE KEY-----\nafter"),
        tool_use(t % 15, "x-t1", "Task", {"description": "d", "prompt": "BODY", "subagent_type": "x"}),
        say(t % 16),
        human(t % 17, "왜 그렇게 했어?", "x-h1"),
        tool_use(t % 18, "x-e1", "Edit", {"file_path": "/a/b.py", "old_string": "BODY", "new_string": "BODY2"}),
        human(t % 19, "No, use gh", "x-h2"),
        say(t % 20),
        human(t % 21, "아냐 됐어", "x-h3"),
        human(t % 22, "!되돌려", "x-h4"),
        human(t % 23, "되돌려", "x-h5", ) | {"promptSource": "suggestion_accepted"},
        human(t % 24, "되돌려 <system-reminder>x\ny</system-reminder> [Image #1]", "x-h6") | {"isMeta": True},
        human(t % 25, "건드리지 마\u00a0", "x-h7"),
        say(t % 26),
        human(t % 27, "keep going with the next step", "x-h8"),
        human(t % 28, "keep going with the next step", "x-h9"),
        human(t % 29, "<pasted_content id=\"1\">되돌려</pasted_content> 그대로 해줘", "x-h10"),
        human(t % 30, long_paste, "x-h11"),
        human(t % 31, [{"type": "text", "text": "잘못 이해했어"}, {"type": "text", "text": "다시"}], "x-h12"),
        rejected(t % 32, "x-r1"),
        human(t % 33, "다른 파일에 써줘", "x-h13"),
        rejected(t % 34, "x-r2", text="The user doesn't want to proceed with this tool use. The user wants to clarify these questions. the user said: x"),
        rejected(t % 35, "x-r3", feedback="하지 말라니까 " + "가" * 500),
        {"type": "user", "timestamp": t % 36, "uuid": "x-no-origin", "message": {"content": "되돌려"}},
        {"type": "user", "uuid": "x-no-ts", "origin": {"kind": "human"}, "message": {"content": "그건 아니"}},
        {"type": "user", "timestamp": 5, "origin": {"kind": "human"}, "message": {"content": "그게 아니라"}},
        {"type": "assistant", "timestamp": t % 37, "message": {"content": "plain string"}},
        human("2026-11-04T11:00:00Z", "되돌려", "x-old-day"),
        tool_error("2026-11-04T11:00:01Z", "x-old-err", "Exit code 1\noutside the window"),
        [1, 2],
        b'{"type": "user", "timestamp": "' + t.encode() % 38 + b'", "message": {"content": [{"type": "tool_result", "tool_use_id": "x-bad", "is_error": true, "content": "bad byte \xff\xfe here"}]}}',
        '{"type": "user", "timestamp": "' + t % 39 + '", "message": {"content": [{"type": "tool_result", "tool_use_id": "x-cr", "is_error": true, "content": "cr in\\r\\nline"}]}}\r{"type": "assistant"}',
        "",
    ]


if not empty:
    write("-Users-x-workspace-alpha", "s1", day("s1", "2026-11-07"))
    write("-Users-x-workspace-alpha", "s2", day("s2", "2026-11-06"))
    write("-Users-x-workspace-beta", "s3", [tool_use("2026-11-07T09:00:00Z", "s3-b1", "Bash", {"command": "python3 x.py"}),
                                           tool_error("2026-11-07T09:00:01Z", "s3-b1",
                                                      "Exit code 1\nTraceback (most recent call last):\n  File \"x.py\", line 1\nValueError: bad 값")])
    write("-Users-x-workspace-alpha", "s1", day("sub", "2026-11-07"), sub="subagents")
    write("-claude-mem-observer-sessions", "obs1", day("obs", "2026-11-07"))
    write("-Users-x-workspace-gamma", "s4", extra("2026-11-07"))
    # a transcript untouched since before the window is never read, even if its rows say otherwise
    write("-Users-x-workspace-gamma", "old", day("old", "2026-11-07"), mtime=calendar.timegm((2026, 10, 1, 0, 0, 0)))
