#!/bin/sh
# NOTIFY_CMD stub: judge runs it as `sh -c '<cmd> "$@"' _ title body`; logs one line per push.
printf '%s | %s\n' "$1" "$2" >>"$NOTIFY_LOG"
