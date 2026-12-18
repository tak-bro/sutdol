#!/usr/bin/env python3
"""Shared stub model (ported from agent-config claude/tools/test-learn.py STUB). Both sides run it as IMPROVE_MODEL_CMD.

Reads the prompt on stdin, logs it as one JSON line to STUB_LOG, answers the file in STUB_ANSWER (STUB_ANSWER_OPS for a
consolidate prompt) with {event:N} / {obs:N} / {fact:N} replaced by the N-th id the prompt offered. No file -> exit 1.
"""
import json
import os
import re
import sys

prompt = sys.stdin.read()
log = os.environ.get("STUB_LOG")
if log:
    with open(log, "a") as f:
        f.write(json.dumps(prompt) + "\n")
path = os.environ.get("STUB_ANSWER")
if "## New facts" in prompt and os.environ.get("STUB_ANSWER_OPS"):
    path = os.environ["STUB_ANSWER_OPS"]
if not path or not os.path.exists(path):
    sys.exit(1)
ids = re.findall(r"^event: (\S+)$", prompt, re.M)
obs = re.findall(r"^observation: (\S+)$", prompt, re.M)
facts = re.findall(r"^fact: (\S+)$", prompt, re.M)
text = open(path).read()
text = re.sub(r"\{event:(\d+)\}", lambda m: ids[int(m.group(1))] if int(m.group(1)) < len(ids) else "none", text)
text = re.sub(r"\{obs:(\d+)\}", lambda m: obs[int(m.group(1))] if int(m.group(1)) < len(obs) else "none", text)
text = re.sub(r"\{fact:(\d+)\}", lambda m: facts[int(m.group(1))] if int(m.group(1)) < len(facts) else "none", text)
print(text)
