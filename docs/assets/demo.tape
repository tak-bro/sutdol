# Records docs/assets/demo.gif with vhs (https://github.com/charmbracelet/vhs): vhs docs/assets/demo.tape
# Sandbox it expects (nothing of yours is read):
#   /tmp/sutdol-demo/bin/sutdol                    a release build
#   /tmp/sutdol-demo/user/.claude/settings.json     a PreToolUse hook running "sutdol hook"
#   /tmp/sutdol-demo/user/.claude/projects/         any directory
#   /tmp/sutdol-demo/user/.claude/state/learn/      after one "sutdol run", recall.json replaced by one hand-written
#                                                   bash:gh lesson (id obs-12)
#   /tmp/sutdol-demo/session-a.json, session-b.json PreToolUse payloads for "gh pr create --fill", session ids
#                                                   sess-001 (treat arm at 30%) and sess-003 (holdout arm)
# PATH must reach sutdol, jq and claude (doctor checks for claude).
Output docs/assets/demo.gif
Set Shell "bash"
Set FontSize 16
Set Width 1440
Set Height 470
Set Padding 28
Set Theme "Dracula"
Set TypingSpeed 28ms
Hide
Type "export HOME=/tmp/sutdol-demo/user PATH=/tmp/sutdol-demo/bin:$PATH PS1='$ ' && cd /tmp/sutdol-demo && clear"
Enter
Sleep 500ms
Show
Sleep 400ms
Type "# a fresh install with one lesson in recall.json, hooked into Claude Code"
Enter
Type "sutdol doctor"
Sleep 300ms
Enter
Sleep 3s
Type "# session A is about to run gh pr create: the hook adds the lesson"
Enter
Type "sutdol hook < session-a.json | jq -r .hookSpecificOutput.additionalContext"
Sleep 300ms
Enter
Sleep 3.5s
Type "# session B is in the holdout group: nothing is shown, the exposure is still logged"
Enter
Type "sutdol hook < session-b.json"
Sleep 300ms
Enter
Sleep 1s
Type "jq -c '{session, arm}' ~/.claude/state/learn/exposures.jsonl"
Sleep 300ms
Enter
Sleep 2.5s
Type "# sutdol judge compares how often the mistake comes back in each group"
Enter
Sleep 4s
