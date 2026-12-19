//! Ports learn.py `recall_scopes` and `write_recall` (holdout_pct lives in `Config`), plus self-improve.py `write_atomic`.

use crate::clock::utc_stamp;
use crate::config::Config;
use crate::pyjson::{Style, dumps};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

/// Observations a scope hands the recall hook.
const RECALL_PER_SCOPE: usize = 3;
/// An observation is also recalled where its evidence happened (narrow scopes only).
const RECALL_ALSO: [&str; 2] = ["bash:", "skill:"];

fn io_err(e: std::io::Error) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(Box::new(e))
}

/// The observation's own scope, then the bash/skill scopes its evidence events carried.
fn recall_scopes(con: &Connection, obs_id: &str, own: &str) -> rusqlite::Result<Vec<String>> {
    let mut out = vec![own.to_string()];
    let mut st = con.prepare(
        "SELECT DISTINCT e.scopes FROM evidence v JOIN facts f ON f.id = v.fact \
         JOIN events e ON e.id = f.event WHERE v.obs = ? ORDER BY e.scopes",
    )?;
    let raws = st.query_map([obs_id], |r| r.get::<_, Option<String>>(0))?;
    for raw in raws {
        let raw = raw?
            .filter(|r| !r.is_empty())
            .unwrap_or_else(|| "[]".into());
        let list: Vec<Value> = serde_json::from_str(&raw)
            .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
        for s in list.iter().filter_map(Value::as_str) {
            if RECALL_ALSO.iter().any(|p| s.starts_with(p)) && !out.iter().any(|o| o == s) {
                out.push(s.to_string());
            }
        }
    }
    Ok(out)
}

/// `write_atomic`: temp file next to the target, then rename.
fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = crate::memory::stage(
        path.parent().unwrap_or(Path::new(".")),
        "recall.json",
        text,
        None,
    )?;
    let res = std::fs::rename(&tmp, path);
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

/// Writes recall.json; returns the entry count `cmd_consolidate` prints.
pub fn write_recall(con: &Connection, cfg: &Config) -> rusqlite::Result<usize> {
    write_index(con, cfg, false)
}

/// Local trials share the same quotas but rotate eligible lessons at hook time.
pub(crate) fn write_index(con: &Connection, cfg: &Config, rotate: bool) -> rusqlite::Result<usize> {
    let mut scopes: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let mut st = con.prepare(
        "SELECT o.id, o.scope, o.text, COUNT(DISTINCT f.session) AS sessions, COUNT(*) AS proof \
         FROM observations o JOIN evidence v ON v.obs = o.id JOIN facts f ON f.id = v.fact \
         WHERE o.status IN ('active', 'winner', 'proposed') AND o.kind = 'lesson' GROUP BY o.id \
         ORDER BY sessions DESC, proof DESC, o.id",
    )?;
    let rows: Vec<(String, String, String)> = st
        .query_map([], |r| Ok((r.get("id")?, r.get("scope")?, r.get("text")?)))?
        .collect::<Result<_, _>>()?;
    for (id, scope, text) in rows {
        for sc in recall_scopes(con, &id, &scope)? {
            let lst = scopes.entry(sc).or_default();
            if rotate || lst.len() < RECALL_PER_SCOPE {
                lst.push(json!({"id": id, "text": text}));
            }
        }
    }
    let count = scopes.values().map(Vec::len).sum();
    let mut doc =
        json!({"version": 1, "at": utc_stamp(), "holdout_pct": cfg.holdout_pct, "scopes": scopes});
    if rotate {
        doc["rotate"] = Value::Bool(true);
    }
    let body = dumps(&doc, Style::UTF8_SORTED) + "\n";
    write_atomic(&cfg.state_dir.join("recall.json"), &body).map_err(io_err)?;
    Ok(count)
}
