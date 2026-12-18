#!/usr/bin/env python3
"""LEARN_ISSUE_CMD stub for the act stage (test-learn.py ISSUE_STUB): logs argv, reports a created issue."""
import json
import os
import sys

with open(os.environ["ISSUE_LOG"], "a") as f:
    f.write(json.dumps(sys.argv[1:]) + "\n")
print("created https://github.com/tak-bro/agent-config/issues/9")
