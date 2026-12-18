//! Codex CLI keeps one `<sessions>/YYYY/MM/DD/rollout-*.jsonl` per session. Each row is `{timestamp, type, payload}`;
//! the rows retain cares about are translated into the Claude Code shape it already reads, so retain, human and the
//! judge stay untouched:
//! - `event_msg` `item_completed` `CommandExecution` -> an assistant `Bash` tool_use plus a user tool_result
//!   (`is_error` when the exit code is not 0);
//! - `UserMessage` / `user_message` -> a human user row; `AgentMessage` / `agent_message` -> an assistant text row.
//!
//! `response_item` rows (developer prompts, injected context, duplicates) never become human turns. A malformed row
//! is skipped. The session id is `codex-<file stem>`; the project comes from the first `session_meta` cwd.

use super::{Scan, TranscriptSource, err, jsonl_files, os_message, project_of, read_sessions};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::io;
use std::path::PathBuf;

pub struct Codex {
    root: PathBuf,
    max_bytes: u64,
}

impl Codex {
    pub fn new(root: impl Into<PathBuf>) -> Codex {
        Codex {
            root: root.into(),
            max_bytes: super::MAX_FILE_BYTES,
        }
    }

    /// A different size cap (a bigger file is skipped and keeps its days open); tests use a tiny one.
    pub fn with_max_bytes(mut self, max_bytes: u64) -> Codex {
        self.max_bytes = max_bytes;
        self
    }
}

/// `[sh|bash|zsh (or a path ending in one), -lc|-c, cmd]` -> cmd; any other argv joined with spaces.
fn command_text(v: &Value) -> Option<String> {
    let argv: Vec<&str> = match v {
        Value::String(s) => return Some(s.clone()),
        Value::Array(a) => a.iter().map(Value::as_str).collect::<Option<_>>()?,
        _ => return None,
    };
    if let [shell, flag, cmd] = argv[..]
        && matches!(shell.rsplit('/').next(), Some("sh" | "bash" | "zsh"))
        && matches!(flag, "-lc" | "-c")
    {
        return Some(cmd.to_string());
    }
    Some(argv.join(" "))
}

/// A message's text: `content[]` text blocks joined by newlines, else `text`, else `message`.
fn message_text(v: &Value) -> Option<String> {
    if let Some(Value::Array(blocks)) = v.get("content") {
        let parts: Vec<&str> = blocks
            .iter()
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect();
        return (!parts.is_empty()).then(|| parts.join("\n"));
    }
    ["text", "message"]
        .iter()
        .find_map(|k| v.get(k).and_then(Value::as_str))
        .map(String::from)
}

/// A typed turn. A headless (`codex exec`) session's prompt is a program's, not a person's: it is `isMeta`, which
/// human turns skip, like Claude Code's headless sessions.
fn human_row(ts: &str, uuid: String, text: String, headless: bool) -> Value {
    if headless {
        json!({"type": "user", "timestamp": ts, "uuid": uuid, "isMeta": true, "message": {"content": text}})
    } else {
        json!({"type": "user", "timestamp": ts, "uuid": uuid, "origin": {"kind": "human"}, "message": {"content": text}})
    }
}

/// What pass 1 learns about a file before any row is translated.
struct Header {
    /// some `item_completed` `UserMessage` exists: the old `user_message` rows duplicate it and are ignored
    items_have_user: bool,
    /// the first `session_meta` says `codex exec` (originator `codex_exec` or source `exec`)
    headless: bool,
}

fn scan_header(raw: &str) -> Header {
    let mut h = Header {
        items_have_user: false,
        headless: false,
    };
    let mut meta_seen = false;
    for line in raw.split('\n') {
        let Ok(row) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let payload = &row["payload"];
        if !meta_seen && row["type"] == "session_meta" {
            meta_seen = true;
            h.headless = payload["originator"] == "codex_exec" || payload["source"] == "exec";
        }
        if payload["type"] == "item_completed" && payload["item"]["type"] == "UserMessage" {
            h.items_have_user = true;
        }
        if meta_seen && h.items_have_user {
            break;
        }
    }
    h
}

fn agent_row(ts: &str, uuid: String, text: String) -> Value {
    json!({"type": "assistant", "timestamp": ts, "uuid": uuid, "message": {"content": [{"type": "text", "text": text}]}})
}

fn command_rows(ts: &str, item: &Value, out: &mut Vec<Value>) -> Option<()> {
    let id = item.get("id").and_then(Value::as_str)?;
    let cmd = command_text(item.get("command")?)?;
    let code = item.get("exit_code").and_then(Value::as_i64);
    let failed = match code {
        Some(c) => c != 0,
        None => item.get("status").and_then(Value::as_str) == Some("failed"),
    };
    let output = item
        .get("aggregated_output")
        .and_then(Value::as_str)
        .unwrap_or("");
    let content = if failed {
        format!("Exit code {}\n{output}", code.unwrap_or(1))
    } else {
        String::new()
    };
    out.push(json!({"type": "assistant", "timestamp": ts, "uuid": format!("{id}-call"), "message": {"content": [
        {"type": "tool_use", "id": id, "name": "Bash", "input": {"command": cmd}}]}}));
    out.push(json!({"type": "user", "timestamp": ts, "uuid": format!("{id}-result"), "message": {"content": [
        {"type": "tool_result", "tool_use_id": id, "is_error": failed, "content": content}]}}));
    Some(())
}

/// Raw rollout text -> (project, Claude Code shaped rows, one JSON object per line).
fn translate(raw: &str) -> (String, String) {
    let mut project: Option<String> = None;
    let mut rows: Vec<Value> = Vec::new();
    let mut text = String::new();
    // Two line-by-line passes keep only one parsed row alive: pass 1 reads the header facts, pass 2 translates.
    // Newer files carry a typed turn as an item_completed UserMessage; a file that has any ignores the old
    // `user_message` rows, or the same turn would count twice and trip the repeat correction rule.
    let Header {
        items_have_user,
        headless,
    } = scan_header(raw);
    for (n, line) in raw.split('\n').enumerate() {
        let Ok(row) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let (Some(ts), Some(payload)) = (
            row.get("timestamp").and_then(Value::as_str),
            row.get("payload"),
        ) else {
            continue;
        };
        let uuid = format!("codex-row-{n}");
        match row.get("type").and_then(Value::as_str) {
            Some("session_meta") => {
                if project.is_none()
                    && let Some(cwd) = payload.get("cwd").and_then(Value::as_str)
                {
                    project = Some(project_of(cwd));
                }
            }
            Some("event_msg") => {
                let kind = payload.get("type").and_then(Value::as_str);
                if kind == Some("item_completed") {
                    let Some(item) = payload.get("item") else {
                        continue;
                    };
                    match item.get("type").and_then(Value::as_str) {
                        Some("CommandExecution") => {
                            command_rows(ts, item, &mut rows);
                        }
                        Some("UserMessage") => rows
                            .extend(message_text(item).map(|t| human_row(ts, uuid, t, headless))),
                        Some("AgentMessage") => {
                            rows.extend(message_text(item).map(|t| agent_row(ts, uuid, t)))
                        }
                        _ => {}
                    }
                } else if kind == Some("user_message") && !items_have_user {
                    rows.extend(message_text(payload).map(|t| human_row(ts, uuid, t, headless)));
                } else if kind == Some("agent_message") {
                    rows.extend(message_text(payload).map(|t| agent_row(ts, uuid, t)));
                }
            }
            _ => {}
        }
        for r in rows.drain(..) {
            text.push_str(&format!("{r}\n"));
        }
    }
    (project.unwrap_or_default(), text)
}

impl TranscriptSource for Codex {
    fn sessions(&self, days: &BTreeSet<String>) -> io::Result<Scan> {
        let mut scan = Scan {
            sessions: Vec::new(),
            complete: true,
        };
        // An optional source never ends the run (that would stop Claude learning): trouble = incomplete scan.
        match std::fs::metadata(&self.root) {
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
            Ok(m) if !m.is_dir() => {
                err(&format!(
                    "unreadable {} (Not a directory)",
                    self.root.display()
                ));
                scan.complete = false;
                return Ok(scan);
            }
            Ok(_) => {}
        }
        let mut files = Vec::new();
        jsonl_files(&self.root, true, &mut files, &mut scan.complete);
        read_sessions(files, days, "codex", translate, self.max_bytes, &mut scan);
        Ok(scan)
    }
}
