//! Ports learn.py `recall_scopes` and `write_recall` (holdout_pct lives in `Config`), plus self-improve.py `write_atomic`.

use crate::clock::utc_stamp;
use crate::config::Config;
use crate::pyjson::{Style, dumps};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

/// A lesson is also recalled at the shell programs its evidence came from: a `hook:` lesson has no call of its own.
/// Not at the evidence's skills: a skill's start is far from the mistake, and it used up the lesson's one showing per session.
const RECALL_ALSO: &str = "bash:";

fn io_err(e: std::io::Error) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(Box::new(e))
}

/// The observation's own scope, then the bash scopes its evidence events carried.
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
            if s.starts_with(RECALL_ALSO) && !out.iter().any(|o| o == s) {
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

/// Writes recall.json with every recallable lesson per scope, marked `rotate`: the hook gives each session its own
/// window of a crowded scope, so a lesson below the top ranks still gets exposures and a verdict.
/// Returns the entry count `cmd_consolidate` prints.
pub fn write_recall(con: &Connection, cfg: &Config) -> rusqlite::Result<usize> {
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
            scopes
                .entry(sc)
                .or_default()
                .push(json!({"id": id, "text": text}));
        }
    }
    let count = scopes.values().map(Vec::len).sum();
    let doc = json!({
        "version": 1,
        "at": utc_stamp(),
        "holdout_pct": cfg.holdout_pct,
        "rotate": true,
        "scopes": scopes
    });
    let body = dumps(&doc, Style::UTF8_SORTED) + "\n";
    write_atomic(&cfg.state_dir.join("recall.json"), &body).map_err(io_err)?;
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::connect;

    /// A hook lesson is recalled at the command that trips the hook; no lesson is recalled at a skill it only shared a
    /// session with.
    #[test]
    fn evidence_adds_its_shell_program_and_never_its_skill() {
        let dir = std::env::temp_dir().join(format!("sutdol-recall-{}", crate::ids::nonce()));
        std::fs::create_dir(&dir).unwrap();
        let con = connect(&dir).unwrap();
        con.execute_batch(
            r#"INSERT INTO events (id, scopes) VALUES ('e', '["hook:commit.py","bash:git","skill:ship","tool:Bash"]');
            INSERT INTO facts (id, event) VALUES ('f', 'e');
            INSERT INTO evidence (obs, fact) VALUES ('o', 'f');"#,
        )
        .unwrap();
        assert_eq!(
            recall_scopes(&con, "o", "hook:commit.py").unwrap(),
            ["hook:commit.py", "bash:git"]
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_crowded_scope_lists_every_lesson_for_the_hook_to_rotate() {
        let dir = std::env::temp_dir().join(format!("sutdol-recall-{}", crate::ids::nonce()));
        std::fs::create_dir(&dir).unwrap();
        let state = dir.to_string_lossy().into_owned();
        let cfg = Config::from_lookup(|k| (k == "LEARN_STATE_DIR").then(|| state.clone()));
        let con = connect(&dir).unwrap();
        for i in 0..5 {
            let (obs, fact) = (format!("o{i}"), format!("f{i}"));
            con.execute(
                "INSERT INTO observations (id, scope, text, kind, status) \
                 VALUES (?, 'tool:REPL', 'tip', 'lesson', 'active')",
                [&obs],
            )
            .unwrap();
            con.execute(
                "INSERT INTO facts (id, event, scope, session, day) VALUES (?, 'none', 'tool:REPL', ?, '2026-12-01')",
                [&fact, &format!("s{i}")],
            )
            .unwrap();
            con.execute(
                "INSERT INTO evidence (obs, fact) VALUES (?, ?)",
                [&obs, &fact],
            )
            .unwrap();
        }
        assert_eq!(write_recall(&con, &cfg).unwrap(), 5);
        let doc: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("recall.json")).unwrap())
                .unwrap();
        assert_eq!(doc["rotate"], Value::Bool(true));
        assert_eq!(doc["scopes"]["tool:REPL"].as_array().unwrap().len(), 5);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
