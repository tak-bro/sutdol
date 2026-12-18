#!/usr/bin/env bash
# dump.sh <learn.db> <table>... — each table as sorted logical rows (ORDER BY every column), SQL-literal quoted.
db=$1; shift
for t in "$@"; do
  echo "== $t"
  if [ ! -f "$db" ]; then echo "(no db)"; continue; fi
  cols=$(sqlite3 "$db" "SELECT group_concat(name, ', ') FROM pragma_table_info('$t')")
  if [ -z "$cols" ]; then echo "(no table)"; continue; fi
  sqlite3 -quote "$db" "SELECT * FROM $t ORDER BY $cols"
done
