//! The transcript seam: ports the contract of learn.py `walk_days` (`(events, complete)`) as a trait, so another agent's
//! transcripts can be added without touching retain or the judge. The engine sees only sessions and parsed rows.

pub mod claude_code;

use serde_json::Value;
use std::collections::BTreeSet;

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
