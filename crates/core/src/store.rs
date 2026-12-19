//! Ports learn.py `connect` and SCHEMA: learn.db under LEARN_STATE_DIR, dir 0700, db file 0600.

use rusqlite::Connection;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS days (day TEXT PRIMARY KEY, events_done INTEGER DEFAULT 0, facts_done INTEGER DEFAULT 0);
CREATE TABLE IF NOT EXISTS events (id TEXT PRIMARY KEY, session TEXT, project TEXT, day TEXT, ts TEXT, kind TEXT,
    sig TEXT, scopes TEXT, quote TEXT, text TEXT, context TEXT, human INTEGER DEFAULT 0, tried INTEGER DEFAULT 0);
CREATE INDEX IF NOT EXISTS events_day ON events(day);
CREATE INDEX IF NOT EXISTS events_session ON events(session);
CREATE TABLE IF NOT EXISTS facts (id TEXT PRIMARY KEY, event TEXT, scope TEXT, session TEXT, day TEXT, situation TEXT,
    action TEXT, outcome TEXT, lesson TEXT, quote TEXT, consolidated INTEGER DEFAULT 0);
CREATE TABLE IF NOT EXISTS observations (id TEXT PRIMARY KEY, scope TEXT, text TEXT, kind TEXT, status TEXT,
    created TEXT, updated TEXT);
CREATE INDEX IF NOT EXISTS observations_scope ON observations(scope);
CREATE TABLE IF NOT EXISTS evidence (obs TEXT, fact TEXT, PRIMARY KEY (obs, fact));
CREATE TABLE IF NOT EXISTS history (obs TEXT, at TEXT, text TEXT, status TEXT, reason TEXT);
CREATE TABLE IF NOT EXISTS verdicts (obs TEXT, at TEXT, n_t INTEGER, k_t INTEGER, n_h INTEGER, k_h INTEGER,
    p_win REAL, p_loss REAL, verdict TEXT);
CREATE TABLE IF NOT EXISTS workflows (id TEXT PRIMARY KEY, session TEXT, project TEXT, day TEXT, ts TEXT, steps TEXT,
    covered INTEGER DEFAULT 0);
";

/// Opens (creating owner-only) `<state_dir>/learn.db` and applies the schema. Read rows by column name
/// (`row.get("day")`); Python relies on implicit rowid order, so queries that need it say `ORDER BY rowid`.
pub fn connect(state_dir: &Path) -> rusqlite::Result<Connection> {
    let io = |e: std::io::Error| rusqlite::Error::ToSqlConversionFailure(Box::new(e));
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(state_dir)
        .map_err(io)?;
    let path = state_dir.join("learn.db");
    // Transcript excerpts: owner only. create (not create_new) leaves an existing file's mode alone, like Python.
    std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(&path)
        .map_err(io)?;
    let con = Connection::open(path)?;
    con.execute_batch(SCHEMA)?;
    Ok(con)
}

/// A TEXT column as Python's `str(row[i])` sees it: NULL becomes "None".
pub(crate) fn text_or_none(r: &rusqlite::Row, i: usize) -> rusqlite::Result<String> {
    r.get::<_, Option<String>>(i)
        .map(|v| v.unwrap_or_else(|| "None".into()))
}

/// A TEXT column with NULL read as "" (Python's `row[i] or ""`).
pub(crate) fn text_or_empty(r: &rusqlite::Row, i: usize) -> rusqlite::Result<String> {
    r.get::<_, Option<String>>(i).map(Option::unwrap_or_default)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn creates_owner_only_db_with_every_table() {
        let tmp = std::env::temp_dir().join(format!("sutdol-store-{}", std::process::id()));
        let state = tmp.join("state");
        let con = connect(&state).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&state), 0o700);
        assert_eq!(mode(&state.join("learn.db")), 0o600);
        let names: Vec<String> = con
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
            .unwrap()
            .query_map([], |r| r.get("name"))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(
            names,
            [
                "days",
                "events",
                "evidence",
                "facts",
                "history",
                "observations",
                "verdicts",
                "workflows"
            ]
        );
        connect(&state).unwrap(); // idempotent
        std::fs::remove_dir_all(tmp).unwrap();
    }
}
