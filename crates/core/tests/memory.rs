//! Memory layer, slice 01: a project lesson winner lands in that project's MEMORY.md (`project_*`), and unsafe or
//! unknown targets write nothing (`refuse_*`). No network, no real gh/git: every external command is `true`.

use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use sutdol_core::act::act_all;
use sutdol_core::config::Config;
use sutdol_core::store::connect;

static N: AtomicU32 = AtomicU32::new(0);

struct Tmp(PathBuf);
impl Tmp {
    fn new() -> Tmp {
        let n = N.fetch_add(1, Ordering::SeqCst);
        let p = std::env::temp_dir().join(format!("sutdol-memory-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        Tmp(p)
    }
    fn dir(&self, rel: &str) -> PathBuf {
        let p = self.0.join(rel);
        fs::create_dir_all(&p).unwrap();
        p
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const ID: &str = "obs-p-1";
const TEXT: &str = "alpha 는 테스트를 먼저 돌린다";

struct Fx {
    t: Tmp,
    state: PathBuf,
    projects: PathBuf,
}

impl Fx {
    fn new() -> Fx {
        let t = Tmp::new();
        let state = t.dir("state");
        let projects = t.dir("projects");
        let fx = Fx { t, state, projects };
        fx.seed(ID, "project:alpha", "lesson", "winner");
        fx
    }

    fn seed(&self, id: &str, scope: &str, kind: &str, status: &str) {
        let con = connect(&self.state).unwrap();
        con.execute(
            "INSERT INTO observations (id, scope, text, kind, status, created, updated) VALUES (?, ?, ?, ?, ?, 'x', 'x')",
            rusqlite::params![id, scope, TEXT, kind, status],
        )
        .unwrap();
    }

    fn cfg(&self, memory: &str) -> Config {
        let m: HashMap<&str, String> = HashMap::from([
            ("HOME", self.t.0.join("home").to_string_lossy().into_owned()),
            ("LEARN_STATE_DIR", self.state.to_string_lossy().into_owned()),
            (
                "CLAUDE_PROJECTS_DIR",
                self.projects.to_string_lossy().into_owned(),
            ),
            (
                "IMPROVE_REPO",
                self.t.0.join("repo").to_string_lossy().into_owned(),
            ),
            ("GH_CMD", "true".into()),
            ("CI_CMD", "true".into()),
            ("NOTIFY_CMD", "true".into()),
            ("SUTDOL_MEMORY", memory.into()),
        ]);
        Config::from_lookup(|k| m.get(k).cloned())
    }

    fn run(&self, memory: &str) -> Vec<String> {
        let con = connect(&self.state).unwrap();
        act_all(&self.cfg(memory), &con).unwrap()
    }

    fn status(&self, id: &str) -> String {
        let con = connect(&self.state).unwrap();
        con.query_row("SELECT status FROM observations WHERE id = ?", [id], |r| {
            r.get(0)
        })
        .unwrap()
    }

    fn failed(&self, id: &str) -> Vec<String> {
        let con = connect(&self.state).unwrap();
        let mut st = con
            .prepare("SELECT reason FROM history WHERE obs = ? AND reason LIKE 'promote-failed%' ORDER BY rowid")
            .unwrap();
        st.query_map([id], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    fn pdir(&self, name: &str) -> PathBuf {
        let p = self.projects.join(name);
        fs::create_dir_all(&p).unwrap();
        p
    }
}

fn learned_lines(body: &str) -> Vec<&str> {
    body.lines().filter(|l| l.contains("<!-- obs:")).collect()
}

fn want_line() -> String {
    format!("- {TEXT} <!-- obs:{ID} -->")
}

#[test]
fn project_winner_lands_one_line_and_is_idempotent() {
    let fx = Fx::new();
    let dir = fx.pdir("-Users-x-workspace-alpha");
    let mem = dir.join("memory/MEMORY.md");
    assert!(!dir.join("memory").exists());

    let decided = fx.run("1");
    assert!(
        decided
            .iter()
            .any(|d| d.starts_with("promoted obs-p-1 memory ")),
        "{decided:?}"
    );
    let body = fs::read_to_string(&mem).expect("MEMORY.md written");
    assert_eq!(learned_lines(&body), [want_line()]);
    let head = body
        .lines()
        .position(|l| l == "## Learned")
        .expect("## Learned heading");
    assert!(body.lines().position(|l| l == want_line()).unwrap() > head);
    assert_eq!(fx.status(ID), "promoted");

    // a second run: the winner is gone, and a re-landing of the same id would add nothing
    fx.run("1");
    assert_eq!(fs::read_to_string(&mem).unwrap(), body);
    let con = connect(&fx.state).unwrap();
    con.execute(
        "UPDATE observations SET status = 'winner' WHERE id = ?",
        [ID],
    )
    .unwrap();
    drop(con);
    fx.run("1");
    assert_eq!(
        fs::read_to_string(&mem).unwrap(),
        body,
        "rerun must not add a second line"
    );
    assert_eq!(fx.status(ID), "promoted");
}

#[test]
fn project_existing_memory_keeps_its_content() {
    let fx = Fx::new();
    let dir = fx.pdir("-Users-x-workspace-alpha");
    fs::create_dir(dir.join("memory")).unwrap();
    let old = "# Memory\n\n- [user](user.md) - who I am\n\n## Learned\n\n- an older one <!-- obs:old -->\n\n## Other\n\n- keep\n";
    fs::write(dir.join("memory/MEMORY.md"), old).unwrap();

    fx.run("1");
    let body = fs::read_to_string(dir.join("memory/MEMORY.md")).unwrap();
    for l in old.lines() {
        assert!(body.lines().any(|b| b == l), "lost line {l:?}");
    }
    assert_eq!(learned_lines(&body).len(), 2);
    let new = body.lines().position(|l| l == want_line()).unwrap();
    let other = body.lines().position(|l| l == "## Other").unwrap();
    assert!(new < other, "line belongs inside ## Learned");
    assert_eq!(fx.status(ID), "promoted");
    // nothing but MEMORY.md in the memory dir (temp file renamed away)
    let names: Vec<_> = fs::read_dir(dir.join("memory"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, ["MEMORY.md"]);
}

fn assert_refused(fx: &Fx, why: &str) {
    assert_eq!(fx.status(ID), "winner", "{why}");
    let f = fx.failed(ID);
    assert!(!f.is_empty(), "{why}: no promote-failed row");
}

#[test]
fn refuse_no_matching_dir() {
    let fx = Fx::new();
    fx.pdir("-Users-x-workspace-beta");
    let outside = fx.t.dir("outside");
    fx.run("1");
    assert_refused(&fx, "no dir");
    assert!(
        fx.failed(ID)[0].contains("no project dir for project:alpha"),
        "{:?}",
        fx.failed(ID)
    );
    assert_eq!(fs::read_dir(outside).unwrap().count(), 0);
    assert!(!fx.projects.join("-Users-x-workspace-beta/memory").exists());
}

#[test]
fn refuse_two_matching_dirs() {
    let fx = Fx::new();
    let a = fx.pdir("-Users-x-workspace-alpha");
    let b = fx.pdir("-Users-y-alpha");
    fx.run("1");
    assert_refused(&fx, "ambiguous");
    assert!(
        fx.failed(ID)[0].contains("ambiguous project project:alpha: 2 dirs"),
        "{:?}",
        fx.failed(ID)
    );
    assert!(!a.join("memory").exists() && !b.join("memory").exists());
}

#[test]
fn refuse_symlinked_project_dir() {
    let fx = Fx::new();
    let real = fx.t.dir("elsewhere");
    symlink(&real, fx.projects.join("-Users-x-workspace-alpha")).unwrap();
    fx.run("1");
    assert_refused(&fx, "symlinked project dir");
    assert!(!real.join("memory").exists());
}

#[test]
fn refuse_symlinked_memory_dir() {
    let fx = Fx::new();
    let dir = fx.pdir("-Users-x-workspace-alpha");
    let outside = fx.t.dir("outside");
    symlink(&outside, dir.join("memory")).unwrap();
    fx.run("1");
    assert_refused(&fx, "symlinked memory dir");
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
}

#[test]
fn refuse_symlinked_memory_file() {
    let fx = Fx::new();
    let dir = fx.pdir("-Users-x-workspace-alpha");
    fs::create_dir(dir.join("memory")).unwrap();
    let victim = fx.t.0.join("victim.md");
    fs::write(&victim, "secret\n").unwrap();
    symlink(&victim, dir.join("memory/MEMORY.md")).unwrap();
    fx.run("1");
    assert_refused(&fx, "symlinked MEMORY.md");
    assert_eq!(fs::read_to_string(&victim).unwrap(), "secret\n");
}

#[test]
fn refuse_memory_path_not_a_regular_file() {
    let fx = Fx::new();
    let dir = fx.pdir("-Users-x-workspace-alpha");
    fs::create_dir_all(dir.join("memory/MEMORY.md")).unwrap();
    fx.run("1");
    assert_refused(&fx, "MEMORY.md is a dir");
}

#[test]
fn refuse_preplanted_temp_symlink_is_not_followed() {
    let fx = Fx::new();
    let dir = fx.pdir("-Users-x-workspace-alpha");
    let mem = dir.join("memory");
    fs::create_dir(&mem).unwrap();
    let victim = fx.t.0.join("victim.md");
    fs::write(&victim, "secret\n").unwrap();
    for name in [
        ".MEMORY.md.tmp",
        "MEMORY.md.tmp",
        ".MEMORY.md.1.tmp",
        "MEMORY.tmp",
    ] {
        symlink(&victim, mem.join(name)).unwrap();
    }
    fx.run("1");
    assert_eq!(
        fs::read_to_string(&victim).unwrap(),
        "secret\n",
        "write followed a planted link"
    );
    // the write itself goes through a fresh file, so it still lands
    let body = fs::read_to_string(mem.join("MEMORY.md")).unwrap();
    assert_eq!(learned_lines(&body), [want_line()]);
}

#[test]
fn refuse_over_200_lines_writes_nothing() {
    let fx = Fx::new();
    let dir = fx.pdir("-Users-x-workspace-alpha");
    fs::create_dir(dir.join("memory")).unwrap();
    let old: String = (0..199).map(|i| format!("line {i}\n")).collect();
    fs::write(dir.join("memory/MEMORY.md"), &old).unwrap();
    fx.run("1");
    assert_refused(&fx, "over 200");
    assert!(
        fx.failed(ID)[0].contains("memory index over 200 lines"),
        "{:?}",
        fx.failed(ID)
    );
    assert_eq!(
        fs::read_to_string(dir.join("memory/MEMORY.md")).unwrap(),
        old
    );
    assert_eq!(fs::read_dir(dir.join("memory")).unwrap().count(), 1);
}

#[test]
fn refuse_when_memory_is_off() {
    let fx = Fx::new();
    let dir = fx.pdir("-Users-x-workspace-alpha");
    fx.run("0");
    assert_eq!(fx.status(ID), "winner");
    assert!(fx.failed(ID).is_empty(), "off must not even try");
    assert!(!dir.join("memory").exists());
}

// ---- slice 02: global lessons -> a draft PR on claude/rules/learned.md ----

use std::process::Command;

fn sh(dir: &Path, args: &[&str]) {
    let o = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
}

const URL: &str = "https://github.com/o/r/pull/1";

struct Gx {
    fx: Fx,
    repo: PathBuf,
    bare: PathBuf,
    log: PathBuf,
}

impl Gx {
    /// A bare origin plus a clone whose main has claude/rules/ and (when `protected`) a team-protected listing it.
    fn new(rules: bool, protected: bool) -> Gx {
        let fx = Fx::new();
        let bare = fx.t.0.join("bare.git");
        let repo = fx.t.0.join("repo");
        sh(
            &fx.t.0,
            &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()],
        );
        fs::create_dir_all(&repo).unwrap();
        sh(&repo, &["init", "-q", "-b", "main"]);
        sh(&repo, &["config", "user.name", "t"]);
        sh(&repo, &["config", "user.email", "t@example.com"]);
        sh(&repo, &["config", "commit.gpgsign", "false"]);
        fs::write(repo.join("README.md"), "x\n").unwrap();
        if rules {
            fs::create_dir_all(repo.join("claude/rules")).unwrap();
            fs::write(repo.join("claude/rules/keep.md"), "# keep\n").unwrap();
        }
        if protected {
            fs::create_dir_all(repo.join(".claude")).unwrap();
            fs::write(repo.join(".claude/team-protected"), "claude/rules/\n").unwrap();
        }
        sh(&repo, &["add", "-A"]);
        sh(&repo, &["commit", "-q", "-m", "init"]);
        sh(&repo, &["remote", "add", "origin", bare.to_str().unwrap()]);
        sh(&repo, &["push", "-q", "origin", "main"]);
        let log = fx.t.0.join("gh.log");
        fx.seed("obs-g-1", "bash:gh", "lesson", "winner");
        Gx {
            fx,
            repo,
            bare,
            log,
        }
    }

    /// gh stub: logs argv; `pr list` answers $LIST, `pr create` fails when $CREATE_FAIL else prints the url.
    fn stub(&self, list: &str, create_fail: bool) -> PathBuf {
        let p = self.fx.t.0.join("gh.sh");
        let body = format!(
            "#!/bin/sh\necho \"$*\" >>'{}'\ncase \"$1 $2\" in\n  'pr list') echo '{list}' | sed '/^$/d' ;;\n  'pr create') {} ;;\nesac\nexit 0\n",
            self.log.display(),
            if create_fail {
                "echo boom >&2; exit 1".to_string()
            } else {
                format!("echo '{URL}'")
            }
        );
        fs::write(&p, body).unwrap();
        let mut perm = fs::metadata(&p).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut perm, 0o755);
        fs::set_permissions(&p, perm).unwrap();
        p
    }

    fn run(&self, memory: &str, gh: &Path) -> Vec<String> {
        let mut c = self.fx.cfg(memory);
        c.improve_repo = self.repo.clone();
        c.gh_cmd = gh.to_string_lossy().into_owned();
        let con = connect(&self.fx.state).unwrap();
        act_all(&c, &con).unwrap()
    }

    fn gh_log(&self) -> String {
        fs::read_to_string(&self.log).unwrap_or_default()
    }

    fn remote_branches(&self) -> String {
        let o = Command::new("git")
            .args(["branch", "--list"])
            .current_dir(&self.bare)
            .output()
            .unwrap();
        String::from_utf8_lossy(&o.stdout).into_owned()
    }
}

#[test]
fn global_winner_opens_a_draft_pr_and_is_proposed() {
    let g = Gx::new(true, true);
    let stub = g.stub("", false);
    let decided = g.run("1", &stub);
    assert!(
        decided.iter().any(|d| d.starts_with("proposed obs-g-1 ")),
        "{decided:?}"
    );
    assert_eq!(g.fx.status("obs-g-1"), "proposed");
    let con = connect(&g.fx.state).unwrap();
    let n: i64 = con
        .query_row(
            "SELECT COUNT(*) FROM history WHERE obs = 'obs-g-1' AND status = 'proposed' AND reason = ?",
            [format!("proposed {URL}")],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 1);
    let log = g.gh_log();
    let create = log
        .lines()
        .find(|l| l.starts_with("pr create"))
        .expect("pr create");
    assert!(create.contains("--draft"), "{create}");
    // the lesson sits in a code fence, so an @name or #N in it stays inert
    assert!(log.contains(&format!("```\n{TEXT}\n```")), "{log}");
    assert!(!log.contains("pr merge"), "{log}");
    let branch = g.remote_branches();
    assert!(
        branch.contains("self-improve/learn-memory-obs-g-1"),
        "{branch}"
    );
    let o = Command::new("git")
        .args([
            "show",
            "self-improve/learn-memory-obs-g-1:claude/rules/learned.md",
        ])
        .current_dir(&g.bare)
        .output()
        .unwrap();
    let file = String::from_utf8_lossy(&o.stdout);
    assert!(
        file.lines()
            .any(|l| l == format!("- {TEXT} <!-- obs:obs-g-1 -->")),
        "{file}"
    );
    // main is untouched: a human merges
    let o = Command::new("git")
        .args(["show", "main:claude/rules/learned.md"])
        .current_dir(&g.bare)
        .output()
        .unwrap();
    assert!(!o.status.success());
}

#[test]
fn global_rerun_with_an_open_pr_opens_no_second_one() {
    let g = Gx::new(true, true);
    let stub = g.stub(URL, false);
    g.run("1", &stub);
    assert_eq!(g.fx.status("obs-g-1"), "proposed");
    let log = g.gh_log();
    assert!(!log.contains("pr create"), "{log}");
    assert!(!log.contains("pr merge"), "{log}");
    assert!(
        !g.remote_branches().contains("learn-memory"),
        "no push when a PR is open"
    );
}

#[test]
fn global_repo_without_rules_dir_is_refused() {
    let g = Gx::new(false, true);
    let stub = g.stub("", false);
    g.run("1", &stub);
    assert_eq!(g.fx.status("obs-g-1"), "winner");
    assert!(
        g.fx.failed("obs-g-1")[0].contains("global rules target missing or not protected"),
        "{:?}",
        g.fx.failed("obs-g-1")
    );
    assert!(!g.gh_log().contains("pr create"));
}

#[test]
fn global_unprotected_rules_dir_is_refused() {
    let g = Gx::new(true, false);
    let stub = g.stub("", false);
    g.run("1", &stub);
    assert_eq!(g.fx.status("obs-g-1"), "winner");
    assert!(!g.fx.failed("obs-g-1").is_empty());
    assert!(!g.gh_log().contains("pr create"));
}

#[test]
fn global_pr_create_failure_is_promote_failed_and_cleans_the_branch() {
    let g = Gx::new(true, true);
    let stub = g.stub("", true);
    g.run("1", &stub);
    assert_eq!(g.fx.status("obs-g-1"), "winner");
    assert!(
        g.fx.failed("obs-g-1")[0].contains("pr create"),
        "{:?}",
        g.fx.failed("obs-g-1")
    );
    assert!(
        !g.remote_branches().contains("learn-memory"),
        "{}",
        g.remote_branches()
    );
    assert!(!g.gh_log().contains("pr merge"));
}

#[test]
fn global_off_switch_proposes_nothing() {
    let g = Gx::new(true, true);
    let stub = g.stub("", false);
    g.run("0", &stub);
    assert_eq!(g.fx.status("obs-g-1"), "winner");
    assert!(g.gh_log().is_empty());
    assert!(g.fx.failed("obs-g-1").is_empty());
}

// ---- slice 03: follow proposed PRs, recall while proposed ----

use sutdol_core::memory::follow_proposed;

impl Gx {
    /// gh stub for `pr view`: prints `state`, or fails when `state` is empty.
    fn view_stub(&self, state: &str) -> PathBuf {
        let p = self.fx.t.0.join("gh-view.sh");
        let body = format!(
            "#!/bin/sh\necho \"$*\" >>'{}'\ncase \"$1 $2\" in\n  'pr view') {} ;;\nesac\nexit 0\n",
            self.log.display(),
            if state.is_empty() {
                "echo 'no network' >&2; exit 1".to_string()
            } else {
                format!("echo '{state}'")
            }
        );
        fs::write(&p, body).unwrap();
        let mut perm = fs::metadata(&p).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut perm, 0o755);
        fs::set_permissions(&p, perm).unwrap();
        p
    }

    fn proposed(&self, url: Option<&str>) {
        let con = connect(&self.fx.state).unwrap();
        con.execute(
            "UPDATE observations SET status = 'proposed' WHERE id = 'obs-g-1'",
            [],
        )
        .unwrap();
        if let Some(u) = url {
            con.execute(
                "INSERT INTO history (obs, at, text, status, reason) VALUES ('obs-g-1', 'x', 't', 'proposed', ?)",
                [format!("proposed {u}")],
            )
            .unwrap();
        }
    }

    fn follow(&self, memory: &str, gh: &Path) -> Vec<String> {
        let mut c = self.fx.cfg(memory);
        c.improve_repo = self.repo.clone();
        c.gh_cmd = gh.to_string_lossy().into_owned();
        let con = connect(&self.fx.state).unwrap();
        follow_proposed(&c, &con)
    }
}

fn follow_case(state: &str, want: &str, noted: Option<&str>) {
    let g = Gx::new(true, true);
    g.proposed(Some(URL));
    let stub = g.view_stub(state);
    let decided = g.follow("1", &stub);
    assert_eq!(g.fx.status("obs-g-1"), want, "{decided:?}");
    assert_eq!(!decided.is_empty(), noted.is_some(), "{decided:?}");
    if let Some(reason) = noted {
        let con = connect(&g.fx.state).unwrap();
        let n: i64 = con
            .query_row(
                "SELECT COUNT(*) FROM history WHERE obs = 'obs-g-1' AND status = ? AND reason = ?",
                [want.to_string(), format!("{reason} {URL}")],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
    }
    assert!(!g.gh_log().contains("pr merge"));
}

#[test]
fn follow_merged_pr_is_promoted() {
    follow_case("MERGED", "promoted", Some("promoted"));
}

#[test]
fn follow_closed_pr_is_declined() {
    follow_case("CLOSED", "declined", Some("declined"));
}

#[test]
fn follow_open_pr_changes_nothing() {
    follow_case("OPEN", "proposed", None);
}

#[test]
fn follow_gh_failure_changes_nothing() {
    follow_case("", "proposed", None);
}

#[test]
fn follow_memory_off_does_nothing() {
    let g = Gx::new(true, true);
    g.proposed(Some(URL));
    let stub = g.view_stub("MERGED");
    g.follow("0", &stub);
    assert_eq!(g.fx.status("obs-g-1"), "proposed");
    assert!(g.gh_log().is_empty());
}

#[test]
fn follow_proposed_without_url_goes_back_to_winner() {
    let g = Gx::new(true, true);
    g.proposed(None);
    let stub = g.view_stub("MERGED");
    let decided = g.follow("1", &stub);
    assert_eq!(g.fx.status("obs-g-1"), "winner", "{decided:?}");
    assert!(g.gh_log().is_empty());
}

#[test]
fn follow_proposed_lesson_stays_in_recall_json() {
    let g = Gx::new(true, true);
    g.proposed(Some(URL));
    let con = connect(&g.fx.state).unwrap();
    con.execute(
        "INSERT INTO facts (id, event, scope, session, day, situation, action, outcome, lesson, quote, consolidated) \
         VALUES ('f1', 'none', 'bash:gh', 's1', '2026-11-06', 's', 'a', 'o', 'l', 'q', 1)",
        [],
    )
    .unwrap();
    con.execute(
        "INSERT INTO evidence (obs, fact) VALUES ('obs-g-1', 'f1')",
        [],
    )
    .unwrap();
    sutdol_core::recall::write_recall(&con, &g.fx.cfg("1")).unwrap();
    let doc = fs::read_to_string(g.fx.state.join("recall.json")).unwrap();
    assert!(doc.contains("obs-g-1") && doc.contains("bash:gh"), "{doc}");
}

// ---- security follow-ups ----

fn set_text(fx: &Fx, id: &str, text: &str) {
    let con = connect(&fx.state).unwrap();
    con.execute(
        "UPDATE observations SET text = ? WHERE id = ?",
        rusqlite::params![text, id],
    )
    .unwrap();
}

#[test]
fn refuse_unsanitized_text() {
    let fx = Fx::new();
    let dir = fx.pdir("-Users-x-workspace-alpha");
    set_text(&fx, ID, "alpha \u{202e}evil");
    fx.run("1");
    assert_refused(&fx, "bidi text");
    assert!(
        fx.failed(ID)[0].contains("lesson text fails sanitize"),
        "{:?}",
        fx.failed(ID)
    );
    assert!(!dir.join("memory").exists());
}

#[test]
fn global_unsanitized_text() {
    let g = Gx::new(true, true);
    set_text(&g.fx, "obs-g-1", "bash \u{202e}evil");
    let stub = g.stub("", false);
    g.run("1", &stub);
    assert_eq!(g.fx.status("obs-g-1"), "winner");
    assert!(g.fx.failed("obs-g-1")[0].contains("lesson text fails sanitize"));
    assert!(!g.gh_log().contains("pr create"));
    assert!(!g.remote_branches().contains("learn-memory"));
}

#[test]
fn project_keeps_file_mode() {
    use std::os::unix::fs::PermissionsExt;
    let fx = Fx::new();
    let dir = fx.pdir("-Users-x-workspace-alpha");
    fs::create_dir(dir.join("memory")).unwrap();
    let f = dir.join("memory/MEMORY.md");
    fs::write(&f, "# Memory\n").unwrap();
    fs::set_permissions(&f, fs::Permissions::from_mode(0o600)).unwrap();
    fx.run("1");
    assert_eq!(fx.status(ID), "promoted");
    assert_eq!(
        fs::metadata(&f).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[test]
fn project_new_file_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let fx = Fx::new();
    let dir = fx.pdir("-Users-x-workspace-alpha");
    fx.run("1");
    let mode = fs::metadata(dir.join("memory/MEMORY.md"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);
}

#[test]
fn project_status_counts_proposed_and_declined_only_when_present() {
    let fx = Fx::new();
    let before = sutdol_core::status::render(&fx.cfg("1")).unwrap();
    assert!(
        !before.contains("proposed") && !before.contains("declined"),
        "{before}"
    );
    fx.seed("obs-pr", "bash:gh", "lesson", "proposed");
    fx.seed("obs-dc", "bash:gh", "lesson", "declined");
    let after = sutdol_core::status::render(&fx.cfg("1")).unwrap();
    assert!(
        after.contains("proposed 1") && after.contains("declined 1"),
        "{after}"
    );
}
