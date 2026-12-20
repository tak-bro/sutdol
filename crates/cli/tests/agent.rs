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
    sutdol_with(root, "false", args)
}

/// The same, with `model` as the shell command that stands in for the model.
fn sutdol_with(root: &Path, model: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sutdol"))
        .env_clear()
        .current_dir(root)
        .env("HOME", root)
        .env("LEARN_STATE_DIR", root.join("state"))
        .env("IMPROVE_MODEL_CMD", model)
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

fn corrupt_state(root: &Path) {
    fs::create_dir_all(root.join("state")).unwrap();
    fs::write(root.join("state/learn.db"), "garbage").unwrap();
}

/// Plain `run` is the reference behaviour callers and the parity harness rely on: every stage is tried, each failure
/// is one line, the exit code is 0 and nothing else is printed.
#[test]
fn plain_run_reports_failed_stages_and_still_exits_zero() {
    let root = root("plain");
    corrupt_state(&root);
    let out = sutdol(&root, &["run"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout.is_empty(), "{}", text(&out.stdout));
    assert_eq!(
        text(&out.stderr).lines().collect::<Vec<_>>(),
        [
            "self-improve: retain failed: Error: file is not a database",
            "self-improve: consolidate failed: Error: file is not a database",
            "self-improve: judge failed: Error: file is not a database",
        ]
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn strict_run_exits_one_and_names_each_stage() {
    let root = root("strict");
    corrupt_state(&root);
    let out = sutdol(&root, &["run", "--strict"]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = text(&out.stderr);
    let lines: Vec<_> = stderr.lines().collect();
    assert_eq!(lines.len(), 6, "{stderr}");
    assert_eq!(
        lines[2],
        "self-improve: judge failed: Error: file is not a database"
    );
    assert_eq!(
        lines[3],
        "partial: retain failed, consolidate failed, judge failed"
    );
    assert!(lines[4].starts_with("fix: ") && lines[4].contains("learn.db"));
    assert!(lines[5].starts_with("retry: "));

    // with nothing wrong, --strict changes neither the exit code nor the output
    let clean = self::root("strict-clean");
    fs::create_dir_all(clean.join("claude")).unwrap();
    let plain = sutdol(&clean, &["run", "--today", "2026-11-08"]);
    let strict = sutdol(&clean, &["run", "--strict", "--today", "2026-11-08"]);
    assert_eq!(strict.status.code(), Some(0));
    assert_eq!(text(&strict.stdout), text(&plain.stdout));
    assert_eq!(text(&strict.stderr), text(&plain.stderr));
    assert!(!text(&strict.stderr).contains("partial:"));

    // a host that is not the lane runner does nothing: still exit 0, but --strict says so
    let skipped = Command::new(env!("CARGO_BIN_EXE_sutdol"))
        .env_clear()
        .env("HOME", &clean)
        .env("LEARN_STATE_DIR", clean.join("state"))
        .env("LANE_RUNNER", "some-other-host")
        .args(["run", "--strict"])
        .output()
        .unwrap();
    assert_eq!(skipped.status.code(), Some(0));
    assert_eq!(
        text(&skipped.stderr).lines().last(),
        Some("partial: retain skipped, consolidate skipped, judge skipped")
    );

    // --strict in the place of a missing --today value does not make a broken command run
    let broken = sutdol(&clean, &["run", "--today", "--strict", "2026-11-08"]);
    assert_eq!(broken.status.code(), Some(2));
    assert!(text(&broken.stdout).is_empty());

    // --strict is run's flag only
    assert_eq!(
        sutdol(&clean, &["judge", "--strict"]).status.code(),
        Some(2)
    );
    fs::remove_dir_all(root).unwrap();
    fs::remove_dir_all(clean).unwrap();
}

/// The order of the stages is the code's. Whatever the model prints (nothing, noise, or an answer that asks for
/// another order), each stage runs once, in the same order.
#[test]
fn the_stage_order_does_not_depend_on_the_model() {
    let answers = [
        "false",
        "echo noise",
        r#"echo '{"type":"result","structured_output":{"facts":[],"ops":[{"op":"run","stage":"judge"}],"next":"judge"}}'"#,
    ];
    for answer in answers {
        let root = root("order");
        for session in ["a", "b", "c"] {
            let file = root.join(format!("claude/project/{session}.jsonl"));
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(
                file,
                r#"{"type":"user","timestamp":"2026-11-06T10:02:00Z","message":{"content":[{"type":"tool_result","tool_use_id":"a","is_error":true,"content":"File has been modified since read"}]}}"#,
            )
            .unwrap();
        }
        let calls = root.join("model-calls");
        let model = format!("echo called >> '{}'; {answer}", calls.display());
        let out = sutdol_with(
            &root,
            &model,
            &["run", "--today", "2026-11-08", "--days", "3"],
        );
        assert_eq!(out.status.code(), Some(0), "{answer}");
        let stdout = text(&out.stdout);
        let stages: Vec<&str> = stdout
            .lines()
            .filter_map(|l| l.split_once(':').map(|(stage, _)| stage))
            .filter(|s| ["retain", "consolidate", "judge"].contains(s))
            .collect();
        assert_eq!(
            stages,
            ["retain", "consolidate", "judge"],
            "{answer}: {stdout}"
        );
        assert!(
            calls.exists(),
            "{answer}: the model was never asked, so this proves nothing"
        );
        fs::remove_dir_all(root).unwrap();
    }
}

/// A caller chooses a command from `--help` alone: every command has an entry, and the exit codes are spelled out.
#[test]
fn help_describes_every_command_and_the_exit_codes() {
    let root = root("help");
    let out = sutdol(&root, &["--help"]);
    assert_eq!(out.status.code(), Some(0));
    let help = text(&out.stdout);
    for cmd in [
        "scan",
        "status",
        "impact",
        "doctor",
        "demo",
        "init",
        "run",
        "retain",
        "consolidate",
        "judge",
        "local",
        "hook",
    ] {
        assert!(
            help.lines()
                .any(|l| l == format!("  {cmd}") || l.starts_with(&format!("  {cmd} "))),
            "no entry for {cmd}"
        );
    }
    assert!(help.contains("Exit codes: 0 done, 1 failed while running, 2 usage error."));
    assert!(help.contains("run --strict"));
    assert!(out.stderr.is_empty());

    // with no argument the short usage is still what comes back
    let bare = sutdol(&root, &[]);
    assert_eq!(bare.status.code(), Some(0));
    assert!(text(&bare.stdout).starts_with("usage: sutdol [--version | --help]"));
    assert!(!root.join("state").exists(), "--help wrote state");
    fs::remove_dir_all(root).unwrap();
}

/// retain can end without an error and still not have done its work. `--strict` says so in both cases.
#[test]
fn strict_run_reports_a_retain_that_did_not_finish() {
    // no transcript directory at all: nothing was read, the days stay open
    let missing = root("strict-unread");
    let args = ["run", "--strict", "--today", "2026-11-08", "--days", "3"];
    let out = sutdol(&missing, &args);
    assert_eq!(out.status.code(), Some(1));
    let stderr = text(&out.stderr);
    assert!(
        stderr.contains("partial: retain incomplete (days unread 3), consolidate ok, judge ok"),
        "{stderr}"
    );
    assert!(stderr.contains("\nfix: a transcript directory is missing or unreadable"));
    assert!(
        stderr
            .trim_end()
            .ends_with("retry: safe: the next run reads the open days again")
    );
    // plain run on the same home: the reference behaviour, exit 0
    assert_eq!(sutdol(&missing, &args[..1]).status.code(), Some(0));

    // a day with one error event and a model that fails: the events are stored, the facts are not
    let model_down = root("strict-model");
    let file = model_down.join("claude/project/c.jsonl");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(
        file,
        r#"{"type":"user","timestamp":"2026-11-06T10:02:00Z","message":{"content":[{"type":"tool_result","tool_use_id":"a","is_error":true,"content":"File has been modified since read"}]}}"#,
    )
    .unwrap();
    let out = sutdol(&model_down, &args);
    assert_eq!(out.status.code(), Some(1));
    let stderr = text(&out.stderr);
    assert!(
        stderr.contains("partial: retain degraded (model errors 1), consolidate ok, judge ok"),
        "{stderr}"
    );
    assert!(stderr.contains("\nfix: the model call failed"));
    fs::remove_dir_all(missing).unwrap();
    fs::remove_dir_all(model_down).unwrap();
}
