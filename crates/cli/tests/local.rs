use std::fs;
use std::io::Write;
use std::process::{Command, Stdio};
use sutdol_core::ids::nonce;

#[test]
fn local_learns_recalls_and_retires_only_on_new_evidence() {
    trial("treat", "retired");
}

#[test]
fn local_keeps_winners_in_recall_without_landing() {
    trial("holdout", "winner");
}

fn trial(failing_arm: &str, expected: &str) {
    let root = std::env::temp_dir().join(format!("sutdol-local-{}", nonce()));
    let project = root.join("claude/project");
    let local = root.join("state/local");
    fs::create_dir_all(&project).unwrap();
    let session = |id: &str, day: &str, hour: &str| {
        fs::write(
            project.join(format!("{id}.jsonl")),
            format!(
                r#"{{"type":"assistant","timestamp":"{day}T{hour}:01:00Z","message":{{"content":[{{"type":"tool_use","id":"a","name":"Edit","input":{{"file_path":"/project/src.rs"}}}}]}}}}
{{"type":"user","timestamp":"{day}T{hour}:02:00Z","message":{{"content":[{{"type":"tool_result","tool_use_id":"a","is_error":true,"content":"File has been modified since read PRIVATE"}}]}}}}"#
            ),
        )
        .unwrap();
    };
    let now = std::cell::Cell::new("2024-11-09T00:00:00Z");
    let cli = |args: &[&str], input: &str| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_sutdol"))
            .env_clear()
            .current_dir(&root)
            .env("HOME", &root)
            .env("IMPROVE_NOW", now.get())
            .env("LEARN_STATE_DIR", root.join("state"))
            .env("LEARN_HOLDOUT_PCT", "0")
            .env("IMPROVE_REPO", &root)
            .env("IMPROVE_MODEL_CMD", "touch model-called")
            .env("SUTDOL_SOURCES", "claude")
            .env("CLAUDE_PROJECTS_DIR", root.join("claude"))
            .arg("local")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "{args:?} {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert!(!stdout.contains("PRIVATE"));
        stdout
    };
    let run = |today| cli(&["--today", today, "--days", "7"], "");
    let recall = || fs::read_to_string(local.join("recall.json")).unwrap();
    session("one", "2024-11-05", "10");
    run("2024-11-06");
    assert!(!recall().contains("Re-read"));
    session("two", "2024-11-06", "10");
    run("2024-11-07");
    assert!(local.join("learn.db").is_file());
    assert!(recall().contains("Re-read") && !recall().contains("PRIVATE"));
    let hook = |tool: &str| {
        cli(
            &["hook"],
            &format!(
                r#"{{"hook_event_name":"PreToolUse","session_id":"demo","tool_name":"{tool}","tool_input":{{}}}}"#
            ),
        )
    };
    assert!(hook("Read").is_empty());
    assert!(hook("Edit").contains("Re-read"));
    assert!(hook("Edit").is_empty());
    let impact = cli(&["impact"], "");
    assert!(impact.contains("tool:Edit") && impact.contains("need 15 shown, 15 hidden"));

    let path = local.join("exposures.jsonl");
    let logged = fs::read_to_string(&path).unwrap();
    assert_eq!(logged.lines().count(), 1);
    let obs = logged
        .split_once("\"obs\"")
        .unwrap()
        .1
        .split('"')
        .nth(1)
        .unwrap();
    // The first sample also has expired exposures. They must disappear before scoring.
    cli(&["--today", "2024-10-11", "--days", "11"], "");
    let clean = if failing_arm == "treat" {
        "holdout"
    } else {
        "treat"
    };
    let mut rows = format!(
        r#"{{"ts":"2024-10-10T10:00:00Z","session":"expires-tomorrow","obs":"{obs}","arm":"{clean}"}}
{{"ts":"2024-10-01T10:00:00Z","session":"expired","obs":"{obs}","arm":"holdout"}}
"#
    );
    for (day, today) in [("2024-11-07", "2024-11-08"), ("2024-11-08", "2024-11-09")] {
        for arm in ["treat", "holdout"] {
            for i in 0..15 {
                let id = format!("{day}-{arm}-{i}");
                // Only the selected group fails after exposure.
                session(&id, day, if arm == failing_arm { "11" } else { "09" });
                rows.push_str(&format!(
                    r#"{{"ts":"{day}T10:00:00Z","session":"{id}","obs":"{obs}","scope":"tool:Edit","arm":"{arm}"}}
"#
                ));
            }
        }
        fs::write(&path, &rows).unwrap();
        run(today);
        if day == "2024-11-07" {
            assert!(recall().contains("Re-read"));
            let before = cli(&["impact"], "");
            assert!(before.contains("[active]") && before.contains("15/15 (100%)"));
            run(today);
            assert_eq!(before, cli(&["impact"], ""));
            now.set("2024-11-10T00:00:00Z");
            run(today);
            assert!(cli(&["impact"], "").contains("[active]"));
            assert!(recall().contains("Re-read"));
        }
    }
    assert_eq!(recall().contains("Re-read"), expected == "winner");
    assert!(cli(&["impact"], "").contains(expected));
    assert!(
        !fs::read(local.join("learn.db"))
            .unwrap()
            .windows(7)
            .any(|w| w == b"PRIVATE")
    );
    let init = cli(&["init"], "");
    assert!(init.contains("local hook") && init.contains("local run"));
    assert!(!root.join("state/learn.db").exists());
    assert!(!root.join("model-called").exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn local_hook_ignores_a_link_back_to_the_parent_state() {
    let root = std::env::temp_dir().join(format!("sutdol-link-{}", nonce()));
    fs::create_dir_all(&root).unwrap();
    std::os::unix::fs::symlink(&root, root.join("local")).unwrap();
    fs::write(
        root.join("recall.json"),
        r#"{"scopes":{"tool:Edit":[{"id":"a","text":"parent"}]}}"#,
    )
    .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_sutdol"))
        .env_clear()
        .env("LEARN_STATE_DIR", &root)
        .args(["local", "hook"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let _ =
        child.stdin.take().unwrap().write_all(
            br#"{"hook_event_name":"PreToolUse","session_id":"fresh","tool_name":"Edit"}"#,
        );
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success() && out.stdout.is_empty());
    assert!(!root.join("exposures.jsonl").exists());
    fs::remove_dir_all(root).unwrap();
}
