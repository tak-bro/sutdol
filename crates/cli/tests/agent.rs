//! The agent contract (docs/agent-contract.md) at the binary's edge: what a caller reads after a failed call.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use sutdol_core::ids::nonce;

fn root(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sutdol-agent-{tag}-{}", nonce()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// sutdol in an empty home: transcripts under `<root>/claude`, state under `<root>/state`, a model that always fails.
fn sutdol(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sutdol"))
        .env_clear()
        .current_dir(root)
        .env("HOME", root)
        .env("LEARN_STATE_DIR", root.join("state"))
        .env("IMPROVE_MODEL_CMD", "false")
        .env("SUTDOL_SOURCES", "claude")
        .env("CLAUDE_PROJECTS_DIR", root.join("claude"))
        .args(args)
        .output()
        .unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn a_failed_call_keeps_its_error_line_and_adds_fix_and_retry() {
    let root = root("errors");
    let out = sutdol(&root, &["retain", "--today", "nope"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        text(&out.stderr).lines().collect::<Vec<_>>(),
        [
            "sutdol: retain failed: Invalid isoformat string: 'nope'",
            "fix: pass --today as YYYY-MM-DD, a UTC date such as 2026-12-19",
            "retry: same error until the fix, then safe to run again",
        ]
    );
    assert!(out.stdout.is_empty());

    let out = sutdol(&root, &["bogus"]);
    assert_eq!(out.status.code(), Some(2));
    let stderr = text(&out.stderr);
    let lines: Vec<_> = stderr.lines().collect();
    assert_eq!(lines[0], "sutdol: unknown argument: bogus");
    assert!(lines[1].starts_with("usage: sutdol"));
    assert!(lines[lines.len() - 2].starts_with("fix: "));
    assert_eq!(
        lines[lines.len() - 1],
        "retry: same error until the fix, then safe to run again; nothing ran"
    );
    fs::remove_dir_all(root).unwrap();
}

/// "safe to run again" is a claim about retain: a second run over the same days stores nothing new.
#[test]
fn a_second_retain_adds_nothing() {
    let root = root("retry");
    let file = root.join("claude/project/c.jsonl");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(
        file,
        r#"{"type":"user","timestamp":"2026-11-06T10:02:00Z","message":{"content":[{"type":"tool_result","tool_use_id":"a","is_error":true,"content":"File has been modified since read"}]}}"#,
    )
    .unwrap();
    let retain = || sutdol(&root, &["retain", "--today", "2026-11-08", "--days", "3"]);
    let status = || text(&sutdol(&root, &["status"]).stdout);

    let first = retain();
    assert_eq!(first.status.code(), Some(0), "{}", text(&first.stderr));
    assert!(
        text(&first.stdout).contains("events +1"),
        "{}",
        text(&first.stdout)
    );
    let before = status();
    let second = retain();
    assert_eq!(second.status.code(), Some(0));
    assert!(
        text(&second.stdout).contains("events +0"),
        "{}",
        text(&second.stdout)
    );
    assert_eq!(status(), before);
    fs::remove_dir_all(root).unwrap();
}
