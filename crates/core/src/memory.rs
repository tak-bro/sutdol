//! Memory layer: land a project lesson winner in that project's Claude Code auto-memory `MEMORY.md`.
//!
//! The target is resolved by reverse-matching the `project:<name>` scope against the directories under
//! `CLAUDE_PROJECTS_DIR`; anything unknown, ambiguous or reached through a symlink is refused, and nothing is
//! written outside `<project dir>/memory`.

use crate::act::{Obs, add_learned};
use crate::config::Config;
use crate::scopes::scope;
use crate::source::claude_code::project_name;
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

fn land(cfg: &Config, obs: &Obs) -> Result<String, String> {
    let file = project_memory(cfg, &obs.scope)?;
    let shown = file.display().to_string();
    let memory = file.parent().ok_or("MEMORY.md has no parent")?;
    if memory.symlink_metadata().is_err() {
        // create_dir, not create_dir_all: project_memory already checked the project dir is a real one
        fs::create_dir(memory).map_err(|e| format!("{}: {e}", memory.display()))?;
    }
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
    write_new(memory, &file, &new).map_err(|e| format!("{shown}: {e}"))?;
    Ok(shown)
}

/// Writes `body` to a fresh `create_new` file in `dir` (so a pre-planted link is never followed), then renames it
/// onto `target`.
fn write_new(dir: &Path, target: &Path, body: &str) -> std::io::Result<()> {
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
        .and_then(|()| f.sync_all())
        .and_then(|()| fs::rename(&tmp, target));
    if done.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    done
}
