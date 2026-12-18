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
}

impl Codex {
    pub fn new(root: impl Into<PathBuf>) -> Codex {
        Codex { root: root.into() }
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

fn human_row(ts: &str, uuid: String, text: String) -> Value {
    json!({"type": "user", "timestamp": ts, "uuid": uuid, "origin": {"kind": "human"}, "message": {"content": text}})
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
    // Newer files carry a typed turn as an item_completed UserMessage; a file that has any ignores the old
    // `user_message` rows, or the same turn would count twice and trip the repeat correction rule.
    let parsed: Vec<Option<Value>> = raw
        .split('\n')
        .map(|l| serde_json::from_str(l).ok())
        .collect();
    let items_have_user = parsed.iter().flatten().any(|r| {
        r["payload"]["item"]["type"] == "UserMessage" && r["payload"]["type"] == "item_completed"
    });
    for (n, row) in parsed.into_iter().enumerate() {
        let Some(row) = row else {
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
                        Some("UserMessage") => {
                            rows.extend(message_text(item).map(|t| human_row(ts, uuid, t)))
                        }
                        Some("AgentMessage") => {
                            rows.extend(message_text(item).map(|t| agent_row(ts, uuid, t)))
                        }
                        _ => {}
                    }
                } else if kind == Some("user_message") && !items_have_user {
                    rows.extend(message_text(payload).map(|t| human_row(ts, uuid, t)));
                } else if kind == Some("agent_message") {
                    rows.extend(message_text(payload).map(|t| agent_row(ts, uuid, t)));
                }
            }
            _ => {}
        }
    }
    let text = rows.iter().map(|r| format!("{r}\n")).collect();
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
        read_sessions(files, days, "codex", translate, &mut scan);
        Ok(scan)
    }
}
