#!/usr/bin/env bash
# seed.sh <learn.db> <tag> <session> <scope> <n> — n unconsolidated facts (and their events) written straight into
# learn.db, as test-learn.py ConsolidateTest.seed does. Ids: e-<tag>-<i> / f-<tag>-<i>.
db=$1 tag=$2 session=$3 scope=$4 n=$5
for i in $(seq 1 "$n"); do
  sqlite3 "$db" "
INSERT INTO events (id, session, project, day, ts, kind, sig, scopes, quote, text, context)
  VALUES ('e-$tag-$i', '$session', 'alpha', '2026-11-07', '2026-11-07T12:0$i:00Z', 'error', 'sig-$tag', '[\"$scope\"]', 'q', 't', 'c');
INSERT INTO facts (id, event, scope, session, day, situation, action, outcome, lesson, quote)
  VALUES ('f-$tag-$i', 'e-$tag-$i', '$scope', '$session', '2026-11-07', 's $tag', 'a', 'o', '교훈 $tag $i', 'quote quote quote $tag');" || exit 1
done
