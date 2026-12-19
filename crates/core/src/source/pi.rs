//! pi keeps one `<sessions>/<encoded cwd>/<ISO>_<id>.jsonl` per session: a `session` header row (with the cwd), then
//! `message` rows. Translated into the Claude Code shape retain reads: user -> a human row, assistant -> text and
//! tool_use blocks (thinking dropped), toolResult -> a tool_result with `isError`, system dropped. The session id
//! is `pi-<file stem>`.

use super::{Scan, TranscriptSource, err, jsonl_files, os_message, project_of, read_sessions};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::PathBuf;

pub struct Pi {
    root: PathBuf,
    max_bytes: u64,
}

impl Pi {
    pub fn new(root: impl Into<PathBuf>) -> Pi {
        Pi {
            root: root.into(),
            max_bytes: super::MAX_FILE_BYTES,
        }
    }

    /// A different size cap (a bigger file is skipped and keeps its days open); tests use a tiny one.
    pub fn with_max_bytes(mut self, max_bytes: u64) -> Pi {
        self.max_bytes = max_bytes;
        self
    }
}

/// pi tool name and arguments -> the Claude Code tool name and input retain reads.
fn tool_use(call: &Value) -> Option<Value> {
    let id = call.get("id").and_then(Value::as_str)?;
    let name = call.get("name").and_then(Value::as_str)?;
    let args = call.get("arguments").filter(|a| a.is_object());
    let (name, input) = match name {
        "bash" | "guarded_bash" => (
            "Bash",
            json!({"command": args.and_then(|a| a.get("command")).cloned().unwrap_or(Value::Null)}),
        ),
        "edit" => ("Edit", args.cloned().unwrap_or_else(|| json!({}))),
        "read" => ("Read", args.cloned().unwrap_or_else(|| json!({}))),
        "write" => ("Write", args.cloned().unwrap_or_else(|| json!({}))),
        "subagent" => ("Agent", args.cloned().unwrap_or_else(|| json!({}))),
        other => (other, args.cloned().unwrap_or_else(|| json!({}))),
    };
    Some(json!({"type": "tool_use", "id": id, "name": name, "input": input}))
}

/// The text blocks of a content array joined by newlines (a plain string is itself).
fn joined_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn message_row(ts: &str, uuid: &str, m: &Value) -> Option<Value> {
    match m.get("role").and_then(Value::as_str)? {
        "user" => Some(
            json!({"type": "user", "timestamp": ts, "uuid": uuid, "origin": {"kind": "human"},
            "message": {"content": joined_text(m.get("content"))}}),
        ),
        "assistant" => {
            let blocks: Vec<Value> = m
                .get("content")
                .and_then(Value::as_array)?
                .iter()
                .filter_map(|b| match b.get("type").and_then(Value::as_str) {
                    Some("text") => Some(json!({"type": "text", "text": b.get("text")?.as_str()?})),
                    Some("toolCall") => tool_use(b),
                    _ => None, // thinking and unknown blocks are dropped
                })
                .collect();
            Some(
                json!({"type": "assistant", "timestamp": ts, "uuid": uuid, "message": {"content": blocks}}),
            )
        }
        "toolResult" => Some(
            json!({"type": "user", "timestamp": ts, "uuid": uuid, "message": {"content": [
            {"type": "tool_result", "tool_use_id": m.get("toolCallId")?.as_str()?,
             "is_error": m.get("isError").and_then(Value::as_bool).unwrap_or(false),
             "content": joined_text(m.get("content"))}]}}),
        ),
        _ => None, // system and anything else
    }
}

/// `translate` over a session file (pi sessions are small: read whole).
fn translate_file(path: &std::path::Path) -> io::Result<(String, String)> {
    Ok(translate(&String::from_utf8_lossy(&fs::read(path)?)))
}

/// Raw pi session text -> (project from the header cwd, Claude Code shaped rows one per line). A malformed row is
/// skipped.
fn translate(raw: &str) -> (String, String) {
    let mut project: Option<String> = None;
    let mut text = String::new();
    for line in raw.split('\n') {
        let Ok(row) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        match row.get("type").and_then(Value::as_str) {
            Some("session") => {
                if project.is_none()
                    && let Some(cwd) = row.get("cwd").and_then(Value::as_str)
                {
                    project = Some(project_of(cwd));
                }
            }
            Some("message") => {
                let (Some(ts), Some(id), Some(m)) = (
                    row.get("timestamp").and_then(Value::as_str),
                    row.get("id").and_then(Value::as_str),
                    row.get("message"),
                ) else {
                    continue;
                };
                if let Some(r) = message_row(ts, id, m) {
                    text.push_str(&format!("{r}\n"));
                }
            }
            _ => {}
        }
    }
    (project.unwrap_or_default(), text)
}

impl TranscriptSource for Pi {
    fn sessions(&self, days: &BTreeSet<String>) -> io::Result<Scan> {
        let mut scan = Scan {
            sessions: Vec::new(),
            complete: true,
        };
        // An optional source never ends the run (that would stop Claude learning): trouble = incomplete scan.
        let entries = match fs::read_dir(&self.root).and_then(|r| r.collect::<io::Result<Vec<_>>>())
        {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(scan),
            Err(e) => {
                err(&format!(
                    "unreadable {} ({})",
                    self.root.display(),
                    os_message(&e)
                ));
                scan.complete = false;
                return Ok(scan);
            }
            Ok(e) => e,
        };
        let mut dirs: Vec<PathBuf> = entries
            .into_iter()
            .map(|e| e.path())
            .filter(|p| p.is_dir() && !p.is_symlink())
            .collect();
        dirs.sort();
        let mut files = Vec::new();
        for dir in dirs {
            jsonl_files(&dir, false, &mut files, &mut scan.complete);
        }
        read_sessions(files, days, "pi", translate_file, self.max_bytes, &mut scan);
        Ok(scan)
    }
}
