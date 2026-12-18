#!/usr/bin/env python3
"""hook.py <hook> <state-dir> <recall.json-to-read-scopes-from> — feeds learn-recall.py (read-only) one payload per
recall scope under several session ids, then prints its stdout, the shown/ files and the exposures.jsonl rows
(wall-clock ts normalized). Both sides get the same payloads: they come from the scopes of one fixed file."""
import json
import os
import subprocess
import sys

hook, state, scopes_from = sys.argv[1:4]
scopes = sorted(json.load(open(scopes_from)).get("scopes", {}))
env = dict(os.environ, LEARN_STATE_DIR=state)


def payloads(sess):
    for sc in scopes:
        kind, _, name = sc.partition(":")
        base = {"session_id": sess, "cwd": "/Users/x/workspace/none"}
        if kind == "bash":
            yield dict(base, hook_event_name="PreToolUse", tool_name="Bash", tool_input={"command": name + " --x 1"})
        elif kind == "skill":
            yield dict(base, hook_event_name="PreToolUse", tool_name="Skill", tool_input={"skill": name})
        elif kind == "project":
            yield dict(base, hook_event_name="UserPromptSubmit", prompt="fix it", cwd="/Users/x/workspace/" + name)


calls = 0
for sess in ["s%d" % i for i in range(1, 9)]:
    for p in payloads(sess):
        r = subprocess.run([sys.executable, hook], input=json.dumps(p), capture_output=True, text=True, env=env,
                           timeout=30)
        calls += 1
        print("== call %s %s rc=%d" % (sess, p.get("tool_name") or p["hook_event_name"], r.returncode))
        print(r.stdout, end="")
        if r.stderr:
            print("stderr: " + r.stderr, end="")
print("== calls %d" % calls)
shown = os.path.join(state, "shown")
for name in sorted(os.listdir(shown)) if os.path.isdir(shown) else []:
    if not name.endswith(".lock"):
        print("== shown/" + name)
        print(open(os.path.join(shown, name)).read(), end="")
print("== exposures")
path = os.path.join(state, "exposures.jsonl")
for line in open(path) if os.path.exists(path) else []:
    row = json.loads(line)
    row["ts"] = "<ts>"
    print(json.dumps(row, sort_keys=True, ensure_ascii=False))
