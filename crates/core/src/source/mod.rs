//! The transcript seam: ports the contract of learn.py `walk_days` (`(events, complete)`) as a trait, so another agent's
//! transcripts can be added without touching retain or the judge. The engine sees only sessions and parsed rows.

pub mod claude_code;
pub mod codex;
pub mod pi;

use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

// Accepted gap: Python's json.loads also takes the literals NaN, Infinity, -Infinity and 1E400; serde_json rejects
// those rows. Claude Code never writes them (JSON.stringify writes null), so the row sets stay equal.

/// One transcript: its session id, its project name and its JSON-object rows in file order.
pub struct Session {
    pub id: String,
    pub project: String,
    text: String,
}

impl Session {
    /// `text` is the transcript already decoded, one JSON row per line (a Claude Code `.jsonl`).
    pub fn new(id: String, project: String, text: String) -> Session {
        Session { id, project, text }
    }

    /// Port of self-improve.py `jsonl_dicts`: a line that is not JSON or not an object is skipped. Lines split like
    /// Python's universal newlines (\n, \r\n, lone \r). Rows are parsed one at a time to keep memory near file size.
    pub fn rows(&self) -> impl Iterator<Item = Value> + '_ {
        self.text
            .split(['\n', '\r'])
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(Value::is_object)
    }
}

/// What a scan found. `complete` = every transcript could be read (an unreadable one or a missing root clears it):
/// an incomplete scan never marks a day done, an empty complete one does.
pub struct Scan {
    pub sessions: Vec<Session>,
    pub complete: bool,
}

pub trait TranscriptSource {
    /// An Err ends the run with nothing written (Python's `os.listdir(root)` failing). Every transcript that may hold one of `days` (YYYY-MM-DD, UTC), in the order retain must feed them.
    fn sessions(&self, days: &BTreeSet<String>) -> std::io::Result<Scan>;
}

/// Several sources behind one: sessions in the given order, complete only when every source is.
pub struct Composite {
    sources: Vec<Box<dyn TranscriptSource>>,
}

impl Composite {
    pub fn new(sources: Vec<Box<dyn TranscriptSource>>) -> Composite {
        Composite { sources }
    }
}

impl TranscriptSource for Composite {
    fn sessions(&self, days: &BTreeSet<String>) -> std::io::Result<Scan> {
        let mut all = Scan {
            sessions: Vec::new(),
            complete: true,
        };
        for source in &self.sources {
            let scan = source.sessions(days)?;
            all.sessions.extend(scan.sessions);
            all.complete &= scan.complete;
        }
        Ok(all)
    }
}

/// Claude Code's directory encoding of a cwd (every char outside [A-Za-z0-9] -> '-'), then its project name: a
/// session of another agent in the same repo gets the same `project:` scope.
pub(crate) fn project_of(cwd: &str) -> String {
    let encoded: String = cwd
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    claude_code::project_name(&encoded)
}

/// Codex and pi files over this are skipped (the day stays open): a rollout can be tens of MB.
pub(crate) const MAX_FILE_BYTES: u64 = 64 << 20;

pub(crate) fn err(msg: &str) {
    eprintln!("self-improve: {msg}");
}

/// Python's `e.strerror or e`: the OS message without Rust's " (os error N)" suffix.
pub(crate) fn os_message(e: &std::io::Error) -> String {
    let s = e.to_string();
    s.split(" (os error").next().unwrap_or(&s).to_string()
}

fn is_dir(p: &Path) -> bool {
    fs::metadata(p).is_ok_and(|m| m.is_dir())
}

/// The `.jsonl` files in `dir` (its own files sorted first, then subdirectories sorted when `recurse`); symlinked
/// directories are not entered. An unreadable subdirectory clears `ok`.
fn jsonl_files(dir: &Path, recurse: bool, out: &mut Vec<PathBuf>, ok: &mut bool) {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) => {
            err(&format!(
                "unreadable {} ({})",
                dir.display(),
                os_message(&e)
            ));
            *ok = false;
            return;
        }
    };
    let (mut dirs, mut files) = (Vec::new(), Vec::new());
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let symlink = e.file_type().is_ok_and(|t| t.is_symlink());
        if is_dir(&e.path()) {
            if !symlink {
                dirs.push(name);
            }
        } else if name.ends_with(".jsonl") && !symlink {
            files.push(name);
        }
    }
    files.sort();
    out.extend(files.into_iter().map(|n| dir.join(n)));
    dirs.sort();
    if recurse {
        for name in dirs {
            jsonl_files(&dir.join(name), true, out, ok);
        }
    }
}

/// Midnight UTC of the oldest wanted day; an older file cannot hold a wanted row.
fn oldest_secs(days: &BTreeSet<String>) -> f64 {
    days.iter()
        .next()
        .and_then(|d| crate::clock::day_number(d))
        .map_or(0.0, |n| n as f64 * 86400.0)
}

/// Read every file at least as new as the oldest wanted day into a session `<prefix>-<stem>` ; `translate` turns the raw
/// text into the session's project and Claude Code shaped rows.
fn read_sessions(
    files: Vec<PathBuf>,
    days: &BTreeSet<String>,
    prefix: &str,
    translate: fn(&str) -> (String, String),
    max_bytes: u64,
    scan: &mut Scan,
) {
    let oldest = oldest_secs(days);
    for path in files {
        let read = fs::metadata(&path).and_then(|m| {
            let mtime = m
                .modified()?
                .duration_since(std::time::UNIX_EPOCH)
                .map_or_else(|e| -e.duration().as_secs_f64(), |d| d.as_secs_f64());
            if mtime < oldest {
                return Ok(None);
            }
            if m.len() > max_bytes {
                return Err(std::io::Error::other(format!(
                    "larger than {} MiB",
                    max_bytes >> 20
                )));
            }
            fs::read(&path).map(Some)
        });
        match read {
            Ok(None) => {}
            Ok(Some(bytes)) => {
                let stem = path
                    .file_stem()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let (project, text) = translate(&String::from_utf8_lossy(&bytes));
                scan.sessions
                    .push(Session::new(format!("{prefix}-{stem}"), project, text));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_skip_non_objects_and_bad_lines_and_split_like_python() {
        // python3 list(jsonl_dicts) on the same bytes: 3 dicts (the lone \r also ends a line)
        let text = "{\"a\": 1}\r\nnot json\n[1]\n\n{\"b\": \"한\"}\r{\"c\": null}\n";
        let s = Session::new("s".into(), "p".into(), text.into());
        let rows: Vec<Value> = s.rows().collect();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1]["b"], "한");
    }
}
