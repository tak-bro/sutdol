//! Read-only diagnosis. Only --details may print text derived from transcripts.
use std::collections::{BTreeMap, BTreeSet};
use std::process::ExitCode;
use sutdol_core::{config::Config, redact::scrub, retain};

use super::{USAGE, composite_source, hint, parse_flags};

#[derive(Default)]
struct Evidence<'a> {
    sessions: BTreeSet<&'a str>,
    days: BTreeSet<&'a str>,
    hits: usize,
}

impl<'a> Evidence<'a> {
    fn add(&mut self, e: &'a retain::Event) {
        self.sessions.insert(&e.session);
        self.days.insert(&e.day);
        self.hits += 1;
    }

    fn counts(&self) -> String {
        let count = |n, unit| format!("{n} {unit}{}", if n == 1 { "" } else { "s" });
        format!(
            "{} · {} · {}",
            count(self.sessions.len(), "session"),
            count(self.days.len(), "day"),
            count(self.hits, "event")
        )
    }
}

fn report(events: &[retain::Event], days: &[String], rules: bool, details: bool) {
    let mut patterns = BTreeMap::new();
    let mut advice = BTreeMap::new();
    let mut corrections = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut sessions = BTreeSet::new();
    let mut errors = 0;
    for e in events {
        if !seen.insert(&e.id) {
            continue;
        }
        sessions.insert(&e.session);
        if e.kind == "correction" {
            let action = match e.sig.split(':').nth(1) {
                Some("edit") => "edit",
                Some("bash") => "shell",
                Some("agent") => "delegation",
                Some("reply") => "reply",
                _ => "tool",
            };
            corrections
                .entry(action)
                .or_insert_with(Evidence::default)
                .add(e);
            continue;
        }
        errors += 1;
        patterns
            .entry(e.sig.as_str())
            .or_insert_with(Evidence::default)
            .add(e);
        if let Some((label, rule)) = sutdol_core::judge::local::prevention(&e.sig) {
            advice
                .entry((label, rule))
                .or_insert_with(Evidence::default)
                .add(e);
        }
    }
    let ranked = |ev: &Evidence| std::cmp::Reverse((ev.sessions.len(), ev.days.len(), ev.hits));
    let mut recurring: Vec<_> = advice
        .into_iter()
        .filter(|(_, ev)| ev.sessions.len() >= 2)
        .collect();
    recurring.sort_by_key(|(_, ev)| ranked(ev));
    if !rules {
        let mut repeated: Vec<_> = patterns
            .into_iter()
            .filter(|(_, ev)| ev.sessions.len() >= 2)
            .collect();
        repeated.sort_by_key(|(_, ev)| ranked(ev));
        println!(
            "{} sessions with events · {errors} errors · {} corrections",
            sessions.len(),
            seen.len() - errors
        );
        println!("{} error signatures in multiple sessions", repeated.len());
        if !corrections.is_empty() {
            println!("\nHuman corrections by preceding action");
            for (action, ev) in corrections {
                println!("  {action:<12} {}", ev.counts());
            }
        }
        if details {
            println!("\nRepeated errors · normalized excerpts, review before sharing");
            for (sig, ev) in repeated {
                println!("  {}  {}", ev.counts(), scrub(sig).escape_debug());
            }
        }
        println!("\nRecurring patterns with suggested fixes");
        if days.len() <= 31 && !recurring.is_empty() {
            println!("  ● seen   · absent   (one mark per day, oldest first)");
        }
    }
    if recurring.is_empty() {
        println!("No prevention rules matched across multiple sessions.");
    }
    for ((label, rule), ev) in recurring {
        if rules {
            println!("- {rule} <!-- {label}: {} -->", ev.counts());
        } else {
            let mut calendar = String::new();
            if days.len() <= 31 {
                for day in days {
                    calendar.push(if ev.days.contains(day.as_str()) {
                        '●'
                    } else {
                        '·'
                    });
                }
                calendar.push_str("  ");
            }
            println!("  {calendar}{label} · {}\n    {rule}", ev.counts());
        }
    }
    if !rules {
        if seen.is_empty() {
            println!(
                "No events found. Check SUTDOL_SOURCES and transcript paths, or widen --days."
            );
        }
        println!("\n--rules  Review Markdown for AGENTS.md or CLAUDE.md");
        if !details {
            println!("--details  Inspect all repeated errors locally (may contain private text)");
        }
    }
}

pub(super) fn source_config() -> Config {
    let mut cfg = Config::from_env();
    // Unlike retain, scan has no days to seal. Auto-discover installed agents.
    if std::env::var("SUTDOL_SOURCES")
        .unwrap_or_default()
        .trim()
        .is_empty()
        && std::env::var_os("CLAUDE_PROJECTS_DIR").is_none()
        && matches!(cfg.projects_dir.try_exists(), Ok(false))
    {
        cfg.sources.retain(|name| name != "claude");
    }
    cfg
}

pub(super) fn window(range: &[String]) -> Result<Vec<String>, String> {
    parse_flags("scan", range).and_then(|flags| {
        let n = flags.days.unwrap_or(14);
        if !(1..=365).contains(&n) {
            return Err("--days must be between 1 and 365".into());
        }
        retain::finished_days(flags.today.as_deref(), n)
    })
}

pub(super) fn run(args: &[String]) -> ExitCode {
    let mut range = Vec::new();
    let mut mode = None;
    for arg in args {
        match arg.as_str() {
            "--rules" | "--details" if mode.is_none() => mode = Some(arg.as_str()),
            _ => range.push(arg.clone()),
        }
    }
    let days = window(&range);
    let days = match days {
        Ok(days) => days,
        Err(e) => {
            eprintln!("sutdol scan: {e}\n{USAGE}");
            hint::usage();
            return ExitCode::from(2);
        }
    };
    let cfg = source_config();
    let source = composite_source(&cfg);
    let rules = mode == Some("--rules");
    match retain::walk_days(&source, &days.iter().cloned().collect()) {
        Ok((events, complete)) => {
            if !complete {
                eprintln!("sutdol scan: incomplete input. Check source paths and permissions.");
            }
            if rules && !complete {
                eprintln!("sutdol scan: no rules exported from incomplete input");
                hint::failure("incomplete input", &cfg.state_dir);
                return ExitCode::FAILURE;
            }
            let start = &days[0];
            let end = &days[days.len() - 1];
            if rules {
                println!("## Suggested rules · {start} to {end} UTC\n");
            } else {
                println!(
                    "sutdol scan · {start} to {end} UTC{}",
                    if complete { "" } else { " · INCOMPLETE" }
                );
            }
            report(&events, &days, rules, mode == Some("--details"));
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("sutdol scan: {e}");
            hint::failure(&e.to_string(), &cfg.state_dir);
            ExitCode::FAILURE
        }
    }
}
