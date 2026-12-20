//! What a failed call says after its error line: what to change, and whether calling again gives another answer.
//! The error line itself stays as it was: scripts and the learn.py parity harness match on it.

use std::path::Path;

const UNTIL_FIXED: &str = "same error until the fix, then safe to run again";
const UNKNOWN: &str = "unknown cause: running again may or may not give the same error";

/// After a usage error (exit 2) and the usage text.
pub fn usage() {
    eprintln!("fix: use one of the forms above; `sutdol --help` says what each command does");
    eprintln!("retry: {UNTIL_FIXED}; nothing ran");
}

/// After a command that failed while running (exit 1).
pub fn failure(err: &str, state_dir: &Path) {
    let (fix, retry) = advice(err, state_dir);
    eprintln!("fix: {fix}");
    eprintln!("retry: {retry}");
}

/// After `sutdol doctor` printed a `fail` line.
pub fn doctor() {
    eprintln!("fix: change what each `fail` line above names");
    eprintln!("retry: same result until the fix; doctor only reads");
}

/// After `sutdol run --strict` when stages ran but model calls gave no answer.
pub fn model() {
    eprintln!(
        "fix: the model call failed: the `self-improve: model` line above has the cause; check IMPROVE_MODEL_CMD or the `claude` CLI with `sutdol doctor`"
    );
    eprintln!("retry: safe: the next run asks again for every scope that got no answer");
}

/// After `sutdol run --strict` when retain could not read every transcript of the window.
pub fn unread() {
    eprintln!(
        "fix: a transcript directory is missing or unreadable, so those days stay open: check CLAUDE_PROJECTS_DIR, CODEX_SESSIONS_DIR, PI_CODING_AGENT_SESSION_DIR and SUTDOL_SOURCES (`sutdol doctor` lists what it finds)"
    );
    eprintln!("retry: safe: the next run reads the open days again");
}

/// After `sutdol run --strict` when judge could not land a winning lesson.
pub fn landing() {
    eprintln!(
        "fix: a winning lesson could not be written to MEMORY.md or proposed as a pull request: check IMPROVE_REPO, `gh auth status` and the project's memory directory; each reason is a `promote-failed` row in the history table of learn.db"
    );
    eprintln!(
        "retry: safe: judge tries a failed landing again on later runs, then gives up and notifies"
    );
}

/// After `sutdol local` found no transcript directory to read.
pub fn no_transcripts() {
    eprintln!(
        "fix: point CLAUDE_PROJECTS_DIR, CODEX_SESSIONS_DIR or PI_CODING_AGENT_SESSION_DIR at a directory that exists, or list only the agents you use in SUTDOL_SOURCES"
    );
    eprintln!("retry: {UNTIL_FIXED}; nothing was changed");
}

fn advice(err: &str, state_dir: &Path) -> (String, &'static str) {
    let dir = state_dir.display();
    if err.contains("Invalid isoformat string") {
        (
            "pass --today as YYYY-MM-DD, a UTC date such as 2026-12-19".into(),
            UNTIL_FIXED,
        )
    // Exact SQLite texts only. This advice costs the caller its lessons, so an error that merely contains
    // "malformed" (a git or JSON message carried inside another error) must not reach it.
    } else if err == "file is not a database" || err == "database disk image is malformed" {
        (
            format!(
                "{dir}/learn.db is not a readable SQLite database: restore it from a backup, or move it aside to start empty (the lessons in it are lost)"
            ),
            "same error until the file is replaced",
        )
    } else if err.contains("database is locked") {
        (
            "another sutdol process holds the state: wait for it to end".into(),
            "safe once the other process ends",
        )
    } else if err.contains("disk is full") || err.contains("disk I/O error") {
        (
            format!("the disk holding {dir} is full or failing: free space, then check the disk"),
            "safe once the disk has space",
        )
    } else if err.contains("unable to open database") || err.contains("readonly database") {
        (
            format!("make {dir} a directory this user can write (LEARN_STATE_DIR sets it)"),
            UNTIL_FIXED,
        )
    } else if err == "landing history unreadable" {
        (
            format!(
                "{dir}/learn.db could not be read after judge: run `sutdol status` to see the error"
            ),
            "safe: judge tries a failed landing again on later runs",
        )
    } else if err.contains("refusing linked local state") {
        (
            format!("{dir} or a state file in it is a symlink: replace it with a real directory"),
            "same error until the link is gone",
        )
    } else if err.contains("incomplete input") {
        (
            "a transcript directory could not be read: check its permissions and SUTDOL_SOURCES"
                .into(),
            UNTIL_FIXED,
        )
    } else {
        (
            "run `sutdol doctor`: it checks each prerequisite and names the one that fails".into(),
            UNKNOWN,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advice_names_the_value_to_change() {
        let dir = Path::new("/s");
        let fix = |e| advice(e, dir).0;
        assert!(fix("Invalid isoformat string: 'nope'").contains("YYYY-MM-DD"));
        assert!(fix("file is not a database").contains("/s/learn.db"));
        assert!(fix("database disk image is malformed").contains("/s/learn.db"));
        // the advice that gives up learn.db is for SQLite's own words only, not for text carried inside another error
        for other in [
            "git failed: fatal: malformed object name",
            "push: Permission denied (publickey)",
            "claude/x: Permission denied (os error 13)",
        ] {
            assert!(fix(other).contains("sutdol doctor"), "{other}");
            assert_eq!(advice(other, dir).1, UNKNOWN, "{other}");
        }
        assert!(fix("unable to open database file").contains("LEARN_STATE_DIR"));
        assert!(fix("refusing linked local state").contains("symlink"));
        assert!(fix("something new").contains("sutdol doctor"));
        // an error this table does not know is never called deterministic
        assert_eq!(advice("something new", dir).1, UNKNOWN);
        assert_eq!(
            advice("database or disk is full", dir).1,
            "safe once the disk has space"
        );
        assert_eq!(
            advice("database is locked", dir).1,
            "safe once the other process ends"
        );
    }
}
