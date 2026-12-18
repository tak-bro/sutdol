//! Ports learn.py `walk_days` file handling and self-improve.py `session_files`, `project_name`, `_OBSERVER_PROJECT`:
//! Claude Code keeps one `<projects>/<encoded cwd>/<session>.jsonl` per session.

use super::{Scan, Session, TranscriptSource};
use crate::clock::day_number;
use crate::pystr::{compile, found, sub_str};
use fancy_regex::Regex;
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::UNIX_EPOCH;

static PROJECT_PREFIX: LazyLock<Regex> =
    LazyLock::new(|| compile(r"^-Users-[^-]+-(?:workspace-)?", ""));
static OBSERVER: LazyLock<Regex> = LazyLock::new(|| compile(r"^-claude-mem-observer", ""));

/// `-Users-x-workspace-alpha` -> `alpha`: strip the home/workspace prefix Claude Code encodes into the dir name.
pub fn project_name(dirname: &str) -> String {
    let name = sub_str(&PROJECT_PREFIX, dirname, "");
    if name.is_empty() {
        dirname.to_string()
    } else {
        name
    }
}

pub struct ClaudeCode {
    root: PathBuf,
}

impl ClaudeCode {
    pub fn new(root: impl Into<PathBuf>) -> ClaudeCode {
        ClaudeCode { root: root.into() }
    }
}

fn err(msg: &str) {
    eprintln!("self-improve: {msg}");
}

/// `is_dir` following symlinks, like `os.path.isdir`.
fn is_dir(p: &Path) -> bool {
    fs::metadata(p).is_ok_and(|m| m.is_dir())
}

/// The `.jsonl` files under one project dir in `os.walk` order: a directory's own files (sorted) first, then its
/// subdirectories (sorted, `subagents` skipped, symlinked directories listed but not entered).
fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let (mut dirs, mut files) = (Vec::new(), Vec::new());
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if is_dir(&e.path()) {
            dirs.push((name, e.file_type().is_ok_and(|t| t.is_symlink())));
        } else {
            files.push(name);
        }
    }
    files.sort();
    out.extend(
        files
            .into_iter()
            .filter(|n| n.ends_with(".jsonl"))
            .map(|n| dir.join(n)),
    );
    dirs.sort();
    for (name, symlink) in dirs {
        if name != "subagents" && !symlink {
            walk(&dir.join(name), out);
        }
    }
}

/// `os.path.splitext(basename)[0]` for a name ending in ".jsonl" (a dotfile like ".jsonl" has no extension).
fn session_id(name: &str) -> &str {
    match name.strip_suffix(".jsonl") {
        Some(stem) if !stem.is_empty() => stem,
        _ => name,
    }
}

impl TranscriptSource for ClaudeCode {
    fn sessions(&self, days: &BTreeSet<String>) -> io::Result<Scan> {
        let mut scan = Scan {
            sessions: Vec::new(),
            complete: true,
        };
        if !is_dir(&self.root) {
            err(&format!("no transcripts at {}", self.root.display()));
            scan.complete = false;
            return Ok(scan);
        }
        // Midnight UTC of the oldest wanted day; an older file cannot hold a wanted row.
        let oldest = days
            .iter()
            .next()
            .and_then(|d| day_number(d))
            .map_or(0.0, |n| n as f64 * 86400.0);
        // os.listdir(root) raising is not caught in Python either: the run ends with an error and writes nothing.
        let mut projects: Vec<String> = fs::read_dir(&self.root)?
            .map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()))
            .collect::<io::Result<_>>()?;
        projects.sort();
        for proj in projects {
            let pdir = self.root.join(&proj);
            if !is_dir(&pdir) {
                continue;
            }
            let project = project_name(&proj);
            if found(&OBSERVER, &project) {
                continue;
            }
            let mut files = Vec::new();
            walk(&pdir, &mut files);
            for path in files {
                let read = fs::metadata(&path).and_then(|m| {
                    let mtime = m
                        .modified()?
                        .duration_since(UNIX_EPOCH)
                        .map_or_else(|e| -e.duration().as_secs_f64(), |d| d.as_secs_f64());
                    if mtime < oldest {
                        return Ok(None);
                    }
                    fs::read(&path).map(Some)
                });
                match read {
                    Ok(None) => {}
                    Ok(Some(bytes)) => {
                        let name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        let text = String::from_utf8_lossy(&bytes).into_owned();
                        scan.sessions.push(Session::new(
                            session_id(&name).to_string(),
                            project.clone(),
                            text,
                        ));
                    }
                    Err(e) => {
                        err(&format!(
                            "unreadable {} ({})",
                            path.display(),
                            os_message(&e)
                        ));
                        scan.complete = false;
                    }
                }
            }
        }
        Ok(scan)
    }
}

/// Python's `e.strerror or e`: the OS message without Rust's " (os error N)" suffix.
fn os_message(e: &std::io::Error) -> String {
    let s = e.to_string();
    s.split(" (os error").next().unwrap_or(&s).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    // python3: SI.project_name
    #[test]
    fn project_names() {
        assert_eq!(project_name("-Users-x-workspace-alpha"), "alpha");
        assert_eq!(project_name("-Users-x-other"), "other");
        assert_eq!(project_name("-Users-x-"), "-Users-x-");
        assert_eq!(project_name("-tmp-a"), "-tmp-a");
        assert_eq!(project_name("-Users-한글-workspace-a-b"), "a-b");
    }

    #[test]
    fn session_ids_follow_splitext() {
        assert_eq!(session_id("s1.jsonl"), "s1");
        assert_eq!(session_id("a.b.jsonl"), "a.b");
        assert_eq!(session_id(".jsonl"), ".jsonl");
    }

    fn touch(path: &Path, text: &str, epoch: u64) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
        let f = fs::File::options().write(true).open(path).unwrap();
        f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(epoch))
            .unwrap();
    }

    #[test]
    fn walk_order_skips_subagents_observers_and_old_files() {
        let root = std::env::temp_dir().join(format!("sutdol-cc-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let new = 1_794_000_000; // 2026-11-07
        touch(&root.join("-Users-x-workspace-b/z.jsonl"), "{}\n", new);
        touch(&root.join("-Users-x-workspace-b/a.jsonl"), "{}\n", new);
        touch(
            &root.join("-Users-x-workspace-b/a/nested.jsonl"),
            "{}\n",
            new,
        );
        touch(
            &root.join("-Users-x-workspace-b/subagents/skip.jsonl"),
            "{}\n",
            new,
        );
        touch(
            &root.join("-Users-x-workspace-b/old.jsonl"),
            "{}\n",
            1_000_000,
        );
        touch(&root.join("-Users-x-workspace-a/s.jsonl"), "{}\n", new);
        touch(&root.join("-claude-mem-observer-x/o.jsonl"), "{}\n", new);
        touch(&root.join("-Users-x-workspace-a/notes.txt"), "x", new);
        let days: BTreeSet<String> = ["2026-11-06".to_string(), "2026-11-07".to_string()].into();
        let scan = ClaudeCode::new(&root).sessions(&days).unwrap();
        let got: Vec<(String, String)> = scan
            .sessions
            .iter()
            .map(|s| (s.project.clone(), s.id.clone()))
            .collect();
        let want = [("a", "s"), ("b", "a"), ("b", "z"), ("b", "nested")]
            .map(|(p, s)| (p.to_string(), s.to_string()));
        assert_eq!(got, want);
        assert!(scan.complete);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_missing_root_is_incomplete() {
        let scan = ClaudeCode::new("/no/such/transcripts")
            .sessions(&BTreeSet::new())
            .unwrap();
        assert!(scan.sessions.is_empty() && !scan.complete);
    }
}
