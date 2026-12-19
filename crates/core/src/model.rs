//! Ports self-improve.py `call_model`, `schema_argv`, `structured_answer`, `parse_object` and learn.py `model_argv`, `ask`.

use crate::config::Config;
use crate::pyjson::{Style, dumps};
use serde_json::Value;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const MODEL_TIMEOUT: Duration = Duration::from_secs(900);

/// One model turn: the answer object holding a list under `key`, or an error (already reported on stderr).
pub trait Model {
    fn ask(&self, prompt: &str, schema: &Value, key: &str) -> Result<Value, String>;
}

/// IMPROVE_MODEL_CMD (a shell command, prompt on stdin) or headless `claude -p`.
pub struct CliModel<'a> {
    cfg: &'a Config,
}

impl<'a> CliModel<'a> {
    pub fn new(cfg: &'a Config) -> Self {
        CliModel { cfg }
    }
}

/// learn.py `model_argv` + `--no-session-persistence` (call_model adds it unless IMPROVE_MODEL_CMD replaces the line).
pub fn model_argv(model: &str, schema: &Value) -> Vec<String> {
    let mut argv: Vec<String> = [
        "claude",
        "-p",
        "--strict-mcp-config",
        "--setting-sources",
        "project",
        "--permission-mode",
        "default",
        "--model",
        model,
        "--tools",
        "",
        "--json-schema",
    ]
    .map(String::from)
    .into();
    argv.push(dumps(schema, Style::COMPACT));
    argv.extend(["--output-format", "json", "--no-session-persistence"].map(String::from));
    argv
}

/// Last `n` code points (Python `s[-n:]`).
pub(crate) fn tail(s: &str, n: usize) -> &str {
    let count = s.chars().count();
    match s.char_indices().nth(count.saturating_sub(n)) {
        Some((i, _)) => &s[i..],
        None => s,
    }
}

/// `call_model`: the model's stdout, "" when it could not run. A non-zero exit is only logged.
fn call_model(cfg: &Config, prompt: &str, argv: Vec<String>) -> String {
    let argv = match &cfg.model_cmd {
        Some(cmd) => vec!["/bin/sh".into(), "-c".into(), cmd.clone()],
        None => argv,
    };
    // the landing checkout when there is one (the lane's own), else the state dir: no project instructions get read
    let cwd = cfg.improve_repo.as_deref().unwrap_or(&cfg.state_dir);
    match run_with_timeout(&argv, cwd, prompt, MODEL_TIMEOUT) {
        Err(e) => {
            eprintln!("self-improve: model call failed: {e}");
            String::new()
        }
        Ok((code, stdout, stderr)) => {
            if code != 0 {
                eprintln!(
                    "self-improve: model exited {code}: {}",
                    tail(crate::pystr::strip(&stderr), 300)
                );
            }
            stdout
        }
    }
}

pub(crate) fn run_with_timeout(
    argv: &[String],
    cwd: &std::path::Path,
    input: &str,
    timeout: Duration,
) -> Result<(i32, String, String), String> {
    let mut child = Command::new(&argv[0])
        .args(&argv[1..])
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            // Python names the missing program, or the missing cwd when that is what is absent
            let name = if cwd.is_dir() {
                argv[0].as_str()
            } else {
                &cwd.to_string_lossy()
            };
            crate::pystr::os_error(&e, name)
        })?;
    // Feed stdin and drain both pipes on threads so a full pipe never blocks the child.
    let mut stdin = child.stdin.take().expect("piped stdin");
    let data = input.to_owned();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(data.as_bytes()); // a child that exits early closes the pipe; Python ignores that too
    });
    let drain = |mut pipe: Box<dyn Read + Send>| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf);
            let _ = tx.send(String::from_utf8_lossy(&buf).into_owned());
        });
        rx
    };
    let out = drain(Box::new(child.stdout.take().expect("piped stdout")));
    let err = drain(Box::new(child.stderr.take().expect("piped stderr")));
    let deadline = Instant::now() + timeout;
    // Python's TimeoutExpired text, the argv list repr included: it reaches history rows (route_issue), so it is kept
    let timed_out = || {
        let list: Vec<String> = argv.iter().map(|a| crate::pystr::repr(a)).collect();
        format!(
            "Command '[{}]' timed out after {} seconds",
            list.join(", "),
            timeout.as_secs()
        )
    };
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(s) => break s,
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(timed_out());
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    let _ = writer.join();
    // A grandchild may still hold the pipes open after the child exited: the deadline covers the drain too, like
    // subprocess.run(timeout=...) (the stuck reader threads are left behind).
    let wait = |rx: std::sync::mpsc::Receiver<String>| {
        rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|e| match e {
                std::sync::mpsc::RecvTimeoutError::Timeout => timed_out(),
                std::sync::mpsc::RecvTimeoutError::Disconnected => String::new(),
            })
    };
    let (out, err) = (wait(out), wait(err));
    if let (Err(e), _) | (_, Err(e)) = (&out, &err)
        && !e.is_empty()
    {
        return Err(e.clone());
    }
    Ok((
        status.code().unwrap_or(-1),
        out.unwrap_or_default(),
        err.unwrap_or_default(),
    ))
}

/// `structured_answer`: a `--output-format json` envelope -> its structured_output as JSON text ("" when none);
/// anything else (a stub's plain answer) as is.
fn structured_answer(out: &str) -> String {
    match serde_json::from_str::<Value>(out) {
        Ok(Value::Object(env)) if env.get("type").and_then(Value::as_str) == Some("result") => {
            match env.get("structured_output") {
                Some(so @ Value::Object(_)) => dumps(so, Style::UTF8),
                _ => String::new(),
            }
        }
        _ => out.to_string(),
    }
}

/// `parse_object`: the JSON object between the first `{` and the last `}`, holding a list under `key`.
fn parse_object(text: &str, key: &str) -> Option<Value> {
    let (start, end) = (text.find('{')?, text.rfind('}')?);
    if end <= start {
        return None;
    }
    let obj: Value = serde_json::from_str(&text[start..=end]).ok()?;
    matches!(obj.get(key), Some(Value::Array(_))).then_some(obj)
}

impl Model for CliModel<'_> {
    fn ask(&self, prompt: &str, schema: &Value, key: &str) -> Result<Value, String> {
        let out = call_model(self.cfg, prompt, model_argv(&self.cfg.model, schema));
        let obj = (!out.is_empty())
            .then(|| parse_object(&structured_answer(&out), key))
            .flatten();
        obj.ok_or_else(|| {
            let msg = format!("model-error: no JSON object with '{key}'");
            eprintln!("learn: {msg}");
            msg
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_child_holding_the_pipes_cannot_outlast_the_deadline() {
        let argv: Vec<String> = ["/bin/sh", "-c", "sleep 30 & echo {}"]
            .map(String::from)
            .into();
        let started = Instant::now();
        let r = run_with_timeout(
            &argv,
            std::path::Path::new("/"),
            "",
            Duration::from_millis(600),
        );
        assert!(started.elapsed() < Duration::from_secs(10));
        assert!(r.unwrap_err().contains("timed out after 0 seconds"));
        let ok = run_with_timeout(
            &argv[..2]
                .iter()
                .cloned()
                .chain(["echo hi".into()])
                .collect::<Vec<_>>(),
            std::path::Path::new("/"),
            "",
            Duration::from_secs(5),
        );
        assert_eq!(ok.unwrap(), (0, "hi\n".into(), String::new()));
    }

    #[test]
    fn argv_has_compact_schema_and_no_tools() {
        let argv = model_argv("haiku", &json!({"type": "object", "required": ["facts"]}));
        let line = argv.join(" ");
        assert!(line.starts_with("claude -p --strict-mcp-config --setting-sources project --permission-mode default --model haiku --tools  --json-schema {\"type\":\"object\",\"required\":[\"facts\"]} --output-format json --no-session-persistence"));
    }

    #[test]
    fn parse_object_needs_a_list_under_key() {
        assert!(parse_object("x {\"facts\": []} y", "facts").is_some());
        assert!(parse_object("{\"facts\": 1}", "facts").is_none());
        assert!(parse_object("} {", "facts").is_none());
        assert!(parse_object("```json\n{\"facts\": [1]}\n```", "facts").is_some());
    }

    #[test]
    fn envelope_unwraps_structured_output() {
        let env = r#"{"type": "result", "structured_output": {"facts": []}}"#;
        assert_eq!(structured_answer(env), "{\"facts\": []}");
        assert_eq!(structured_answer(r#"{"type": "result"}"#), "");
        assert_eq!(structured_answer("plain {\"a\": 1}"), "plain {\"a\": 1}");
    }
}
