//! Ports learn.py `call_context`, `SessionWalk`, `walk_days` (event side), `finished_days` and the events/days half of
//! `cmd_retain` (facts come from `facts::retain_facts`).

use crate::clock::{day_number, day_string, utc_today};
use crate::config::Config;
use crate::facts::retain_facts;
use crate::human::{HumanTurns, REJECTED, result_text};
use crate::ids::short_id;
use crate::model::Model;
use crate::pyjson::{Style, dumps, py_str, truthy};
use crate::pystr::{clip, compile, found, lstrip, strip, sub_str};
use crate::redact::scrub;
use crate::runner::runner_ok;
use crate::scopes::{bash_program, bash_steps, scope};
use crate::signature::{HOOK, WS, error_line, signature};
use crate::source::{Pending, TranscriptSource, err, os_message};
use crate::store::connect;
use fancy_regex::Regex;
use rusqlite::OptionalExtension;
use serde_json::{Map, Value};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, OnceLock};

const TEXT_MAX: usize = 600; // an event's error text / correction as stored
const CALL_MAX: usize = 300; // the call it answers
/// Walk threads: past 8 a 2.3 GB, 13k-transcript walk got no faster and each thread adds its allocator footprint.
const MAX_WORKERS: usize = 8;
const QUOTE_MAX: usize = 200;
/// A typed turn with fewer distinct steps is no routine worth a skill; past the cap a turn is a whole task.
const STEPS_MIN: usize = 3;
const STEPS_MAX: usize = 20;
/// Inputs never stored: file bodies, edits, scripts, prompts. Only the call's shape (path, pattern, skill) is.
const BODY_KEYS: [&str; 10] = [
    "content",
    "oldText",
    "newText",
    "new_string",
    "old_string",
    "edits",
    "code",
    "prompt",
    "new_source",
    "body",
];

// keep in sync with scripts/diff-learn.sh (the `real` stage drops the same rows from the learn.py side)
const REREAD_NOTICE: &str = "unchanged since you read it (same size and mtime) — use that copy";

/// A Code Mode script's shell commands: the text of each `$\`…\`` template.
static CODE_SHELL: LazyLock<Regex> = LazyLock::new(|| compile(r"\$`([^`]*)`", ""));

static SHELL_ECHO: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"\AShellError: Command failed with exit code \d+:?\s*\z",
        "",
    )
});

/// One stored event row (`events` columns in INSERT order; `tried` stays at its default 0).
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub id: String,
    pub session: String,
    pub project: String,
    pub day: String,
    pub ts: String,
    pub kind: &'static str,
    pub sig: String,
    pub scopes: String,
    pub quote: String,
    pub text: String,
    pub context: String,
    pub human: i64,
}

/// One typed turn's routine (`workflows` columns in INSERT order): its distinct steps in first-use order, never what
/// the person typed. `covered` = the turn was a slash command or called a skill.
#[derive(Debug, Clone, PartialEq)]
pub struct Flow {
    pub id: String,
    pub session: String,
    pub project: String,
    pub day: String,
    pub ts: String,
    pub steps: String,
    pub covered: i64,
}

/// The typed turn being walked.
#[derive(Debug)]
struct OpenTurn {
    n: usize,
    day: String,
    ts: String,
    steps: Vec<String>,
    covered: bool,
}

/// The steps one tool call takes: Bash and Code Mode shell commands by program and subcommand, an MCP tool by name.
/// Built-in file and search tools are no step — every routine uses them.
fn call_steps(name: &str, inp: Option<&Value>) -> Vec<String> {
    let field = |k: &str| inp.and_then(|i| i.get(k)).and_then(Value::as_str);
    match name {
        "Bash" => bash_steps(field("command").unwrap_or("")),
        "REPL" => CODE_SHELL
            .captures_iter(field("code").unwrap_or(""))
            .filter_map(Result::ok)
            .filter_map(|c| c.get(1).map(|m| bash_steps(m.as_str())))
            .flatten()
            .collect(),
        n if n.starts_with("mcp__") => vec![clip(n, 60).to_string()],
        _ => Vec::new(),
    }
}

/// The call a tool result answers, as a short redacted line: a Bash command, else the input's JSON.
pub fn call_context(block: &Value) -> String {
    let empty = Map::new();
    let inp = block
        .get("input")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let name = block.get("name").map_or_else(|| "None".to_string(), py_str);
    let text = match inp.get("command") {
        Some(Value::String(cmd)) if name == "Bash" => cmd.clone(),
        _ => {
            let shape: Map<String, Value> = inp
                .iter()
                .filter(|(k, _)| !BODY_KEYS.contains(&k.as_str()))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            format!(
                "{name} {}",
                dumps(&Value::Object(shape), Style::UTF8_SORTED)
            )
        }
    };
    clip(strip(&scrub(&sub_str(&WS, &text, " "))), CALL_MAX).to_string()
}

/// self-improve.py `code_mode_noise`: an error row Code Mode logs that is no mistake of its own.
fn code_mode_noise(tid: &str, text: &str) -> bool {
    (tid.starts_with("repl_") && text.starts_with("File has not been read yet."))
        || (tid.starts_with("repl-error-") && found(&SHELL_ECHO, text))
}

/// Claude Code's re-read guard: reading a file (or a task's output file) again with the same size and mtime answers an
/// error row whose first line says so, under any tool id (Read, Edit's read, a Code Mode read). Nothing failed — the
/// model already holds that copy — so it is no event. Deliberately unlike learn.py: on 2026-12-10..17 these rows were
/// 1,071 of 7,741 error events and became six lessons about a non-failure (docs/design.ko.md "learn loop").
fn reread_notice(text: &str) -> bool {
    text.lines()
        .next()
        .is_some_and(|l| l.contains(REREAD_NOTICE))
}

/// One transcript's rows in order -> its events on the wanted days.
pub struct SessionWalk<'a> {
    session: &'a str,
    project: &'a str,
    days: &'a BTreeSet<String>,
    turns: HumanTurns,
    /// tool_use id -> (tool name, context, bash program); only string ids can be looked up by a `tool_use_id`
    calls: HashMap<String, (String, String, String)>,
    /// the last Skill the model called under the person's current slash command
    skill: Option<String>,
    command: String,
    last_context: String,
    seen: HashSet<String>,
    pub out: Vec<Event>,
    turn: Option<OpenTurn>,
    /// Typed turns with at least STEPS_MIN steps, on the wanted days (complete after `finish`).
    pub flows: Vec<Flow>,
}

impl<'a> SessionWalk<'a> {
    pub fn new(session: &'a str, project: &'a str, days: &'a BTreeSet<String>) -> Self {
        SessionWalk {
            session,
            project,
            days,
            turns: HumanTurns::default(),
            calls: HashMap::new(),
            skill: None,
            command: "-".into(),
            last_context: String::new(),
            seen: HashSet::new(),
            out: Vec::new(),
            turn: None,
            flows: Vec::new(),
        }
    }

    /// Ends the open turn: kept as a flow when it ran a routine on a wanted day.
    fn close_turn(&mut self) {
        let Some(turn) = self.turn.take() else {
            return;
        };
        if turn.steps.len() < STEPS_MIN || !self.days.contains(&turn.day) {
            return;
        }
        let steps = turn.steps.join(" → ");
        self.flows.push(Flow {
            id: short_id(&[self.session, &turn.n.to_string(), "workflow"]),
            session: self.session.into(),
            project: self.project.into(),
            day: turn.day,
            ts: turn.ts,
            steps,
            covered: i64::from(turn.covered),
        });
    }

    /// Call after the last row: closes the last turn.
    pub fn finish(&mut self) {
        self.close_turn();
    }

    fn skills(&self) -> Vec<Option<String>> {
        let command = (self.command != "-").then(|| &self.command[1..]);
        [command, self.skill.as_deref()]
            .into_iter()
            .flatten()
            .map(|n| scope("skill", Some(n)))
            .collect()
    }

    #[allow(clippy::too_many_arguments)] // one event row; the columns are the arguments
    fn add(
        &mut self,
        kind: &'static str,
        key: &str,
        day: &str,
        ts: &str,
        sig: String,
        scopes: Vec<Option<String>>,
        quote: String,
        text: String,
        context: &str,
    ) {
        let id = short_id(&[self.session, key, kind]);
        if !self.seen.insert(id.clone()) {
            return;
        }
        let project = scope("project", Some(self.project));
        let all: BTreeSet<String> = scopes.into_iter().chain([project]).flatten().collect();
        let list = Value::Array(all.into_iter().map(Value::String).collect());
        self.out.push(Event {
            id,
            session: self.session.into(),
            project: self.project.into(),
            day: day.into(),
            ts: ts.into(),
            kind,
            sig,
            scopes: dumps(&list, Style::DEFAULT),
            quote,
            text,
            context: context.into(),
            human: i64::from(self.turns.humans > 0),
        });
    }

    pub fn feed(&mut self, row: &Value) {
        let ts = row.get("timestamp").map_or_else(String::new, py_str);
        let day = clip(&ts, 10).to_string();
        let content = row.get("message").and_then(|m| m.get("content"));
        let kind = row.get("type").and_then(Value::as_str);
        if kind == Some("assistant")
            && let Some(Value::Array(blocks)) = content
        {
            for b in blocks {
                let Some(name) = b.get("name").and_then(Value::as_str) else {
                    continue;
                };
                if b.get("type").and_then(Value::as_str) != Some("tool_use") {
                    continue;
                }
                let ctx = call_context(b);
                let inp = b.get("input").filter(|i| i.is_object());
                let prog = if name == "Bash" {
                    bash_program(inp.and_then(|i| i.get("command")).and_then(Value::as_str))
                } else {
                    String::new()
                };
                if let Some(id) = b.get("id").and_then(Value::as_str) {
                    self.calls
                        .insert(id.into(), (name.into(), ctx.clone(), prog));
                }
                self.last_context = ctx;
                if let Some(turn) = self.turn.as_mut() {
                    turn.covered |= name == "Skill";
                    for step in call_steps(name, inp) {
                        if turn.steps.len() < STEPS_MAX && !turn.steps.contains(&step) {
                            turn.steps.push(step);
                        }
                    }
                }
                if name == "Skill"
                    && let Some(skill) = inp.and_then(|i| i.get("skill")).and_then(Value::as_str)
                {
                    self.skill = Some(skill.into());
                }
            }
        }
        let humans = self.turns.humans;
        let corrections = self.turns.feed(row);
        if self.turns.command != self.command {
            // a new slash command is a new task
            self.command = self.turns.command.clone();
            self.skill = None;
        }
        if self.turns.humans > humans {
            // a typed message opens the next turn; a slash command's turn is the skill's routine
            self.close_turn();
            self.turn = Some(OpenTurn {
                n: self.turns.humans,
                day: day.clone(),
                ts: ts.clone(),
                steps: Vec::new(),
                covered: lstrip(&result_text(content)).starts_with("<command-"),
            });
        }
        if !self.days.contains(&day) {
            return;
        }
        for (sig, _rule, text) in corrections {
            let quote = clip(&scrub(&text), TEXT_MAX).to_string();
            let key = format!(
                "{}{sig}",
                row.get("uuid")
                    .filter(|u| truthy(u))
                    .map_or_else(|| ts.clone(), py_str)
            );
            let (skills, ctx) = (self.skills(), self.last_context.clone());
            self.add(
                "correction",
                &key,
                &day,
                &ts,
                sig,
                skills,
                quote.clone(),
                quote,
                &ctx,
            );
        }
        let (true, Some(Value::Array(blocks))) = (kind == Some("user"), content) else {
            return;
        };
        for b in blocks {
            let errored = b.get("is_error").is_some_and(truthy);
            if b.get("type").and_then(Value::as_str) != Some("tool_result") || !errored {
                continue;
            }
            let tid = b.get("tool_use_id").map_or_else(String::new, py_str);
            let text = result_text(b.get("content"));
            if code_mode_noise(&tid, &text) || reread_notice(&text) || text.starts_with(REJECTED) {
                continue; // a rejected tool use is a correction (HumanTurns), not an error
            }
            let (name, ctx, prog) = self.calls.get(&tid).cloned().unwrap_or_default();
            let line = error_line(&text);
            let hook = HOOK.captures(&line).ok().flatten();
            let mut scopes = self.skills();
            scopes.extend([
                scope("tool", (!name.is_empty()).then_some(name.as_str())),
                scope("bash", Some(&prog)),
                scope(
                    "hook",
                    hook.as_ref().map(|h| h.get(1).map_or("", |m| m.as_str())),
                ),
            ]);
            let quote = clip(&scrub(&line).replacen("exit: ", "", 1), QUOTE_MAX).to_string();
            let key = if tid.is_empty() {
                ts.as_str()
            } else {
                tid.as_str()
            };
            self.add(
                "error",
                key,
                &day,
                &ts,
                signature(&text, &prog),
                scopes,
                quote,
                clip(&scrub(&text), TEXT_MAX).to_string(),
                &ctx,
            );
        }
    }
}

/// Every event on `days` across the transcripts, plus whether the scan was complete. Not complete = no projects dir
/// or a transcript that could not be read: the caller keeps those days open.
pub fn walk_days(
    source: &dyn TranscriptSource,
    days: &BTreeSet<String>,
) -> std::io::Result<(Vec<Event>, bool)> {
    walk_sessions(source, days).map(|(events, _, complete)| (events, complete))
}

/// `walk_days` plus each session's typed-turn routines.
pub fn walk_sessions(
    source: &dyn TranscriptSource,
    days: &BTreeSet<String>,
) -> std::io::Result<(Vec<Event>, Vec<Flow>, bool)> {
    let scan = source.sessions(days)?;
    // Transcripts are walked in parallel, each by one worker; the results go back in listing order, so the events
    // and their order are the same as one walk after another.
    let n = scan.sessions.len();
    let workers = std::thread::available_parallelism()
        .map_or(1, |w| w.get())
        .clamp(1, MAX_WORKERS)
        .min(n.max(1));
    let next = AtomicUsize::new(0);
    let slots: Vec<OnceLock<Option<Walked>>> = (0..n).map(|_| OnceLock::new()).collect();
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(pending) = scan.sessions.get(i) else {
                        break;
                    };
                    let _ = slots[i].set(walk_one(pending, days));
                }
            });
        }
    });
    let (mut events, mut flows) = (Vec::new(), Vec::new());
    let mut complete = scan.complete;
    for slot in slots {
        match slot.into_inner().expect("every transcript is walked") {
            Some((out, turns)) => {
                events.extend(out);
                flows.extend(turns);
            }
            None => complete = false,
        }
    }
    Ok((events, flows, complete))
}

/// One transcript's events and typed-turn routines.
type Walked = (Vec<Event>, Vec<Flow>);

/// One transcript's events and flows; None when it could not be read (reported once, its partial rows dropped).
fn walk_one(pending: &Pending, days: &BTreeSet<String>) -> Option<Walked> {
    let unreadable = |e: std::io::Error| {
        err(&format!(
            "unreadable {} ({})",
            pending.path.display(),
            os_message(&e)
        ));
        None
    };
    let mut session = match pending.open() {
        Ok(None) => return Some((Vec::new(), Vec::new())),
        Ok(Some(s)) => s,
        Err(e) => return unreadable(e),
    };
    let (id, project) = (session.id.clone(), session.project.clone());
    let mut walk = SessionWalk::new(&id, &project, days);
    match session.each_row(|row| walk.feed(row)) {
        Ok(()) => {
            walk.finish();
            Some((walk.out, walk.flows))
        }
        Err(e) => unreadable(e),
    }
}

/// `[today - k days for k in range(n, 0, -1)]`: the finished days, oldest first, today excluded.
pub fn finished_days(today: Option<&str>, n: i64) -> Result<Vec<String>, String> {
    let today = match today {
        Some(t) => day_number(t).ok_or_else(|| format!("Invalid isoformat string: '{t}'"))?,
        None => day_number(&utc_today()).expect("utc_today is a date"),
    };
    Ok((1..=n).rev().map(|k| day_string(today - k)).collect())
}

/// What a retain run changed.
#[derive(Debug, PartialEq)]
pub struct Report {
    pub added: usize,
    pub kept: usize,
    pub days: Vec<String>,
    /// Days of the window whose transcripts were not all read: they stay open and the next run walks them again.
    pub unread: usize,
    /// Days whose facts are still missing because the model gave no answer.
    pub model_failed: usize,
}

/// `cmd_retain`. `Ok(None)` = this host is not the lane runner (nothing happens).
pub fn run(
    cfg: &Config,
    source: &dyn TranscriptSource,
    model: &dyn Model,
    today: Option<&str>,
    n: i64,
    rebuild: bool,
) -> Result<Option<Report>, Box<dyn std::error::Error>> {
    if !runner_ok(cfg.lane_runner.as_deref()) {
        return Ok(None);
    }
    let days = finished_days(today, n)?;
    let mut con = connect(&cfg.state_dir)?;
    let done: HashMap<String, bool> = con
        .prepare("SELECT day, events_done FROM days")?
        .query_map([], |r| {
            Ok((
                r.get("day")?,
                r.get::<_, Option<i64>>("events_done")?.unwrap_or(0) != 0,
            ))
        })?
        .collect::<Result<_, _>>()?;
    let walk: BTreeSet<String> = days
        .iter()
        .filter(|d| rebuild || !done.get(*d).copied().unwrap_or(false))
        .cloned()
        .collect();
    let mut added = 0;
    if !walk.is_empty() {
        let (events, flows, complete) = walk_sessions(source, &walk)?;
        let tx = con.transaction()?;
        if rebuild {
            for d in &walk {
                tx.execute("UPDATE days SET events_done=0 WHERE day=?", [d])?;
            }
        }
        for e in &events {
            let inserted = tx.execute(
                "INSERT OR IGNORE INTO events (id, session, project, day, ts, kind, sig, scopes, quote, text, context, human) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                rusqlite::params![e.id, e.session, e.project, e.day, e.ts, e.kind, e.sig, e.scopes, e.quote, e.text, e.context, e.human],
            )?;
            added += inserted;
            if inserted > 0 && done.contains_key(&e.day) {
                tx.execute("UPDATE days SET facts_done=0 WHERE day=?", [&e.day])?;
            }
        }
        for f in &flows {
            tx.execute(
                "INSERT OR IGNORE INTO workflows (id, session, project, day, ts, steps, covered) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                rusqlite::params![f.id, f.session, f.project, f.day, f.ts, f.steps, f.covered],
            )?;
        }
        if complete {
            for d in &walk {
                tx.execute("INSERT INTO days (day, events_done) VALUES (?, 1) ON CONFLICT(day) DO UPDATE SET events_done = 1", [d])?;
            }
        }
        tx.commit()?;
    }
    let (mut kept, mut model_failed) = (0, 0);
    let mut unread: Vec<&str> = Vec::new();
    for d in &days {
        let row: Option<(i64, i64)> = con
            .query_row(
                "SELECT events_done, facts_done FROM days WHERE day = ?",
                [d],
                |r| {
                    Ok((
                        r.get::<_, Option<i64>>(0)?.unwrap_or(0),
                        r.get::<_, Option<i64>>(1)?.unwrap_or(0),
                    ))
                },
            )
            .optional()?;
        if !matches!(row, Some((done, _)) if done != 0) {
            unread.push(d);
        }
        if !matches!(row, Some((done, 0)) if done != 0) {
            continue; // facts wait for a complete walk
        }
        let (n, ok) = retain_facts(&mut con, model, d)?;
        kept += n;
        if ok {
            con.execute("UPDATE days SET facts_done = 1 WHERE day = ?", [d])?;
        } else {
            model_failed += 1;
        }
    }
    // Said on the line a daily log keeps: "facts +0" alone looks the same as a day with nothing to learn.
    let waiting = if unread.is_empty() {
        String::new()
    } else {
        format!(
            " · no facts until every transcript can be read: {}",
            unread.join(", ")
        )
    };
    println!(
        "retain: events +{added}, facts +{kept} ({}){waiting}",
        days.join(", ")
    );
    Ok(Some(Report {
        added,
        kept,
        unread: unread.len(),
        days,
        model_failed,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A source with one good transcript and one that opens but fails on the first read (a directory handle).
    struct Failing(std::path::PathBuf, std::path::PathBuf);

    impl TranscriptSource for Failing {
        fn sessions(&self, _: &BTreeSet<String>) -> std::io::Result<crate::source::Scan> {
            let open = |path: &std::path::Path| {
                let file = std::fs::File::open(path)?;
                Ok(Some(crate::source::Session::file(
                    "s".into(),
                    "p".into(),
                    file,
                )))
            };
            Ok(crate::source::Scan {
                sessions: vec![
                    Pending::new(self.0.clone(), Box::new(open)),
                    Pending::new(self.1.clone(), Box::new(open)),
                ],
                complete: true,
            })
        }
    }

    #[test]
    fn a_transcript_failing_mid_read_gives_no_events_and_keeps_the_day_open() {
        let dir = std::env::temp_dir().join(format!("sutdol-midread-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("broken.jsonl")).unwrap();
        let good = dir.join("good.jsonl");
        let call = json!({"type": "assistant", "timestamp": "2026-11-07T01:00:00Z", "uuid": "a1", "message": {"content": [
            {"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "gh pr list"}}]}});
        let result = json!({"type": "user", "timestamp": "2026-11-07T01:00:01Z", "uuid": "u1", "message": {"content": [
            {"type": "tool_result", "tool_use_id": "t1", "is_error": true, "content": "Exit code 1\nboom"}]}});
        std::fs::write(&good, format!("{call}\n{result}\n")).unwrap();
        let days: BTreeSet<String> = ["2026-11-07".to_string()].into();
        let (alone, ok) = walk_days(&Failing(good.clone(), good.clone()), &days).unwrap();
        assert!(ok);
        assert!(!alone.is_empty(), "the good transcript gives an event");
        let (events, complete) =
            walk_days(&Failing(good, dir.join("broken.jsonl")), &days).unwrap();
        assert!(!complete, "a failed read keeps the day open");
        assert_eq!(
            events.len(),
            alone.len() / 2,
            "only the good transcript's events"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // Expected values: python3 learn.call_context / SessionWalk (Python reference learn.py @ 83eeea20) on the same rows.
    #[test]
    fn call_context_shapes() {
        let bash = json!({"name": "Bash", "input": {"command": "rtk  gh pr view\n12 --token=abc API_KEY=zz"}});
        assert_eq!(
            call_context(&bash),
            "rtk gh pr view 12 --token=abc API_KEY=<redacted>"
        );
        let write = json!({"name": "Write", "input": {"file_path": "/x/한.py", "content": "BODY", "n": 2, "a": [1, "🙂"]}});
        assert_eq!(
            call_context(&write),
            "Write {\"a\": [1, \"🙂\"], \"file_path\": \"/x/한.py\", \"n\": 2}"
        );
        assert_eq!(
            call_context(&json!({"name": "Bash", "input": {"command": 5}})),
            "Bash {\"command\": 5}"
        );
        assert_eq!(call_context(&json!({"name": "Read"})), "Read {}");
        let long = json!({"name": "Bash", "input": {"command": "가".repeat(400)}});
        assert_eq!(call_context(&long).chars().count(), 300);
    }

    #[test]
    fn code_mode_noise_cases() {
        assert!(code_mode_noise(
            "repl_1",
            "File has not been read yet. Read it first"
        ));
        assert!(!code_mode_noise("toolu_1", "File has not been read yet."));
        assert!(code_mode_noise(
            "repl-error-9",
            "ShellError: Command failed with exit code 2:\n "
        ));
        assert!(!code_mode_noise(
            "repl-error-9",
            "ShellError: Command failed with exit code 2: x"
        ));
    }

    #[test]
    fn reread_notice_cases() {
        let tail = " — use that copy. If it is no longer in your context, retry the same Read and it will go through.";
        // the three shapes seen in transcripts: a bare Read, a Code Mode Read error, an edit helper's read
        for text in [
            format!("SKILL.md unchanged since you read it (same size and mtime){tail}"),
            format!(
                "Error: /w/a/SKILL.md: SKILL.md unchanged since you read it (same size and mtime){tail}"
            ),
            format!(
                "Error: edit: /w/T.md: /w/T.md: T.md unchanged since you read it (same size and mtime){tail}"
            ),
        ] {
            assert!(reread_notice(&text), "{text}");
        }
        // a real failure stays an event: other wording, or the phrase only past the first line (quoted output)
        assert!(!reread_notice(
            "File has been modified since read, either by the user or by a linter."
        ));
        assert!(!reread_notice(
            "Exit code 1\nlog: x unchanged since you read it (same size and mtime)"
        ));
        assert!(!reread_notice("unchanged since you read it"));
        // a hook or MCP error that quotes the phrase without the notice's own tail stays an event
        assert!(!reread_notice(
            "hook: x unchanged since you read it (same size and mtime)? retrying"
        ));
    }

    #[test]
    fn finished_days_exclude_today_and_run_oldest_first() {
        assert_eq!(
            finished_days(Some("2026-11-08"), 3).unwrap(),
            ["2026-11-05", "2026-11-06", "2026-11-07"]
        );
        assert!(finished_days(Some("2026-11-08"), 0).unwrap().is_empty());
        assert_eq!(
            finished_days(Some("2026-03-01"), 1).unwrap(),
            ["2026-02-28"]
        );
        assert!(finished_days(Some("nope"), 1).is_err());
    }

    fn rows(items: &[Value]) -> (Vec<Event>, BTreeSet<String>) {
        let days: BTreeSet<String> = ["2026-11-07".to_string()].into();
        let mut walk = SessionWalk::new("sess", "alpha", &days);
        for r in items {
            walk.feed(r);
        }
        (walk.out, days)
    }

    #[test]
    fn errors_and_corrections_become_events() {
        let t = |s: &str| format!("2026-11-07T10:0{s}:00Z");
        let (out, _) = rows(&[
            json!({"type": "assistant", "timestamp": t("1"), "message": {"content": [
                {"type": "tool_use", "id": "b1", "name": "Bash", "input": {"command": "rtk gh pr view 12"}}]}}),
            json!({"type": "user", "timestamp": t("2"), "message": {"content": [
                {"type": "tool_result", "tool_use_id": "b1", "is_error": true, "content": "Exit code 1\nGraphQL: nope 🙂\r\nkey sk-ant-api03-abcdefghijklmnop1234"}]}}),
            // a streamed duplicate, a repl noise row and a rejection are not events
            json!({"type": "user", "timestamp": t("2"), "message": {"content": [
                {"type": "tool_result", "tool_use_id": "b1", "is_error": true, "content": "Exit code 1\nGraphQL: nope"}]}}),
            json!({"type": "user", "timestamp": t("3"), "message": {"content": [
                {"type": "tool_result", "tool_use_id": "repl_1", "is_error": true, "content": "File has not been read yet."}]}}),
            json!({"type": "assistant", "timestamp": t("4"), "uuid": "a", "message": {"content": [{"type": "text", "text": "ok"}]}}),
            json!({"type": "user", "timestamp": t("5"), "uuid": "h1", "origin": {"kind": "human"}, "message": {"content": "아니 그거 말고 🙂"}}),
            json!({"type": "user", "timestamp": "2026-11-06T10:00:00Z", "uuid": "h0", "origin": {"kind": "human"}, "message": {"content": "되돌려"}}),
        ]);
        assert_eq!(out.len(), 2);
        let e = &out[0];
        assert_eq!(
            (e.kind, e.day.as_str(), e.human),
            ("error", "2026-11-07", 0)
        );
        assert_eq!(e.sig, "exit: GraphQL: nope 🙂");
        assert_eq!(e.scopes, "[\"bash:gh\", \"project:alpha\", \"tool:Bash\"]");
        assert_eq!(e.quote, "GraphQL: nope 🙂");
        assert_eq!(e.text, "Exit code 1\nGraphQL: nope 🙂\r\nkey <secret>");
        assert_eq!(e.context, "rtk gh pr view 12");
        assert_eq!(e.id, "5d1868d1173a0fb1");
        let c = &out[1];
        assert_eq!(
            (c.kind, c.human, c.sig.as_str()),
            ("correction", 1, "correction:bash:-")
        );
        assert_eq!(
            c.id,
            short_id(&["sess", "h1correction:bash:-", "correction"])
        );
        assert_eq!(c.context, "rtk gh pr view 12");
    }

    #[test]
    fn a_reread_notice_is_no_event_but_a_stale_write_is() {
        let t = |s: &str| format!("2026-11-07T10:0{s}:00Z");
        let notice = "SKILL.md unchanged since you read it (same size and mtime) — use that copy. If it is no longer in your context, retry the same Read and it will go through.";
        let (out, _) = rows(&[
            json!({"type": "assistant", "timestamp": t("1"), "message": {"content": [
                {"type": "tool_use", "id": "r1", "name": "Read", "input": {"file_path": "/w/SKILL.md"}},
                {"type": "tool_use", "id": "w1", "name": "Write", "input": {"file_path": "/w/SKILL.md"}}]}}),
            json!({"type": "user", "timestamp": t("2"), "message": {"content": [
                {"type": "tool_result", "tool_use_id": "r1", "is_error": true, "content": notice},
                {"type": "tool_result", "tool_use_id": "w1", "is_error": true, "content": "File has been modified since read, either by the user or by a linter. Read it again before attempting to write it."}]}}),
        ]);
        assert_eq!(out.len(), 1, "{out:?}");
        assert_eq!(out[0].context, "Write {\"file_path\": \"/w/SKILL.md\"}");
    }

    struct NoModel;
    impl Model for NoModel {
        fn ask(&self, _: &str, _: &Value, _: &str) -> Result<Value, String> {
            Err("no model".into())
        }
    }

    #[test]
    fn an_unlistable_root_ends_the_run_and_writes_no_day() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = std::env::temp_dir().join(format!("sutdol-noroot-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let root = tmp.join("projects");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o000)).unwrap();
        let host = crate::runner::local_host_name();
        let state = tmp.join("state");
        let cfg = Config::from_lookup(|k| match k {
            "LANE_RUNNER" => Some(host.clone()),
            "LEARN_STATE_DIR" => Some(state.display().to_string()),
            "HOME" => Some("/h".into()),
            _ => None,
        });
        let source = crate::source::claude_code::ClaudeCode::new(&root);
        let res = run(&cfg, &source, &NoModel, Some("2026-11-08"), 3, false);
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(res.is_err());
        let con = connect(&state).unwrap();
        let days: i64 = con
            .query_row("SELECT COUNT(*) FROM days", [], |r| r.get(0))
            .unwrap();
        assert_eq!(days, 0);
        std::fs::remove_dir_all(tmp).unwrap();
    }
}
