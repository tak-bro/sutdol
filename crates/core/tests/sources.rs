//! Composite source: Claude Code alone and Claude Code + absent codex/pi roots read the same events; an unreadable
//! Codex file keeps the day open. No network, no real model (it always fails; events do not need one).

use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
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

#[test]
fn composite_codex_root_is_a_file_keeps_claude() {
    let t = Tmp::new();
    let claude = claude_root(&t);
    let codex = t.path("codex-is-a-file");
    fs::write(&codex, "x").unwrap();
    let state = t.path("state");
    let source = composite(&claude, &codex, &t.path("no-pi"));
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
    assert_eq!(events_done(&state), 0);
}

// --- Codex: synthetic rollout files ---

fn row(kind: &str, payload: Value) -> String {
    serde_json::json!({"timestamp": "2026-11-07T10:00:00Z", "type": kind, "payload": payload})
        .to_string()
}

fn command(id: &str, cmd: [&str; 3], code: i64) -> String {
    row(
        "event_msg",
        serde_json::json!({"type": "item_completed", "item": {"type": "CommandExecution", "id": id,
            "command": cmd, "cwd": "/x", "status": if code == 0 { "completed" } else { "failed" },
            "exit_code": code, "aggregated_output": "fatal: no upstream branch"}}),
    )
}

fn message(kind: &str, text: &str) -> String {
    row(
        "event_msg",
        serde_json::json!({"type": "item_completed", "item": {"type": kind, "content": [{"type": "text", "text": text}]}}),
    )
}

fn meta() -> String {
    row(
        "session_meta",
        serde_json::json!({"id": "abc", "cwd": "/Users/x/workspace/alpha"}),
    )
}

fn codex_events(lines: &[String], tail: &str) -> Vec<retain::Event> {
    let t = Tmp::new();
    let file = t.path("codex/2026/11/07/rollout-1.jsonl");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, format!("{}\n{tail}", lines.join("\n"))).unwrap();
    let (events, complete) = retain::walk_days(&Codex::new(t.path("codex")), &days()).unwrap();
    assert!(complete);
    events
}

const PUSH: [&str; 3] = ["/bin/zsh", "-lc", "git push"];

#[test]
fn codex_failed_command_is_an_error_event() {
    let ev = codex_events(&[meta(), command("c1", PUSH, 1)], "");
    assert_eq!(ev.len(), 1);
    let e = &ev[0];
    assert_eq!((e.kind, e.project.as_str()), ("error", "alpha"));
    for want in ["tool:Bash", "bash:git", "project:alpha"] {
        assert!(e.scopes.contains(want), "{} lacks {want}", e.scopes);
    }
    assert_eq!(e.context, "git push");
    assert!(e.session.starts_with("codex-"));
}

#[test]
fn codex_successful_command_is_no_event() {
    assert!(codex_events(&[meta(), command("c1", PUSH, 0)], "").is_empty());
}

#[test]
fn codex_typed_correction_after_an_agent_turn() {
    let ev = codex_events(
        &[
            meta(),
            message("AgentMessage", "pushed to master"),
            message("UserMessage", "아니 그거 말고 main 브랜치로"),
        ],
        "",
    );
    assert_eq!(ev.len(), 1);
    assert_eq!((ev[0].kind, ev[0].human), ("correction", 1));
}

#[test]
fn codex_old_style_messages_work_too() {
    let old = |k: &str, m: &str| row("event_msg", serde_json::json!({"type": k, "message": m}));
    let ev = codex_events(
        &[
            old("agent_message", "pushed to master"),
            old("user_message", "아니 그거 말고 main 브랜치로"),
        ],
        "",
    );
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0].kind, "correction");
}

#[test]
fn codex_injected_response_items_are_not_human_turns() {
    let resp = |role: &str| {
        row(
            "response_item",
            serde_json::json!({"type": "message", "role": role, "content": [{"type": "input_text", "text": "아니 그거 말고 main 브랜치로"}]}),
        )
    };
    let ev = codex_events(
        &[
            meta(),
            message("AgentMessage", "done"),
            resp("user"),
            resp("developer"),
        ],
        "",
    );
    assert!(ev.is_empty());
}

#[test]
fn codex_truncated_last_line_keeps_the_other_events() {
    let ev = codex_events(
        &[meta(), command("c1", PUSH, 1)],
        r#"{"timestamp":"2026-11-07T10:09:00Z","type":"event_msg","payload":{"ty"#,
    );
    assert_eq!(ev.len(), 1);
}

#[test]
fn codex_user_message_not_doubled() {
    let old = row(
        "event_msg",
        serde_json::json!({"type": "user_message", "message": "아니 그거 말고 main 브랜치로"}),
    );
    let ev = codex_events(
        &[
            meta(),
            message("AgentMessage", "pushed to master"),
            message("UserMessage", "아니 그거 말고 main 브랜치로"),
            old,
        ],
        "",
    );
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0].kind, "correction");
}

// --- pi: synthetic session files ---

fn pi_row(n: u32, message: Value) -> String {
    serde_json::json!({"type": "message", "id": format!("m{n}"), "parentId": null,
        "timestamp": "2026-11-07T10:00:00Z", "message": message})
    .to_string()
}

fn pi_header() -> String {
    r#"{"type":"session","version":3,"id":"p1","timestamp":"2026-11-07T09:00:00Z","cwd":"/Users/x/workspace/alpha"}"#.to_string()
}

fn pi_call(n: u32, tool: &str, cmd: &str) -> String {
    pi_row(
        n,
        serde_json::json!({"role": "assistant", "content": [
            {"type": "thinking", "thinking": "hmm"},
            {"type": "toolCall", "id": format!("t{n}"), "name": tool, "arguments": {"command": cmd}}]}),
    )
}

fn pi_result(n: u32, is_error: bool) -> String {
    pi_row(
        n,
        serde_json::json!({"role": "toolResult", "toolCallId": format!("t{}", n - 1), "toolName": "bash",
            "content": [{"type": "text", "text": "gh: not found"}], "isError": is_error}),
    )
}

fn pi_text(n: u32, role: &str, text: &str) -> String {
    pi_row(
        n,
        serde_json::json!({"role": role, "content": [{"type": "text", "text": text}]}),
    )
}

fn pi_events(lines: &[String]) -> Vec<retain::Event> {
    let t = Tmp::new();
    let file = t.path("pi/--Users-x-workspace-alpha--/2026-11-07T09-00-00_p1.jsonl");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, lines.join("\n")).unwrap();
    let (events, complete) = retain::walk_days(&Pi::new(t.path("pi")), &days()).unwrap();
    assert!(complete);
    events
}

#[test]
fn pi_guarded_bash_error_is_an_error_event() {
    let ev = pi_events(&[
        pi_header(),
        pi_call(1, "guarded_bash", "gh pr view 12"),
        pi_result(2, true),
    ]);
    assert_eq!(ev.len(), 1);
    let e = &ev[0];
    assert_eq!((e.kind, e.project.as_str()), ("error", "alpha"));
    for want in ["tool:Bash", "bash:gh", "project:alpha"] {
        assert!(e.scopes.contains(want), "{} lacks {want}", e.scopes);
    }
    assert!(e.session.starts_with("pi-"));
}

#[test]
fn pi_result_without_is_error_is_no_event() {
    assert!(
        pi_events(&[
            pi_header(),
            pi_call(1, "bash", "gh pr view 12"),
            pi_result(2, false)
        ])
        .is_empty()
    );
}

#[test]
fn pi_system_message_is_not_a_correction() {
    let ev = pi_events(&[
        pi_header(),
        pi_text(1, "assistant", "done"),
        pi_text(2, "system", "아니 그거 말고 main 브랜치로"),
    ]);
    assert!(ev.is_empty());
}

#[test]
fn pi_typed_correction_after_an_assistant_turn() {
    let ev = pi_events(&[
        pi_header(),
        pi_text(1, "assistant", "pushed to master"),
        pi_text(2, "user", "아니 그거 말고 main 브랜치로"),
        "{broken".to_string(),
    ]);
    assert_eq!(ev.len(), 1);
    assert_eq!((ev[0].kind, ev[0].human), ("correction", 1));
}

#[test]
fn pi_project_scope_equals_the_claude_one() {
    let t = Tmp::new();
    let claude = claude_root(&t); // dir -Users-x-workspace-alpha
    let (c, _) = retain::walk_days(&ClaudeCode::new(&claude), &days()).unwrap();
    let p = pi_events(&[
        pi_header(),
        pi_call(1, "bash", "gh pr view 12"),
        pi_result(2, true),
    ]);
    assert!(c[0].scopes.contains("project:alpha") && p[0].scopes.contains("project:alpha"));
    assert_eq!(c[0].project, p[0].project);
}

// --- headless, size cap, symlinks ---

fn exec_meta(originator: &str) -> String {
    row(
        "session_meta",
        serde_json::json!({"id": "abc", "cwd": "/Users/x/workspace/alpha", "originator": originator, "source": if originator == "codex_exec" { "exec" } else { "cli" }}),
    )
}

fn correction_turns(originator: &str) -> Vec<retain::Event> {
    codex_events(
        &[
            exec_meta(originator),
            message("AgentMessage", "pushed to master"),
            message("UserMessage", "아니 그거 말고 main 브랜치로"),
        ],
        "",
    )
}

#[test]
fn codex_exec_session_has_no_human_turns() {
    assert!(correction_turns("codex_exec").is_empty());
}

#[test]
fn codex_interactive_session_still_has_its_correction() {
    for o in ["codex-tui", "codex_cli_rs"] {
        let ev = correction_turns(o);
        assert_eq!((ev.len(), ev[0].kind), (1, "correction"), "{o}");
    }
}

/// A long-running session's transcript passes 64 MiB. Skipping it kept every day of the walk open, so no agent's facts
/// were extracted until it left the window.
#[test]
fn a_transcript_over_64_mib_is_read_and_closes_the_day() {
    let t = Tmp::new();
    let filler = format!(
        "{{\"timestamp\":\"2026-11-07T09:00:00Z\",\"type\":\"response_item\",\"payload\":{{\"text\":\"{}\"}}}}\n",
        "x".repeat(1 << 20)
    );
    let write = |rel: &str, head: &str, tail: &str| {
        let path = t.path(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut out = std::io::BufWriter::new(fs::File::create(&path).unwrap());
        writeln!(out, "{head}").unwrap();
        for _ in 0..65 {
            out.write_all(filler.as_bytes()).unwrap();
        }
        writeln!(out, "{tail}").unwrap();
        out.flush().unwrap();
        assert!(fs::metadata(&path).unwrap().len() > 64 << 20);
    };
    write(
        "codex/2026/11/07/rollout-1.jsonl",
        &meta(),
        &command("c1", PUSH, 1),
    );
    write(
        "pi/--Users-x-workspace-alpha--/2026-11-07T09-00-00_p1.jsonl",
        &pi_header(),
        &format!(
            "{}\n{}",
            pi_call(1, "bash", "gh pr list"),
            pi_result(2, true)
        ),
    );
    for source in [
        Box::new(Codex::new(t.path("codex"))) as Box<dyn TranscriptSource>,
        Box::new(Pi::new(t.path("pi"))),
    ] {
        let (ev, complete) = retain::walk_days(source.as_ref(), &days()).unwrap();
        assert!(ev.len() == 1 && complete);
    }
}

#[cfg(unix)]
#[test]
fn composite_symlinked_codex_file_is_skipped() {
    let t = Tmp::new();
    let real = t.path("elsewhere/rollout-1.jsonl");
    fs::create_dir_all(real.parent().unwrap()).unwrap();
    fs::write(&real, format!("{}\n{}\n", meta(), command("c1", PUSH, 1))).unwrap();
    let link = t.path("codex/2026/11/07/rollout-1.jsonl");
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let (ev, complete) = retain::walk_days(&Codex::new(t.path("codex")), &days()).unwrap();
    assert!(ev.is_empty() && complete);
}

#[test]
fn review_mixed_codex() {
    let ev = codex_events(
        &[
            meta(),
            message("AgentMessage", "pushed to master"),
            row(
                "event_msg",
                serde_json::json!({"type":"user_message","message":"아니 그거 말고 main 브랜치로"}),
            ),
            message("AgentMessage", "fixed"),
            message("UserMessage", "thanks"),
        ],
        "",
    );
    assert_eq!(ev.len(), 1);
}

#[test]
fn review_pi_edit_body() {
    let ev = pi_events(&[
        pi_header(),
        pi_row(
            1,
            serde_json::json!({"role":"assistant","content":[{"type":"toolCall","id":"t1","name":"edit","arguments":{"path":"foo","oldText":"private before","newText":"private after"}}]}),
        ),
        pi_result(2, true),
    ]);
    assert_eq!(ev.len(), 1);
    assert!(!ev[0].context.contains("private"), "{}", ev[0].context);
}
