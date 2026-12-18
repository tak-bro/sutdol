//! Composite source: Claude Code alone and Claude Code + absent codex/pi roots read the same events; an unreadable
//! Codex file keeps the day open. No network, no real model (it always fails; events do not need one).

use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use sutdol_core::config::Config;
use sutdol_core::model::Model;
use sutdol_core::retain;
use sutdol_core::source::{Composite, TranscriptSource};
use sutdol_core::source::{claude_code::ClaudeCode, codex::Codex, pi::Pi};
use sutdol_core::store::connect;

static N: AtomicU32 = AtomicU32::new(0);

struct Tmp(PathBuf);
impl Tmp {
    fn new() -> Tmp {
        let n = N.fetch_add(1, Ordering::SeqCst);
        let p = std::env::temp_dir().join(format!("sutdol-sources-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        Tmp(p)
    }
    fn path(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct NoModel;
impl Model for NoModel {
    fn ask(&self, _: &str, _: &Value, _: &str) -> Result<Value, String> {
        Err("no model".into())
    }
}

const ROW_USE: &str = r#"{"type":"assistant","timestamp":"2026-11-07T10:01:00Z","message":{"content":[{"type":"tool_use","id":"b1","name":"Bash","input":{"command":"gh pr view 12"}}]}}"#;
const ROW_ERR: &str = r#"{"type":"user","timestamp":"2026-11-07T10:02:00Z","message":{"content":[{"type":"tool_result","tool_use_id":"b1","is_error":true,"content":"Exit code 1\nGraphQL: nope"}]}}"#;

/// A Claude projects root with one session holding a Bash error on 2026-11-07.
fn claude_root(t: &Tmp) -> PathBuf {
    let root = t.path("projects");
    let dir = root.join("-Users-x-workspace-alpha");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("s1.jsonl"), format!("{ROW_USE}\n{ROW_ERR}\n")).unwrap();
    root
}

fn days() -> BTreeSet<String> {
    ["2026-11-07".to_string()].into()
}

fn cfg(state: &Path) -> Config {
    let host = std::process::Command::new("sh")
        .args([
            "-c",
            "/usr/sbin/scutil --get LocalHostName 2>/dev/null || hostname -s",
        ])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap();
    let state = state.display().to_string();
    Config::from_lookup(|k| match k {
        "LANE_RUNNER" => Some(host.clone()),
        "LEARN_STATE_DIR" => Some(state.clone()),
        "HOME" => Some("/h".into()),
        _ => None,
    })
}

fn composite(claude: &Path, codex: &Path, pi: &Path) -> Composite {
    let sources: Vec<Box<dyn TranscriptSource>> = vec![
        Box::new(ClaudeCode::new(claude)),
        Box::new(Codex::new(codex)),
        Box::new(Pi::new(pi)),
    ];
    Composite::new(sources)
}

fn events_done(state: &Path) -> i64 {
    connect(state)
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM days WHERE events_done = 1 AND day = '2026-11-07'",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

#[test]
fn composite_with_absent_roots_matches_claude_alone() {
    let t = Tmp::new();
    let claude = claude_root(&t);
    let alone = retain::walk_days(&ClaudeCode::new(&claude), &days()).unwrap();
    let both = retain::walk_days(
        &composite(&claude, &t.path("no-codex"), &t.path("no-pi")),
        &days(),
    )
    .unwrap();
    assert_eq!(alone.0.len(), 1);
    assert!(alone.1 && both.1);
    let ids = |e: &[retain::Event]| e.iter().map(|e| e.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(&alone.0), ids(&both.0));
}

#[test]
fn composite_run_marks_the_day_done() {
    let t = Tmp::new();
    let claude = claude_root(&t);
    let state = t.path("state");
    let source = composite(&claude, &t.path("no-codex"), &t.path("no-pi"));
    let report = retain::run(
        &cfg(&state),
        &source,
        &NoModel,
        Some("2026-11-08"),
        3,
        false,
    )
    .unwrap()
    .unwrap();
    assert_eq!(report.added, 1);
    assert_eq!(events_done(&state), 1);
}

#[cfg(unix)]
#[test]
fn composite_unreadable_codex_file_keeps_the_day_open() {
    use std::os::unix::fs::PermissionsExt;
    let t = Tmp::new();
    let claude = claude_root(&t);
    let codex = t.path("codex");
    let file = codex.join("2026/11/07/rollout-x.jsonl");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "{}\n").unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
    let state = t.path("state");
    let source = composite(&claude, &codex, &t.path("no-pi"));
    let res = retain::run(
        &cfg(&state),
        &source,
        &NoModel,
        Some("2026-11-08"),
        3,
        false,
    );
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    let report = res.unwrap().unwrap();
    assert_eq!(report.added, 1); // Claude's event is still kept
    assert_eq!(events_done(&state), 0);
}

#[test]
fn composite_config_sources_parse() {
    let get = |v: Option<&str>| {
        let v = v.map(String::from);
        Config::from_lookup(move |k| (k == "SUTDOL_SOURCES").then(|| v.clone()).flatten()).sources
    };
    assert_eq!(get(None), ["claude", "codex", "pi"]);
    assert_eq!(get(Some("claude")), ["claude"]);
    assert_eq!(get(Some(" Codex , bogus")), ["codex"]);
}
