#!/usr/bin/env python3
"""judge-seed.py <state_dir> <step> — writes the judge stage's observations, evidence, events and exposures.jsonl.

Cumulative and idempotent: step 2 holds step 1's data plus more sessions (the way test-learn.py JudgeTest.judge_twice
grows the data between two runs). Exposure days 2026-11-05..07 are retained by the fixture's retain run; 2026-11-04 and
2026-11-03 are not (a days row with events_done = 0 for the latter), so exposures there must not count.
"""
import json
import os
import sqlite3
import sys

state, step = sys.argv[1], int(sys.argv[2])
RETAINED = ["2026-11-05", "2026-11-06", "2026-11-07"]
UNRETAINED = "2026-11-04"

# obs id -> (scope, kind, status, with evidence signature, [per step: {arm: [(sessions, recurred, corrected, day|None)]}])
T, H = "treat", "holdout"
SCENARIOS = {
    "obs-win": ("bash:gh", "lesson", "active", True, [
        {T: [(20, 2, 0, None)], H: [(20, 12, 0, None)]}, {T: [(4, 0, 0, None)], H: [(4, 3, 0, None)]}]),
    "obs-loss": ("bash:git", "lesson", "active", True, [
        {T: [(20, 12, 0, None)], H: [(20, 2, 0, None)]}, {T: [(4, 3, 0, None)], H: [(4, 0, 0, None)]}]),
    # fewer recurrences in treat but treat corrects more: a guard both times, never a winner
    "obs-guard": ("bash:make", "lesson", "active", True, [
        {T: [(20, 2, 14, None)], H: [(20, 12, 3, None)]}, {T: [(4, 0, 3, None)], H: [(4, 3, 0, None)]}]),
    "obs-small": ("bash:ls", "lesson", "active", True, [
        {T: [(10, 0, 0, None)], H: [(15, 9, 0, None)]}, {}]),
    # 14 retained sessions per arm (below MIN_ARM) + 10 on a day that is not retained: only the first count
    "obs-unretained": ("bash:cp", "lesson", "active", True, [
        {T: [(14, 1, 0, None), (10, 0, 0, UNRETAINED)], H: [(14, 9, 0, None), (10, 9, 0, UNRETAINED)]}, {}]),
    "obs-open": ("bash:rm", "lesson", "active", True, [
        {T: [(20, 6, 0, None)], H: [(20, 7, 0, None)]}, {}]),
    # p within 0.01 of P_DECIDE: 6/20 vs 10/20 is p 0.098 (win), 7/20 vs 11/20 is p 0.102 (open)
    "obs-edge-win": ("bash:ln", "lesson", "active", True, [
        {T: [(20, 6, 0, None)], H: [(20, 10, 0, None)]}, {T: [(2, 0, 0, None)], H: [(2, 1, 0, None)]}]),
    "obs-edge-open": ("bash:mv", "lesson", "active", True, [
        {T: [(20, 7, 0, None)], H: [(20, 11, 0, None)]}, {}]),
    "obs-winner": ("bash:cat", "lesson", "winner", True, [
        {T: [(20, 1, 0, None)], H: [(20, 12, 0, None)]}, {T: [(3, 0, 0, None)], H: [(3, 2, 0, None)]}]),
    "obs-nosig": ("bash:wc", "lesson", "active", False, [
        {T: [(20, 0, 2, None)], H: [(20, 0, 1, None)]}, {}]),
    "obs-bug": ("tool:Read", "bug", "active", True, [
        {T: [(20, 1, 0, None)], H: [(20, 12, 0, None)]}, {}]),
}

con = sqlite3.connect(os.path.join(state, "learn.db"))
con.execute("INSERT OR IGNORE INTO days (day, events_done, facts_done) VALUES ('2026-11-03', 0, 0)")
exposures = []
for oid, (scope, kind, status, with_sig, steps) in SCENARIOS.items():
    con.execute("INSERT OR IGNORE INTO observations (id, scope, text, kind, status, created, updated) "
                "VALUES (?, ?, ?, ?, ?, '2026-11-01T00:00:00Z', '2026-11-01T00:00:00Z')",
                (oid, scope, "교훈 " + oid, kind, status))
    if with_sig:
        # a bug observation stays under ISSUE_SESSIONS (3), so no issue is routed: acting is slice 07's stage
        for i in range(3 if kind == "lesson" else 2):
            con.execute("INSERT OR IGNORE INTO events (id, session, project, day, ts, kind, sig, scopes, quote, text, "
                        "context) VALUES (?, ?, 'alpha', '2026-11-01', '2026-11-01T09:00:00Z', 'error', ?, '[]', "
                        "'q', 't', 'c')", ("ev-%s-%d" % (oid, i), "evs-%s-%d" % (oid, i), "sig-" + oid))
            con.execute("INSERT OR IGNORE INTO facts (id, event, scope, session, day, situation, action, outcome, "
                        "lesson, quote, consolidated) VALUES (?, ?, ?, ?, '2026-11-01', 's', 'a', 'o', 'l', 'q', 1)",
                        ("fa-%s-%d" % (oid, i), "ev-%s-%d" % (oid, i), scope, "evs-%s-%d" % (oid, i)))
            con.execute("INSERT OR IGNORE INTO evidence (obs, fact) VALUES (?, ?)", (oid, "fa-%s-%d" % (oid, i)))
    else:
        # evidence without an events row: no signature to recur (the join drops it), recall still counts the fact
        con.execute("INSERT OR IGNORE INTO facts (id, event, scope, session, day, situation, action, outcome, lesson, "
                    "quote, consolidated) VALUES (?, 'none', ?, 'evs-nosig', '2026-11-01', 's', 'a', 'o', 'l', 'q', 1)",
                    ("fa-" + oid, scope))
        con.execute("INSERT OR IGNORE INTO evidence (obs, fact) VALUES (?, ?)", (oid, "fa-" + oid))
    idx = 0
    for s in range(step):
        for arm, groups in (steps[s] if s < len(steps) else {}).items():
            for n, recurred, corrected, day in groups:
                for i in range(n):
                    idx += 1
                    d = day or RETAINED[idx % 3]
                    session = "j-%s-%s-%d" % (oid, arm, idx)
                    t0 = d + "T10:00:00Z"
                    exposures.append({"obs": oid, "arm": arm, "session": session, "ts": t0})
                    if idx % 4 == 0:   # shown again later: the first exposure counts
                        exposures.append({"obs": oid, "arm": arm, "session": session, "ts": d + "T10:50:00Z"})
                    if i < recurred:
                        con.execute("INSERT OR IGNORE INTO events (id, session, project, day, ts, kind, sig, scopes, "
                                    "quote, text, context) VALUES (?, ?, 'alpha', ?, ?, 'error', ?, '[]', 'q', 't', "
                                    "'c')", ("r-" + session, session, d, d + "T10:30:00Z", "sig-" + oid))
                    if i >= n - corrected:
                        con.execute("INSERT OR IGNORE INTO events (id, session, project, day, ts, kind, sig, scopes, "
                                    "quote, text, context) VALUES (?, ?, 'alpha', ?, ?, 'correction', 'c', '[]', "
                                    "'q', 't', 'c')", ("c-" + session, session, d, d + "T11:00:00Z"))
                    # an event before the first exposure is not a recurrence
                    con.execute("INSERT OR IGNORE INTO events (id, session, project, day, ts, kind, sig, scopes, "
                                "quote, text, context) VALUES (?, ?, 'alpha', ?, ?, 'error', ?, '[]', 'q', 't', 'c')",
                                ("b-" + session, session, d, d + "T09:00:00Z", "sig-" + oid))
con.commit()
con.close()

lines = [json.dumps(e) for e in exposures]
lines[3:3] = ["garbage that is not json", "[1, 2]", "",
              json.dumps({"obs": "obs-win", "arm": "other", "session": "x", "ts": "2026-11-05T10:00:00Z"}),
              json.dumps({"obs": "obs-win", "arm": "treat", "session": "x", "ts": 5}),
              json.dumps({"obs": "obs-win", "arm": "treat", "ts": "2026-11-05T10:00:00Z"}),   # no session: "None"
              json.dumps({"obs": "obs-gone", "arm": "treat", "session": "x", "ts": "2026-11-05T10:00:00Z"})]
os.makedirs(state, exist_ok=True)
with open(os.path.join(state, "exposures.jsonl"), "w", encoding="utf-8") as f:
    f.write("\n".join(lines) + "\n")
