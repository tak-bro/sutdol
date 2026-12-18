//! pi keeps one `<sessions>/<encoded cwd>/*.jsonl` per session. The walk lives here; row translation is an identity
//! stub that yields no rows until the pi slice fills it.

use super::{Scan, TranscriptSource, jsonl_files, read_sessions};
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::PathBuf;

pub struct Pi {
    root: PathBuf,
}

impl Pi {
    pub fn new(root: impl Into<PathBuf>) -> Pi {
        Pi { root: root.into() }
    }
}

/// Raw pi rows -> Claude Code shaped rows. Stub: no rows yet.
fn translate(_raw: &str) -> String {
    String::new()
}

impl TranscriptSource for Pi {
    fn sessions(&self, days: &BTreeSet<String>) -> io::Result<Scan> {
        let mut scan = Scan {
            sessions: Vec::new(),
            complete: true,
        };
        let entries = match fs::read_dir(&self.root) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(scan),
            Err(e) => return Err(e),
            Ok(e) => e,
        };
        let mut dirs: Vec<PathBuf> = entries
            .collect::<io::Result<Vec<_>>>()?
            .into_iter()
            .map(|e| e.path())
            .filter(|p| p.is_dir() && !p.is_symlink())
            .collect();
        dirs.sort();
        let mut files = Vec::new();
        for dir in dirs {
            jsonl_files(&dir, false, &mut files, &mut scan.complete);
        }
        read_sessions(files, days, "pi", translate, &mut scan);
        Ok(scan)
    }
}
