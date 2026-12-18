#!/usr/bin/env python3
"""gh stub for the act stage (test-learn.py GH_STUB): logs argv, answers pr create/merge/view like a green merge."""
import json
import os
import sys

with open(os.environ["GH_LOG"], "a") as f:
    f.write(json.dumps(sys.argv[1:]) + "\n")
a = sys.argv[1:]
if a[:2] == ["pr", "create"]:
    print("https://github.com/x/y/pull/7")
elif a[:2] == ["pr", "merge"]:
    sys.exit(1 if os.environ.get("GH_MERGE_FAIL") else 0)
elif a[:2] == ["pr", "view"] and "state" in a:
    print("OPEN" if os.environ.get("GH_MERGE_FAIL") else "MERGED")
elif a[:2] == ["pr", "view"]:
    print("abc1234")
