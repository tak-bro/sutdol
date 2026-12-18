//! Codex CLI keeps one `<sessions>/YYYY/MM/DD/rollout-*.jsonl` per session. The walk lives here; row translation is
//! an identity stub that yields no rows until the Codex slice fills it.

use super::{Scan, TranscriptSource, jsonl_files, read_sessions};
use std::collections::BTreeSet;
use std::io;
use std::path::PathBuf;

pub struct Codex {
    root: PathBuf,
}

impl Codex {
    pub fn new(root: impl Into<PathBuf>) -> Codex {
        Codex { root: root.into() }
    }
}

/// Raw Codex rows -> Claude Code shaped rows. Stub: no rows yet.
fn translate(_raw: &str) -> String {
    String::new()
}

impl TranscriptSource for Codex {
    fn sessions(&self, days: &BTreeSet<String>) -> io::Result<Scan> {
        let mut scan = Scan {
            sessions: Vec::new(),
            complete: true,
        };
        match std::fs::metadata(&self.root) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(scan),
            Err(e) => return Err(e),
            Ok(_) => {}
        }
        let mut files = Vec::new();
        jsonl_files(&self.root, true, &mut files, &mut scan.complete);
        read_sessions(files, days, "codex", translate, &mut scan);
        Ok(scan)
    }
}
