//! Ports learn.py `cmd_status`: read-only counts for a person, any host.

use crate::config::Config;
use rusqlite::{Connection, OpenFlags};
use std::fmt::Write;

/// How many landing attempts have failed so far: the `promote-failed` rows of the history table. `Ok(0)` when there
/// is no state yet. judge records a failed landing and still returns Ok, so `run --strict` compares this count before
/// and after judge to see one; an error here means that comparison cannot be made, which the caller must not read as
/// "no failure". Read only.
pub fn landing_failures(state_dir: &std::path::Path) -> rusqlite::Result<i64> {
    let path = state_dir.join("learn.db");
    if !path.exists() {
        return Ok(0);
    }
    Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?.query_row(
        "SELECT COUNT(*) FROM history WHERE reason LIKE 'promote-failed%'",
        [],
        |r| r.get(0),
    )
}

/// The text `status` prints, lines joined with newlines (the caller adds the last one).
pub fn render(cfg: &Config) -> rusqlite::Result<String> {
    let path = cfg.state_dir.join("learn.db");
    if !path.exists() {
        return Ok(format!("learn: no state at {}", path.display()));
    }
    let con = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let one = |q: &str| con.query_row(q, [], |r| r.get::<_, i64>(0));
    let mut out = format!(
        "events: {} · facts: {} (unconsolidated {})\n",
        one("SELECT COUNT(*) FROM events")?,
        one("SELECT COUNT(*) FROM facts")?,
        one("SELECT COUNT(*) FROM facts WHERE consolidated = 0")?
    );
    let count = |status: &str| -> rusqlite::Result<i64> {
        let n = con.query_row(
            "SELECT COUNT(*) FROM observations WHERE status = ?",
            [status],
            |r| r.get(0),
        )?;
        Ok(n)
    };
    let mut parts = Vec::new();
    for k in ["active", "candidate", "winner", "promoted", "retired"] {
        parts.push(format!("{k} {}", count(k)?));
    }
    // M2 states show only once used, so the line stays learn.py's until then
    for k in ["proposed", "declined"] {
        let n = count(k)?;
        if n > 0 {
            parts.push(format!("{k} {n}"));
        }
    }
    let _ = writeln!(out, "observations: {}", parts.join(" · "));
    // `o.id DESC` as the last key pins the tie order Python's SQLite produced on the reference host (ASC differed).
    let mut st = con.prepare(
        "SELECT o.scope, o.status, o.text, COUNT(DISTINCT f.session) AS s FROM observations o \
         JOIN evidence v ON v.obs = o.id JOIN facts f ON f.id = v.fact WHERE o.status IN ('active', \
         'winner') GROUP BY o.id ORDER BY s DESC, o.id DESC LIMIT 20",
    )?;
    let rows = st.query_map([], |r| {
        Ok((
            r.get::<_, String>("scope")?,
            r.get::<_, String>("status")?,
            r.get::<_, i64>("s")?,
            r.get::<_, String>("text")?,
        ))
    })?;
    for row in rows {
        let (scope, status, s, text) = row?;
        let _ = writeln!(out, "  {scope} [{status}, {s} sessions] {text}");
    }
    out.pop();
    Ok(out)
}
