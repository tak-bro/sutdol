//! Memory layer: land a project lesson winner in that project's Claude Code auto-memory `MEMORY.md`.
//!
//! The target is resolved by reverse-matching the `project:<name>` scope against the directories under
//! `CLAUDE_PROJECTS_DIR`; anything unknown, ambiguous or reached through a symlink is refused, and nothing is
//! written outside `<project dir>/memory`.

use crate::act::{
    Obs, add_learned, changed_paths, close_worktree, fetch_base, gh, git, is_protected,
    open_worktree, run_ci, why,
};
use crate::config::Config;
use crate::consolidate::{sanitize, set_status};
use crate::pystr::{self, strip};
use crate::scopes::scope;
use crate::source::claude_code::project_name;
use rusqlite::{Connection, OptionalExtension};
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Claude Code reads only the first 200 lines of MEMORY.md.
const MAX_LINES: usize = 200;

static TMP_SEQ: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Copy)]
enum Kind {
    Dir,
    File,
}

/// True for a non-link of the wanted kind (lstat: a symlink never counts).
fn is_real(p: &Path, kind: Kind) -> Result<bool, String> {
    let m = p
        .symlink_metadata()
        .map_err(|e| format!("{}: {e}", p.display()))?;
    Ok(match kind {
        Kind::Dir => m.is_dir(),
        Kind::File => m.is_file(),
    })
}

/// `project:<name>` -> `<projects dir>/<dir>/memory/MEMORY.md`, Err when no dir, several dirs or a link is in the way.
pub fn project_memory(cfg: &Config, scope_name: &str) -> Result<PathBuf, String> {
    let entries = fs::read_dir(&cfg.projects_dir)
        .map_err(|e| format!("projects dir {}: {e}", cfg.projects_dir.display()))?;
    let mut hits: Vec<PathBuf> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if scope("project", Some(&project_name(name))).as_deref() == Some(scope_name) {
            hits.push(entry.path());
        }
    }
    let dir = match hits.as_slice() {
        [] => return Err(format!("no project dir for {scope_name}")),
        [one] => one,
        many => {
            return Err(format!(
                "ambiguous project {scope_name}: {} dirs",
                many.len()
            ));
        }
    };
    if !is_real(dir, Kind::Dir)? {
        return Err(format!(
            "project dir is not a real directory: {}",
            dir.display()
        ));
    }
    let memory = dir.join("memory");
    if memory.symlink_metadata().is_ok() && !is_real(&memory, Kind::Dir)? {
        return Err(format!(
            "memory is not a real directory: {}",
            memory.display()
        ));
    }
    let file = memory.join("MEMORY.md");
    if file.symlink_metadata().is_ok() && !is_real(&file, Kind::File)? {
        return Err(format!(
            "MEMORY.md is not a regular file: {}",
            file.display()
        ));
    }
    Ok(file)
}

/// Adds the observation as one `## Learned` line in the project's MEMORY.md -> (ok, detail), like `promote_skill`.
pub(crate) fn land_project(cfg: &Config, obs: &Obs) -> (bool, String) {
    land(cfg, obs).map_or_else(|e| (false, e), |path| (true, format!("memory {path}")))
}

/// learn.db may hold rows an older, weaker sanitizer let through: nothing lands that sanitize would change or refuse.
fn check_text(obs: &Obs) -> Result<(), String> {
    if sanitize(&obs.text) == obs.text && !obs.text.is_empty() {
        Ok(())
    } else {
        Err("lesson text fails sanitize".into())
    }
}

/// `text` as a Markdown code block whose fence is longer than any backtick run inside it (no @mention, #N or link
/// is live in a PR body, and nothing breaks out of the block).
fn fenced(text: &str) -> String {
    let (mut run, mut longest) = (0, 0);
    for c in text.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let fence = "`".repeat((longest + 1).max(3));
    format!("{fence}\n{text}\n{fence}")
}

fn land(cfg: &Config, obs: &Obs) -> Result<String, String> {
    check_text(obs)?;
    let file = project_memory(cfg, &obs.scope)?;
    let shown = file.display().to_string();
    let memory = file.parent().ok_or("MEMORY.md has no parent")?;
    if memory.symlink_metadata().is_err() {
        // create_dir, not create_dir_all: project_memory already checked the project dir is a real one
        fs::create_dir(memory).map_err(|e| format!("{}: {e}", memory.display()))?;
    }
    let mode = fs::symlink_metadata(&file).ok().map(|m| m.permissions());
    let old = match fs::read_to_string(&file) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{shown}: {e}")),
    };
    // already there: success, nothing to write
    let Some((offset, block)) = add_learned(&old, &obs.text, &obs.id) else {
        return Ok(shown);
    };
    let new = format!("{}{block}{}", &old[..offset], &old[offset..]);
    let lines = new.lines().count();
    if lines > MAX_LINES {
        return Err(format!("memory index over {MAX_LINES} lines ({lines})"));
    }
    write_new(memory, &file, &new, mode).map_err(|e| format!("{shown}: {e}"))?;
    Ok(shown)
}

/// Writes `body` to a fresh `create_new` file in `dir` (so a pre-planted link is never followed), then renames it
/// onto `target`.
fn write_new(
    dir: &Path,
    target: &Path,
    body: &str,
    mode: Option<fs::Permissions>,
) -> std::io::Result<()> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!(
        ".MEMORY.md.{}.{nanos}.{seq}.tmp",
        std::process::id()
    ));
    let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
    let done = f
        .write_all(body.as_bytes())
        .and_then(|()| mode.map_or(Ok(()), |m| f.set_permissions(m)))
        .and_then(|()| f.sync_all())
        .and_then(|()| fs::rename(&tmp, target));
    if done.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    done
}

const GLOBAL_TARGET: &str = "claude/rules/learned.md";

/// Opens a draft PR adding the observation to the protected global rules file -> (ok, detail = PR url). A human merges
/// it: `gh pr merge` is never called. An open PR on the observation's branch is reused (no push, no second PR).
pub(crate) fn propose_global(cfg: &Config, con: &Connection, obs: &Obs) -> (bool, String) {
    propose(cfg, con, obs).map_or_else(|e| (false, e), |url| (true, url))
}

fn propose(cfg: &Config, con: &Connection, obs: &Obs) -> Result<String, String> {
    check_text(obs)?;
    let root = &cfg.improve_repo;
    let rules = root.join("claude/rules");
    if !rules.symlink_metadata().is_ok_and(|m| m.is_dir()) || !is_protected(root, GLOBAL_TARGET) {
        return Err(format!(
            "global rules target missing or not protected in {}",
            root.display()
        ));
    }
    fetch_base(cfg)?;
    let name = format!("learn-memory-{}", obs.id);
    let branch = format!("self-improve/{name}");
    let list = [
        "pr", "list", "--head", &branch, "--state", "open", "--json", "url", "-q", ".[].url",
    ];
    let r = gh(cfg, &list, root);
    if r.code != 0 {
        return Err(format!("pr list: {}", why(&r, 200)));
    }
    if let Some(url) = strip(&r.out).lines().next().filter(|u| !u.is_empty()) {
        return Ok(url.to_string());
    }
    let (wt, branch) = open_worktree(cfg, &name).map_err(|e| format!("git: {e}"))?;
    let result = draft_pr(cfg, con, obs, &wt, &branch);
    close_worktree(cfg, &wt, &branch);
    result
}

fn draft_pr(
    cfg: &Config,
    con: &Connection,
    obs: &Obs,
    wt: &Path,
    branch: &str,
) -> Result<String, String> {
    let subject = format!("docs(learn): propose {} for {GLOBAL_TARGET}", obs.id);
    let body = format!(
        "learn: observation {} (scope {}) recurred less in treated sessions than in holdout ones.\n\n{}\n\n{}\n\n\
         {GLOBAL_TARGET} is a protected path: this draft PR needs a human merge. Only its '## Learned' section changes.",
        obs.id,
        obs.scope,
        fenced(&obs.text),
        verdict_line(con, &obs.id)
    );
    if is_protected_worktree_missing(wt) {
        return Err("claude/rules/ missing on the base".into());
    }
    let path = wt.join(GLOBAL_TARGET);
    let shown = path.to_string_lossy();
    let old = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(pystr::os_error(&e, &shown)),
    };
    if path
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_symlink())
    {
        return Err(format!("{GLOBAL_TARGET} is a symlink"));
    }
    let Some((offset, block)) = add_learned(&old, &obs.text, &obs.id) else {
        return Err(format!("already in {GLOBAL_TARGET} on the base"));
    };
    let new = format!("{}{block}{}", &old[..offset], &old[offset..]);
    fs::write(&path, new).map_err(|e| pystr::os_error(&e, &shown))?;
    git(cfg, &["add", "--", GLOBAL_TARGET], Some(wt), true)?;
    if changed_paths(cfg, wt)? != HashSet::from([GLOBAL_TARGET.to_string()]) {
        return Err(format!("diff is not exactly {GLOBAL_TARGET}"));
    }
    git(
        cfg,
        &["commit", "-q", "-m", &subject, "-m", &body],
        Some(wt),
        true,
    )?;
    let (status, line) = run_ci(cfg, wt);
    if status != "ok" {
        return Err(format!("{status}: {line}"));
    }
    let delete = || {
        git(
            cfg,
            &["push", "-q", "origin", "--delete", branch],
            Some(wt),
            false,
        )
    };
    // a leftover remote branch of an earlier crashed run (no open PR): replace it
    delete()?;
    git(cfg, &["push", "-q", "origin", branch], Some(wt), true)?;
    let to = cfg
        .improve_base
        .split_once('/')
        .map_or(cfg.improve_base.as_str(), |(_, b)| b);
    let create = [
        "pr", "create", "--draft", "--base", to, "--head", branch, "--title", &subject, "--body",
        &body,
    ];
    let r = gh(cfg, &create, wt);
    let url = strip(&r.out).rsplit('\n').next().unwrap_or("").to_string();
    if r.code != 0 || !url.starts_with("https://github.com/") {
        let _ = delete();
        return Err(format!("pr create: {}", why(&r, 200)));
    }
    Ok(url)
}

fn is_protected_worktree_missing(wt: &Path) -> bool {
    !wt.join("claude/rules")
        .symlink_metadata()
        .is_ok_and(|m| m.is_dir())
}

/// The latest holdout verdict of the observation as one body line.
fn verdict_line(con: &Connection, obs_id: &str) -> String {
    let row = con.query_row(
        "SELECT n_t, k_t, n_h, k_h, p_win, p_loss, verdict FROM verdicts WHERE obs = ? ORDER BY rowid DESC LIMIT 1",
        [obs_id],
        |r| {
            Ok(format!(
                "Latest holdout verdict: {} (treated {}/{}, holdout {}/{}, p_win {}, p_loss {}).",
                r.get::<_, Option<String>>(6)?.unwrap_or_default(),
                r.get::<_, Option<i64>>(1)?.unwrap_or(0),
                r.get::<_, Option<i64>>(0)?.unwrap_or(0),
                r.get::<_, Option<i64>>(3)?.unwrap_or(0),
                r.get::<_, Option<i64>>(2)?.unwrap_or(0),
                r.get::<_, Option<f64>>(4)?.map_or("-".into(), |p| format!("{p:.3}")),
                r.get::<_, Option<f64>>(5)?.map_or("-".into(), |p| format!("{p:.3}")),
            ))
        },
    );
    row.unwrap_or_else(|_| "No holdout verdict row recorded.".into())
}

/// Settles every `proposed` observation by its PR -> decision lines. Merged -> promoted, closed -> declined, open or
/// unreadable -> unchanged (a gh failure only costs one stderr line; the next run asks again).
pub fn follow_proposed(cfg: &Config, con: &Connection) -> Vec<String> {
    if !cfg.memory {
        return Vec::new();
    }
    let ids: Vec<String> = match proposed_ids(con) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("self-improve: follow failed: {e}");
            return Vec::new();
        }
    };
    let mut decided = Vec::new();
    for id in ids {
        match follow_one(cfg, con, &id) {
            Ok(Some(line)) => decided.push(line),
            Ok(None) => {}
            Err(e) => eprintln!("self-improve: follow {id} failed: {e}"),
        }
    }
    decided
}

fn proposed_ids(con: &Connection) -> rusqlite::Result<Vec<String>> {
    con.prepare("SELECT id FROM observations WHERE status = 'proposed' ORDER BY id")?
        .query_map([], |r| r.get(0))?
        .collect()
}

fn follow_one(cfg: &Config, con: &Connection, id: &str) -> Result<Option<String>, String> {
    let db = |e: rusqlite::Error| e.to_string();
    let reason: Option<String> = con
        .query_row(
            "SELECT reason FROM history WHERE obs = ? AND status = 'proposed' AND reason LIKE 'proposed %' \
             ORDER BY rowid DESC LIMIT 1",
            [id],
            |r| r.get(0),
        )
        .optional()
        .map_err(db)?;
    let url = reason
        .as_deref()
        .and_then(|r| r.strip_prefix("proposed "))
        .map(|u| strip(u).to_string())
        .filter(|u| !u.is_empty());
    let Some(url) = url else {
        // proposed without its PR url: let act propose it again
        set_status(con, id, "winner", "proposed without url, back to winner").map_err(db)?;
        return Ok(Some(format!("winner {id} (proposed without url)")));
    };
    let view = ["pr", "view", &url, "--json", "state", "-q", ".state"];
    let r = gh(cfg, &view, &cfg.improve_repo);
    if r.code != 0 {
        return Err(why(&r, 200));
    }
    let (status, word) = match strip(&r.out) {
        "MERGED" => ("promoted", "promoted"),
        "CLOSED" => ("declined", "declined"),
        "OPEN" => return Ok(None),
        other => return Err(format!("unexpected PR state {other:?}")),
    };
    set_status(con, id, status, &format!("{word} {url}")).map_err(db)?;
    Ok(Some(format!("{word} {id} {url}")))
}

#[cfg(test)]
mod tests {
    use super::fenced;

    #[test]
    fn fence_outgrows_any_backtick_run() {
        assert_eq!(fenced("a"), "```\na\n```");
        assert_eq!(fenced("a ``` b"), "````\na ``` b\n````");
        assert_eq!(fenced("`x`"), "```\n`x`\n```");
    }
}
