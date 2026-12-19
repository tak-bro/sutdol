//! Codex CLI keeps one `<sessions>/YYYY/MM/DD/rollout-*.jsonl` per session. Each row is `{timestamp, type, payload}`;
//! the rows retain cares about are translated into the Claude Code shape it already reads, so retain, human and the
//! judge stay untouched:
//! - `event_msg` `item_completed` `CommandExecution` -> an assistant `Bash` tool_use plus a user tool_result
//!   (`is_error` when the exit code is not 0);
//! - `UserMessage` / `user_message` -> a human user row; `AgentMessage` / `agent_message` -> an assistant text row.
//!
//! `response_item` rows (developer prompts, injected context, duplicates) never become human turns. A malformed row
//! is skipped. The session id is `codex-<file stem>`; the project comes from the first `session_meta` cwd.

use super::{
    Scan, TranscriptSource, each_line, err, jsonl_files, os_message, project_of, read_sessions,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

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

/// A `codex exec` rollout: its first `session_meta` row names the exec originator or source.
fn headless_meta(row: &Value) -> bool {
    row["payload"]["originator"] == "codex_exec" || row["payload"]["source"] == "exec"
}

/// The whole-text form of the headless check; `translate_file` streams the same rule. Kept as the reference the
/// equivalence test compares against.
#[cfg(test)]
fn headless_session(raw: &str) -> bool {
    raw.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|row| row["type"] == "session_meta")
        .is_some_and(|row| headless_meta(&row))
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

/// Raw rollout text -> (project, Claude Code shaped rows, one JSON object per line). The reference for
/// `translate_file`, which must give the same pair for the same bytes.
#[cfg(test)]
fn translate(raw: &str) -> (String, String) {
    let mut t = Translate::new(headless_session(raw));
    raw.split('\n')
        .enumerate()
        .for_each(|(n, line)| t.line(n, line));
    t.finish()
}

/// `translate` over a rollout file read twice a line at a time (headless first, then the rows), so a big rollout is
/// never held whole.
fn translate_file(path: &Path) -> io::Result<(String, String)> {
    let mut headless = false;
    each_line(
        fs::File::open(path)?,
        |b| b == b'\n',
        |line| match serde_json::from_str::<Value>(line) {
            Ok(row) if row["type"] == "session_meta" => {
                headless = headless_meta(&row);
                false
            }
            _ => true,
        },
    )?;
    let mut t = Translate::new(headless);
    let mut n = 0;
    each_line(
        fs::File::open(path)?,
        |b| b == b'\n',
        |line| {
            t.line(n, line);
            n += 1;
            true
        },
    )?;
    Ok(t.finish())
}

/// The translation state across lines: the project from the first `session_meta` cwd and the last user turn, which
/// pairs the old and new representation of one typed message.
struct Translate {
    headless: bool,
    project: Option<String>,
    last_user: Option<(bool, String)>,
    rows: Vec<Value>,
    text: String,
}

impl Translate {
    fn new(headless: bool) -> Translate {
        Translate {
            headless,
            project: None,
            last_user: None,
            rows: Vec::new(),
            text: String::new(),
        }
    }

    /// Line `n` (0-based, `\n`-split) of the rollout.
    fn line(&mut self, n: usize, line: &str) {
        let headless = self.headless;
        let Ok(row) = serde_json::from_str::<Value>(line) else {
            return;
        };
        let (Some(ts), Some(payload)) = (
            row.get("timestamp").and_then(Value::as_str),
            row.get("payload"),
        ) else {
            return;
        };
        let uuid = format!("codex-row-{n}");
        let rows = &mut self.rows;
        match row.get("type").and_then(Value::as_str) {
            Some("session_meta") => {
                if self.project.is_none()
                    && let Some(cwd) = payload.get("cwd").and_then(Value::as_str)
                {
                    self.project = Some(project_of(cwd));
                }
            }
            Some("event_msg") => {
                let kind = payload.get("type").and_then(Value::as_str);
                if kind == Some("item_completed") {
                    let Some(item) = payload.get("item") else {
                        return;
                    };
                    match item.get("type").and_then(Value::as_str) {
                        Some("CommandExecution") => {
                            command_rows(ts, item, rows);
                        }
                        Some("UserMessage") => rows
                            .extend(message_text(item).map(|t| human_row(ts, uuid, t, headless))),
                        Some("AgentMessage") => {
                            rows.extend(message_text(item).map(|t| agent_row(ts, uuid, t)))
                        }
                        _ => {}
                    }
                } else if kind == Some("user_message") {
                    rows.extend(message_text(payload).map(|t| human_row(ts, uuid, t, headless)));
                } else if kind == Some("agent_message") {
                    rows.extend(message_text(payload).map(|t| agent_row(ts, uuid, t)));
                }
            }
            _ => {}
        }
        for r in self.rows.drain(..) {
            if r["type"] == "user"
                && let Some(msg) = r["message"]["content"].as_str()
            {
                let legacy = payload["type"] == "user_message";
                if self
                    .last_user
                    .take()
                    .is_some_and(|(old, t)| old != legacy && t == msg)
                {
                    continue;
                }
                self.last_user = Some((legacy, msg.into()));
            } else {
                self.last_user = None;
            }
            self.text.push_str(&format!("{r}\n"));
        }
    }

    fn finish(self) -> (String, String) {
        (self.project.unwrap_or_default(), self.text)
    }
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
        read_sessions(
            files,
            days,
            "codex",
            translate_file,
            self.max_bytes,
            &mut scan,
        );
        Ok(scan)
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    /// Property: the streamed file translation equals the whole-text one for any mix of rollout rows (interactive and
    /// exec meta, commands, both message shapes, duplicates), \r\n, broken UTF-8 and a cut last line.
    #[test]
    fn translate_file_equals_translate() {
        let parts: [&[u8]; 12] = [
            br#"{"timestamp":"2026-11-07T01:00:00Z","type":"session_meta","payload":{"cwd":"/Users/x/workspace/alpha"}}"#,
            br#"{"timestamp":"2026-11-07T01:00:00Z","type":"session_meta","payload":{"cwd":"/w/b","originator":"codex_exec"}}"#,
            br#"{"timestamp":"2026-11-07T01:00:01Z","type":"event_msg","payload":{"type":"item_completed","item":{"type":"CommandExecution","id":"c1","command":["bash","-lc","gh pr list"],"exit_code":1,"aggregated_output":"boom"}}}"#,
            br#"{"timestamp":"2026-11-07T01:00:02Z","type":"event_msg","payload":{"type":"item_completed","item":{"type":"UserMessage","content":[{"text":"no, use rg"}]}}}"#,
            br#"{"timestamp":"2026-11-07T01:00:02Z","type":"event_msg","payload":{"type":"user_message","message":"no, use rg"}}"#,
            br#"{"timestamp":"2026-11-07T01:00:03Z","type":"event_msg","payload":{"type":"agent_message","message":"ok \xed\x95\x9c"}}"#,
            b"{\"timestamp\":\"t\",\"type\":\"event_msg\",\"payload\":{\"type\":\"user_message\",\"message\":\"\xed\x95\"}}",
            b"\n",
            b"\n",
            b"\r\n",
            b"\xed",
            b"{\"timestamp\":",
        ];
        let dir = std::env::temp_dir().join(format!("sutdol-codex-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rollout.jsonl");
        let mut seed: u64 = 0xc0de;
        for case in 0..400 {
            let mut bytes = Vec::new();
            for _ in 0..(case % 19) {
                seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                bytes.extend_from_slice(parts[(seed >> 33) as usize % parts.len()]);
            }
            fs::write(&path, &bytes).unwrap();
            let want = translate(&String::from_utf8_lossy(&bytes));
            assert_eq!(
                translate_file(&path).unwrap(),
                want,
                "case {case}: {bytes:?}"
            );
        }
        fs::remove_dir_all(&dir).unwrap();
    }
}
