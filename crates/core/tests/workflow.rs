//! Repeated manual workflows (#7): retain keeps one tool-order signature per typed turn (`retain_*`), consolidate turns
//! a signature repeated without a skill into a workflow observation (`detect_*`), and the judge routes it to the
//! no-merge issue path only (`route_*`). No network, no real model.

use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use sutdol_core::act::act_all;
use sutdol_core::config::Config;
use sutdol_core::consolidate;
use sutdol_core::model::Model;
use sutdol_core::retain;
use sutdol_core::source::claude_code::ClaudeCode;
use sutdol_core::store::connect;

static N: AtomicU32 = AtomicU32::new(0);

struct Tmp(PathBuf);
impl Tmp {
    fn new() -> Tmp {
        let n = N.fetch_add(1, Ordering::SeqCst);
        let p = std::env::temp_dir().join(format!("sutdol-workflow-{}-{n}", std::process::id()));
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

/// One typed turn: what the person typed, then the agent's tool calls as (tool name, input).
type Turn<'a> = (&'a str, Vec<(&'a str, Value)>);

fn bash(cmd: &str) -> (&'static str, Value) {
    ("Bash", json!({ "command": cmd }))
}

/// The release routine the fixtures repeat, with read-only noise between the steps.
fn release() -> Vec<(&'static str, Value)> {
    vec![
        bash("git worktree add ../wt -b feat/x origin/main"),
        bash("ls -la && git status"),
        bash("cd ../wt && cargo test --workspace"),
        ("Read", json!({ "file_path": "/x/README.md" })),
        bash("rtk gh pr create --fill"),
        bash("cat out.txt | head -3"),
    ]
}

/// Writes one Claude Code session (`<root>/-Users-x-workspace-<project>/<id>.jsonl`) on `day`.
fn session(root: &Path, project: &str, id: &str, day: &str, turns: &[Turn]) {
    let dir = root.join(format!("-Users-x-workspace-{project}"));
    fs::create_dir_all(&dir).unwrap();
    let mut rows = Vec::new();
    let mut n = 0;
    for (said, calls) in turns {
        n += 1;
        rows.push(json!({"type": "user", "timestamp": format!("{day}T10:{n:02}:00Z"), "uuid": format!("{id}-u{n}"),
            "origin": {"kind": "human"}, "message": {"content": said}}));
        for (name, input) in calls {
            n += 1;
            let tid = format!("{id}-t{n}");
            rows.push(json!({"type": "assistant", "timestamp": format!("{day}T10:{n:02}:00Z"),
                "message": {"content": [{"type": "tool_use", "id": tid, "name": name, "input": input}]}}));
            rows.push(json!({"type": "user", "timestamp": format!("{day}T10:{n:02}:30Z"),
                "message": {"content": [{"type": "tool_result", "tool_use_id": tid, "content": "ok"}]}}));
        }
    }
    let body: Vec<String> = rows.iter().map(Value::to_string).collect();
    fs::write(dir.join(format!("{id}.jsonl")), body.join("\n") + "\n").unwrap();
}

fn cfg(t: &Tmp) -> Config {
    let state = t.path("state").display().to_string();
    let home = t.path("home").display().to_string();
    let issue = t.path("issue.sh").display().to_string();
    Config::from_lookup(move |k| match k {
        "LEARN_STATE_DIR" => Some(state.clone()),
        "HOME" => Some(home.clone()),
        "LEARN_ISSUE_CMD" => Some(issue.clone()),
        "NOTIFY_CMD" => Some("true".into()),
        _ => None,
    })
}

fn retain_days(t: &Tmp, today: &str, n: i64) {
    retain::run(
        &cfg(t),
        &ClaudeCode::new(t.path("projects")),
        &NoModel,
        Some(today),
        n,
        false,
    )
    .unwrap()
    .unwrap();
}

/// (steps, covered) of every stored turn, by session then time.
fn flows(t: &Tmp) -> Vec<(String, String, i64)> {
    let con = connect(&t.path("state")).unwrap();
    let mut stmt = con
        .prepare("SELECT session, steps, covered FROM workflows ORDER BY session, ts")
        .unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

const RELEASE: &str = "git worktree → cargo test → gh pr create";

#[test]
fn retain_stores_one_row_per_turn_with_three_steps() {
    let t = Tmp::new();
    let root = t.path("projects");
    session(
        &root,
        "alpha",
        "s1",
        "2026-11-07",
        &[
            ("릴리즈 브랜치 만들어 PR 올려줘", release()),
            ("테스트만 다시", vec![bash("cargo test")]),
        ],
    );
    retain_days(&t, "2026-11-08", 3);
    assert_eq!(flows(&t), vec![("s1".into(), RELEASE.into(), 0)]);
    // a second run over the same days stores nothing twice
    retain::run(
        &cfg(&t),
        &ClaudeCode::new(&root),
        &NoModel,
        Some("2026-11-08"),
        3,
        true,
    )
    .unwrap();
    assert_eq!(flows(&t).len(), 1);
}

#[test]
fn retain_marks_skill_and_slash_command_turns_covered() {
    let t = Tmp::new();
    let root = t.path("projects");
    let mut with_skill = vec![("Skill", json!({ "skill": "ship" }))];
    with_skill.extend(release());
    session(
        &root,
        "alpha",
        "s1",
        "2026-11-07",
        &[
            (
                "<command-message>ship</command-message>\n<command-name>/ship</command-name>",
                release(),
            ),
            ("다시 올려줘", with_skill),
            ("이번엔 직접", release()),
        ],
    );
    retain_days(&t, "2026-11-08", 3);
    let got: Vec<(String, i64)> = flows(&t).into_iter().map(|(_, s, c)| (s, c)).collect();
    assert_eq!(
        got,
        vec![
            (RELEASE.into(), 1),
            (RELEASE.into(), 1),
            (RELEASE.into(), 0)
        ]
    );
}

#[test]
fn retain_reads_code_mode_shell_and_mcp_tools() {
    let t = Tmp::new();
    let root = t.path("projects");
    let code = "const a = await $`git worktree add ../wt -b x`;\nawait $`rg -n foo src`;\nawait $`cargo test`.nothrow();";
    session(
        &root,
        "alpha",
        "s1",
        "2026-11-07",
        &[(
            "배포",
            vec![
                ("REPL", json!({ "code": code })),
                ("mcp__github__create_pull_request", json!({ "title": "x" })),
            ],
        )],
    );
    retain_days(&t, "2026-11-08", 3);
    let got: Vec<String> = flows(&t).into_iter().map(|(_, s, _)| s).collect();
    assert_eq!(
        got,
        vec!["git worktree → cargo test → mcp__github__create_pull_request".to_string()]
    );
}

#[test]
fn retain_keeps_typed_text_out_of_the_signature() {
    let t = Tmp::new();
    session(
        &t.path("projects"),
        "alpha",
        "s1",
        "2026-11-07",
        &[("비밀 계획 sk-ant-api03-zzzz 공유", release())],
    );
    retain_days(&t, "2026-11-08", 3);
    let con = connect(&t.path("state")).unwrap();
    let dump: String = con
        .query_row(
            "SELECT group_concat(session || project || day || ts || steps, '|') FROM workflows",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(!dump.contains("비밀") && !dump.contains("sk-ant"), "{dump}");
}
/// A three-step routine of its own per `n`; `tag` adds a fourth step.
fn routine(n: u32, tag: bool) -> Vec<(&'static str, Value)> {
    let mut calls = vec![
        bash(&format!("./tool{n}.sh build --release")),
        bash(&format!("./tool{n}.sh test ./x")),
        bash(&format!("./tool{n}.sh ship")),
    ];
    if tag {
        calls.push(bash(&format!("./tool{n}.sh tag v1")));
    }
    calls
}

/// The same routine in sessions s1 (alpha, 11-07), s2 (beta, 11-07) and s3 (alpha, 11-08).
fn three_sessions(root: &Path, tag: &str, calls: &dyn Fn() -> Vec<(&'static str, Value)>) {
    for (id, project, day) in [
        ("s1", "alpha", "2026-11-07"),
        ("s2", "beta", "2026-11-07"),
        ("s3", "alpha", "2026-11-08"),
    ] {
        session(
            root,
            project,
            &format!("{id}{tag}"),
            day,
            &[("해줘", calls())],
        );
    }
}

/// consolidate once, then every workflow observation as (text, status).
fn detect(t: &Tmp) -> Vec<(String, String)> {
    consolidate::run(&cfg(t), &NoModel).unwrap().unwrap();
    let con = connect(&t.path("state")).unwrap();
    let mut stmt = con
        .prepare(
            "SELECT text, status FROM observations WHERE kind = 'workflow' ORDER BY created, text",
        )
        .unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn detect_makes_one_candidate_for_three_sessions_on_two_days() {
    let t = Tmp::new();
    three_sessions(&t.path("projects"), "", &release);
    retain_days(&t, "2026-11-09", 5);
    let got = detect(&t);
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(
        got[0].0.ends_with(RELEASE) && got[0].0.contains("3개 세션·2일·2개 프로젝트"),
        "{got:?}"
    );
    assert_eq!(got[0].1, "active");
    let con = connect(&t.path("state")).unwrap();
    let facts: i64 = con
        .query_row("SELECT COUNT(*) FROM facts", [], |r| r.get(0))
        .unwrap();
    assert_eq!(facts, 0, "a routine is no fact for the lesson model");
}

#[test]
fn detect_skips_two_sessions_one_day_a_skill_turn_or_a_skill_that_spells_it_out() {
    // two sessions on two days
    let t = Tmp::new();
    let root = t.path("projects");
    session(&root, "alpha", "s1", "2026-11-07", &[("해줘", release())]);
    session(&root, "alpha", "s2", "2026-11-08", &[("해줘", release())]);
    retain_days(&t, "2026-11-09", 5);
    assert_eq!(detect(&t), vec![]);

    // three sessions on one day
    let t = Tmp::new();
    let root = t.path("projects");
    for id in ["s1", "s2", "s3"] {
        session(&root, "alpha", id, "2026-11-07", &[("해줘", release())]);
    }
    retain_days(&t, "2026-11-09", 5);
    assert_eq!(detect(&t), vec![]);

    // a slash command's turn ran the same routine: a skill covers it
    let t = Tmp::new();
    let root = t.path("projects");
    three_sessions(&root, "", &release);
    session(
        &root,
        "alpha",
        "s4",
        "2026-11-08",
        &[("<command-name>/ship</command-name>", release())],
    );
    retain_days(&t, "2026-11-09", 5);
    assert_eq!(detect(&t), vec![]);

    // an installed SKILL.md names every step
    let t = Tmp::new();
    three_sessions(&t.path("projects"), "", &release);
    let skill = t.path("home/.claude/skills/ship");
    fs::create_dir_all(&skill).unwrap();
    fs::write(
        skill.join("SKILL.md"),
        "1. `git worktree add`\n2. `cargo test`\n3. `gh pr create --fill`\n",
    )
    .unwrap();
    retain_days(&t, "2026-11-09", 5);
    assert_eq!(detect(&t), vec![]);
}

#[test]
fn detect_is_idempotent_capped_per_run_and_skips_overlaps() {
    let t = Tmp::new();
    let root = t.path("projects");
    for n in 1..=5 {
        three_sessions(&root, &format!("-r{n}"), &|| routine(n, n == 1));
    }
    retain_days(&t, "2026-11-09", 5);
    // one new candidate a run until the five routines are in, then none
    let mut all = Vec::new();
    for n in 1..=5 {
        all = detect(&t);
        assert_eq!(all.len(), n, "{all:?}");
    }
    assert_eq!(detect(&t), all, "a sixth run adds nothing");
    let second = all;
    // tool1's four steps make two overlapping windows: one candidate
    let tool1: Vec<_> = second
        .iter()
        .filter(|(text, _)| text.contains("tool1.sh "))
        .collect();
    assert_eq!(tool1.len(), 1, "{second:?}");
}

#[test]
fn route_sends_a_candidate_to_the_no_merge_issue_path_only() {
    let t = Tmp::new();
    three_sessions(&t.path("projects"), "", &release);
    retain_days(&t, "2026-11-09", 5);
    assert_eq!(detect(&t).len(), 1);
    let issue = t.path("issue.sh");
    let argv = t.path("argv");
    fs::write(
        &issue,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" >> '{}'\necho 'created #7'\n",
            argv.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&issue, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let con = connect(&t.path("state")).unwrap();
    let lines = act_all(&cfg(&t), &con).unwrap();
    assert!(
        lines.len() == 1 && lines[0].starts_with("promoted "),
        "{lines:?}"
    );
    let sent = fs::read_to_string(&argv).unwrap();
    let args: Vec<&str> = sent.lines().collect();
    assert_eq!(args[0], "capture");
    assert!(args.contains(&"--no-merge"), "{sent}");
    assert!(args.last().unwrap().contains(RELEASE), "{sent}");
    assert_eq!(detect(&t)[0].1, "promoted");
    // promoted once: a second judge run sends nothing
    assert!(act_all(&cfg(&t), &con).unwrap().is_empty());
    assert_eq!(fs::read_to_string(&argv).unwrap(), sent);
    // never a lesson: the recall hook does not see it
    let recall = fs::read_to_string(t.path("state/recall.json")).unwrap();
    assert!(!recall.contains("gh pr create"), "{recall}");
}
