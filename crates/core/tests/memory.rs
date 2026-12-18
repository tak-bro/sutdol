//! Memory layer, slice 01: a project lesson winner lands in that project's MEMORY.md (`project_*`), and unsafe or
//! unknown targets write nothing (`refuse_*`). No network, no real gh/git: every external command is `true`.

use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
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
