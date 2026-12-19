#!/usr/bin/env python3
"""LEARN_ISSUE_CMD stub for the act stage (test-learn.py ISSUE_STUB): logs argv, reports a created issue."""
import json
import os
import sys

args = sys.argv[1:]
if not args or args[0] != "capture" or args[-1] == "--":
    sys.exit(2)
# The raw argv goes to its own log (the act stage asserts on sutdol's).
with open(os.environ["ISSUE_RAW_LOG"], "a") as f:
    f.write(json.dumps(args) + "\n")
# sutdol ends the capture argv with `-- <sentence>` (so a text starting with "--" is no option); python puts the sentence
# right after `capture`. The compared log rewrites to python's form so the two compare.
if "--" in args:
    i = args.index("--")
    args = [args[0], args[i + 1]] + args[1:i] + args[i + 2:]
with open(os.environ["ISSUE_LOG"], "a") as f:
    f.write(json.dumps(args) + "\n")
print("created https://github.com/example/agent-config/issues/9")
