use std::fs;
use std::process::Command;
use sutdol_core::ids::nonce;

#[test]
fn scan_ranks_sessions_and_exports_only_fixed_advice() {
    let root = std::env::temp_dir().join(format!("sutdol-scan-{}", nonce()));
    let fixture = |path: &str, rows: &str| {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, rows).unwrap();
    };
    fixture(
        "claude/project/c.jsonl",
        r#"{"type":"user","timestamp":"2026-11-06T10:02:00Z","message":{"content":[{"type":"tool_result","tool_use_id":"a","is_error":true,"content":"File has been modified since read PRIVATE"},{"type":"tool_result","tool_use_id":"b","is_error":true,"content":"File has been modified since read PRIVATE"},{"type":"tool_result","tool_use_id":"c","is_error":true,"content":"PRIVATE mismatch 42"}]}}"#,
    );
    fixture(
        "codex/2026/11/07/rollout-x.jsonl",
        r#"{"timestamp":"2026-11-07T10:01:00Z","type":"session_meta","payload":{"id":"x","cwd":"/project"}}
{"timestamp":"2026-11-07T10:02:00Z","type":"event_msg","payload":{"type":"item_completed","item":{"type":"CommandExecution","id":"x1","command":["bash","-lc","edit"],"exit_code":1,"aggregated_output":"File has been modified since read PRIVATE"}}}"#,
    );
    fixture(
        "pi/--project--/2026-11-07T09-00-00_p1.jsonl",
        r#"{"type":"session","id":"p1","cwd":"/project"}
{"type":"message","id":"m1","timestamp":"2026-11-07T10:00:00Z","message":{"role":"toolResult","toolCallId":"t1","isError":true,"content":"File has been modified since read PRIVATE"}}
{"type":"message","id":"m2","timestamp":"2026-11-07T10:01:00Z","message":{"role":"toolResult","toolCallId":"t2","isError":true,"content":"PRIVATE mismatch 73"}}"#,
    );

    let run = |sources: &str, days: &str, args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_sutdol"))
            .env_clear()
            .current_dir(&root)
            .env("HOME", &root)
            .env("LEARN_STATE_DIR", root.join("state"))
            .env("IMPROVE_REPO", &root)
            .env("IMPROVE_MODEL_CMD", "touch model-called")
            .env("SUTDOL_SOURCES", sources)
            .env("CLAUDE_PROJECTS_DIR", root.join("claude"))
            .env("CODEX_SESSIONS_DIR", root.join("codex"))
            .env("PI_CODING_AGENT_SESSION_DIR", root.join("pi"))
            .args(["scan", "--today", "2026-11-08", "--days", days])
            .args(args)
            .output()
            .unwrap()
    };
    let scan = |sources, args: &[&str]| {
        let out = run(sources, "7", args);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };
    let all = "claude,codex,pi";
    let report = scan(all, &[]);
    assert!(
        report.contains("Stale edit") && report.contains("3 sessions"),
        "{report}"
    );
    assert!(!report.contains("PRIVATE"));
    let rules = scan(all, &["--rules"]);
    assert!(rules.contains("Re-read") && rules.contains("- "), "{rules}");
    assert!(!rules.contains("PRIVATE"));
    assert!(!scan("claude", &["--rules"]).contains("Re-read"));
    assert!(scan(all, &["--details"]).contains("PRIVATE mismatch <n>"));
    assert!(!run(all, "0", &[]).status.success());
    assert!(!run(all, "-1", &[]).status.success());
    assert!(!run(all, "366", &[]).status.success());
    assert!(!run(all, "1", &["--today", "bad"]).status.success());
    assert!(!run(all, "7", &["--rules", "--details"]).status.success());
    assert!(rules.contains("3 sessions · 2 days · 4 events"));
    assert!(report.contains("·····●●"));
    assert!(scan(all, &["--days=1"]).contains("2 sessions · 1 day · 2 events"));
    fs::rename(root.join("claude"), root.join("unavailable")).unwrap();
    let partial = run(all, "7", &["--rules"]);
    assert!(!partial.status.success() && partial.stdout.is_empty());
    let auto = Command::new(env!("CARGO_BIN_EXE_sutdol"))
        .env_clear()
        .env("HOME", &root)
        .env("CODEX_SESSIONS_DIR", root.join("codex"))
        .env("PI_CODING_AGENT_SESSION_DIR", root.join("pi"))
        .args(["scan", "--today", "2026-11-08", "--rules"])
        .output()
        .unwrap();
    assert!(auto.status.success() && String::from_utf8_lossy(&auto.stdout).contains("Re-read"));
    assert!(!root.join("state").exists());
    assert!(!root.join("model-called").exists());
    fs::remove_dir_all(root).unwrap();
}
