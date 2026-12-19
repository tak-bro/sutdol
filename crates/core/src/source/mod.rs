//! The transcript seam: ports the contract of learn.py `walk_days` (`(events, complete)`) as a trait, so another agent's
//! transcripts can be added without touching retain or the judge. The engine sees only sessions and parsed rows.

pub mod claude_code;
pub mod codex;
pub mod pi;

use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};

// Accepted gap: Python's json.loads also takes the literals NaN, Infinity, -Infinity and 1E400; serde_json rejects
// those rows. Claude Code never writes them (JSON.stringify writes null), so the row sets stay equal.

/// One transcript: its session id, its project name and its JSON-object rows in file order.
pub struct Session {
    pub id: String,
    pub project: String,
    body: Body,
}

/// A translated transcript is already text; a Claude Code file is read a line at a time, so memory stays near one
/// line instead of the file (they reach hundreds of MB).
enum Body {
    Text(String),
    File(fs::File),
}

/// One line -> its row when it is a JSON object (self-improve.py `jsonl_dicts` skips the rest).
fn object_row(line: &str) -> Option<Value> {
    serde_json::from_str::<Value>(line)
        .ok()
        .filter(Value::is_object)
}

/// Feed `f` each line of `reader`, split on \n (and on \r too when `split_cr`), the last one included even when empty —
/// `str::split` on the decoded file, without holding the file. `f` returning false stops the read. Each line is
/// decoded on its own (lossy): an ASCII byte is never inside a UTF-8 sequence, so a broken sequence ends at the line
/// end either way and the text is the same as the whole file decoded first.
pub(crate) fn each_line(
    reader: impl io::Read,
    split_cr: bool,
    mut f: impl FnMut(&str) -> bool,
) -> io::Result<()> {
    let mut reader = BufReader::with_capacity(1 << 16, reader);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        if reader.read_until(b'\n', &mut buf)? == 0 {
            f("");
            return Ok(());
        }
        let ended = buf.last() == Some(&b'\n');
        if ended {
            buf.pop();
        }
        let mut parts = buf.split(|b| split_cr && *b == b'\r');
        if !parts.all(|part| f(&decode(part))) || !ended {
            return Ok(());
        }
    }
}

/// UTF-8 text of a line, invalid sequences replaced (the fast check first: almost every line is valid).
fn decode(bytes: &[u8]) -> std::borrow::Cow<'_, str> {
    match std::str::from_utf8(bytes) {
        Ok(s) => std::borrow::Cow::Borrowed(s),
        Err(_) => String::from_utf8_lossy(bytes),
    }
}

impl Session {
    /// `text` is the transcript already decoded, one JSON row per line (a Claude Code `.jsonl`).
    pub fn new(id: String, project: String, text: String) -> Session {
        Session {
            id,
            project,
            body: Body::Text(text),
        }
    }

    /// A transcript file read lazily by `each_row`.
    pub(crate) fn file(id: String, project: String, file: fs::File) -> Session {
        Session {
            id,
            project,
            body: Body::File(file),
        }
    }

    /// Port of self-improve.py `jsonl_dicts`: a line that is not JSON or not an object is skipped. Lines split like
    /// Python's universal newlines (\n, \r\n, lone \r). A file is split on the \n and \r bytes and each line decoded
    /// on its own: an ASCII byte never sits inside a UTF-8 sequence, so this decodes exactly like the whole file
    /// decoded first. An Err is a read that failed part way; the caller drops what the session gave.
    pub fn each_row(&mut self, mut f: impl FnMut(&Value)) -> io::Result<()> {
        match &mut self.body {
            Body::Text(text) => {
                text.split(['\n', '\r'])
                    .filter_map(object_row)
                    .for_each(|r| f(&r));
                Ok(())
            }
            Body::File(file) => each_line(file, true, |line| {
                if let Some(row) = object_row(line) {
                    f(&row);
                }
                true
            }),
        }
    }
}

/// How a pending transcript is read: `Ok(None)` = it cannot hold a wanted day (older than the oldest one).
type Open = Box<dyn Fn(&Path) -> io::Result<Option<Session>> + Send + Sync>;

/// One transcript, listed but not read yet: retain opens it when the walk reaches it, so only the transcripts being
/// walked are in memory.
pub struct Pending {
    pub path: PathBuf,
    open: Open,
}

impl Pending {
    pub(crate) fn new(path: PathBuf, open: Open) -> Pending {
        Pending { path, open }
    }

    pub fn open(&self) -> io::Result<Option<Session>> {
        (self.open)(&self.path)
    }
}

/// What a scan found. `complete` = every listing could be read (an unreadable directory or a missing root clears
/// it; an unreadable transcript clears it when the walk opens it): an incomplete scan never marks a day done, an
/// empty complete one does.
pub struct Scan {
    pub sessions: Vec<Pending>,
    pub complete: bool,
}

pub trait TranscriptSource {
    /// An Err ends the run with nothing written (Python's `os.listdir(root)` failing). Every transcript that may hold one of `days` (YYYY-MM-DD, UTC), in the order retain must feed them.
    fn sessions(&self, days: &BTreeSet<String>) -> std::io::Result<Scan>;
}

/// The file's modification time in seconds since the epoch (negative before it).
pub(crate) fn mtime_secs(m: &fs::Metadata) -> io::Result<f64> {
    Ok(m.modified()?
        .duration_since(std::time::UNIX_EPOCH)
        .map_or_else(|e| -e.duration().as_secs_f64(), |d| d.as_secs_f64()))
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

/// List every `.jsonl` as a pending session `<prefix>-<stem>`: opening it reads a file at least as new as the oldest
/// wanted day (a bigger one than `max_bytes` is an error) and `translate` turns the file into the session's project
/// and Claude Code shaped rows.
fn read_sessions(
    files: Vec<PathBuf>,
    days: &BTreeSet<String>,
    prefix: &'static str,
    translate: fn(&Path) -> io::Result<(String, String)>,
    max_bytes: u64,
    scan: &mut Scan,
) {
    let oldest = oldest_secs(days);
    for path in files {
        let open: Open = Box::new(move |path: &Path| {
            let m = fs::metadata(path)?;
            if mtime_secs(&m)? < oldest {
                return Ok(None);
            }
            if m.len() > max_bytes {
                return Err(io::Error::other(format!(
                    "larger than {} MiB",
                    max_bytes >> 20
                )));
            }
            let (project, text) = translate(path)?;
            let stem = path
                .file_stem()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            Ok(Some(Session::new(
                format!("{prefix}-{stem}"),
                project,
                text,
            )))
        });
        scan.sessions.push(Pending::new(path, open));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_skip_non_objects_and_bad_lines_and_split_like_python() {
        // python3 list(jsonl_dicts) on the same bytes: 3 dicts (the lone \r also ends a line)
        let text = "{\"a\": 1}\r\nnot json\n[1]\n\n{\"b\": \"한\"}\r{\"c\": null}\n";
        let mut s = Session::new("s".into(), "p".into(), text.into());
        let mut rows: Vec<Value> = Vec::new();
        s.each_row(|r| rows.push(r.clone())).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1]["b"], "한");
    }

    fn lines_of(bytes: &[u8], split_cr: bool) -> Vec<String> {
        let mut out = Vec::new();
        each_line(bytes, split_cr, |l| {
            out.push(l.to_string());
            true
        })
        .unwrap();
        out
    }

    /// `each_line` is `str::split` on the decoded bytes: the empty last piece after a final newline included.
    #[test]
    fn each_line_splits_like_str_split() {
        for (bytes, cr) in [
            (&b""[..], true),
            (b"a\n", true),
            (b"a", true),
            (b"\n", false),
            (b"a\r\nb", true),
            (b"a\r\nb", false),
            (b"\r", true),
            (b"x\ny\n\n", false),
        ] {
            let text = String::from_utf8_lossy(bytes);
            let want: Vec<String> = if cr {
                text.split(['\n', '\r']).map(String::from).collect()
            } else {
                text.split('\n').map(String::from).collect()
            };
            assert_eq!(lines_of(bytes, cr), want, "{bytes:?} split_cr={cr}");
        }
        let mut seen = 0;
        each_line(&b"a\nb\nc"[..], false, |_| {
            seen += 1;
            seen < 2
        })
        .unwrap();
        assert_eq!(seen, 2, "f returning false stops the read");
    }

    fn rows_of(mut s: Session) -> Vec<Value> {
        let mut rows = Vec::new();
        s.each_row(|r| rows.push(r.clone())).unwrap();
        rows
    }

    /// Property: a file read a line at a time gives the rows of the whole file decoded first, for any mix of JSON
    /// rows, \r\n, lone \r, a missing last newline and UTF-8 cut or broken around the line ends.
    #[test]
    fn file_rows_equal_whole_text_rows() {
        let parts: [&[u8]; 10] = [
            b"{\"a\": 1}",
            b"{\"k\": \"\xed\x95\x9c\"}",
            b"{\"k\": \"\xed\x95\"}",
            b"\xed",
            b"\x95\x9c",
            b"\n",
            b"\r",
            b"\r\n",
            b"[1]",
            b"not json",
        ];
        let dir = std::env::temp_dir().join(format!("sutdol-rows-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut seed: u64 = 0x5eed;
        for case in 0..500 {
            let mut bytes = Vec::new();
            for _ in 0..(case % 23) {
                seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                bytes.extend_from_slice(parts[(seed >> 33) as usize % parts.len()]);
            }
            let path = dir.join("t.jsonl");
            fs::write(&path, &bytes).unwrap();
            let file = Session::file("s".into(), "p".into(), fs::File::open(&path).unwrap());
            let text = Session::new(
                "s".into(),
                "p".into(),
                String::from_utf8_lossy(&bytes).into_owned(),
            );
            assert_eq!(rows_of(file), rows_of(text), "case {case}: {bytes:?}");
        }
        fs::remove_dir_all(&dir).unwrap();
    }
}
