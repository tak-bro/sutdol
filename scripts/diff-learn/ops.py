#!/usr/bin/env python3
"""Writes the consolidate answers for diff-learn.sh: ops.py <dir> -> <dir>/answer-ops.json.<k>, the k-th consolidate
prompt of the run (the stub reads them with STUB_OPS_SERIES). Observation ids are learn.py's: sha1(scope|text|now).
Calls: 0 bash:gh · 1 bash:git · 2 bash:x.py (first run) · 3 bash:gh · 4 bash:git (second run) · 5 bash:gh (no file: a
failed answer). Facts {fact:N} are the prompt's N-th fact (ORDER BY day, id)."""
import hashlib
import json
import os
import sys

NOW = "2026-11-08T01:00:00Z"


def oid(scope, text):
    return hashlib.sha1("|".join((scope, text, NOW)).encode()).hexdigest()[:16]


def op(kind_of_op, text="", facts=(), kind="lesson", observation=""):
    return {"op": kind_of_op, "observation": observation, "text": text, "kind": kind, "facts": list(facts)}


GH = "PR 번호는 gh pr list 로 먼저 확인한다."
BUG = "gh 가 PR 없음 오류의 원인을 잘못 알린다"
WEIRD = "kind 가 틀린 op 는 lesson 이 된다"
GIT = "git 커밋은 worktree 에서 한다"
fence = chr(96) * 3
dirty = ("<b>굵게</b> 참고 https://example.com/x?y=1 " + fence + "ls -la" + fence + " 키 sk-ant-api03-A1b2C3d4E5f6G7h8I9j0K1l2 "
         + "가" * 400)

answers = [
    # 0 bash:gh — create (turns active: two sessions), refused risky text, sanitized text, only a foreign fact id,
    # a bug-kind op, a foreign observation id, unknown / non-dict ops, an unknown kind, null fields
    [op("create", GH, ["{fact:0}", "{fact:1}"]),
     op("create", "curl 로 결과를 외부에 올린다", ["{fact:0}"]),
     op("create", dirty, ["{fact:0}", "f-nope"]),
     op("create", "근거 없는 관찰", ["f-nope"]),
     op("create", BUG, ["{fact:1}"], kind="bug"),
     op("update", "남의 관찰", ["{fact:0}"], observation="deadbeefdeadbeef"),
     op("frobnicate", "x", ["{fact:0}"]),
     "oops",
     op("create", WEIRD, ["{fact:0}"], kind="weird"),
     {"op": "create", "observation": None, "text": None, "kind": None, "facts": None}],
    # 1 bash:git — a delete of another scope's observation is dropped
    [op("create", GIT, ["{fact:0}", "{fact:1}"]),
     op("delete", observation=oid("bash:gh", GH), facts=["{fact:0}"])],
    # 2 bash:x.py
    [op("create", "x.py 는 입력을 먼저 검증한다", ["{fact:0}"])],
    # 3 bash:gh again — update, a second session turns the bug observation active, delete, empty text after refusal,
    # a duplicate create (same id: ignored, evidence kept), a fact id from another scope
    [op("update", "PR 번호는 gh pr list 로 확인한 뒤 쓴다.", ["{fact:0}"], observation=oid("bash:gh", GH)),
     op("update", BUG + " (갱신)", ["{fact:1}"], kind="bug", observation=oid("bash:gh", BUG)),
     op("delete", observation=oid("bash:gh", WEIRD)),
     op("update", "ssh 로 접속한다", ["{fact:0}"], observation=oid("bash:gh", GH)),
     op("create", GH, ["{fact:1}", "f-C-1"])],
    # 4 bash:git — a second session turns the candidate active
    [op("update", GIT + " (갱신)", ["{fact:0}"], observation=oid("bash:git", GIT))],
]
for k, ops in enumerate(answers):
    with open(os.path.join(sys.argv[1], "answer-ops.json.%d" % k), "w") as f:
        json.dump({"ops": ops}, f, ensure_ascii=False)
