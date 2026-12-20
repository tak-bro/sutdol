mod hint;
mod scan;

use std::process::ExitCode;

const USAGE: &str = "usage: sutdol [--version | --help]\n       sutdol local [run] [--today YYYY-MM-DD] [--days N]\n       sutdol local init | local hook [--codex] | local impact | impact\n       sutdol scan [--today YYYY-MM-DD] [--days N] [--details | --rules]\n       sutdol demo               (offline A/B examples)\n       sutdol retain [--today YYYY-MM-DD] [--days N] [--rebuild]\n       sutdol consolidate | judge | status\n       sutdol run [--today YYYY-MM-DD] [--days N] [--strict]\n       sutdol hook [--codex]      (an agent hook: JSON payload on stdin)\n       sutdol init | doctor       (what to paste where; what is missing)";

/// `sutdol --help`: what each command does, whether it writes, and what the exit codes mean. A caller picks a
/// command from this text alone, so every command has a line here (scripts/agent-score.sh select checks that).
const HELP: &str = "\
A/B-tested memory for coding agents. Contract for callers: docs/agent-contract.md

Read only (write nothing):
  scan [--today YYYY-MM-DD] [--days N] [--details | --rules]
                 rank the failures that recur in local transcripts; no model, no state
  status         counts by stage and the lessons under test
  impact         how often a mistake recurs with a lesson shown and hidden
  doctor         check each prerequisite; exit 1 when a line starts with fail
  demo           offline A/B examples from synthetic counts
  init           print the hook settings and a daily schedule to paste

Write state under LEARN_STATE_DIR (safe to run again):
  run [--today YYYY-MM-DD] [--days N] [--strict]
                 retain, consolidate and judge, once each, always in that order
  retain [--today YYYY-MM-DD] [--days N] [--rebuild]
                 read transcripts into events and facts; calls the model
  consolidate    turn new facts into one-line lessons; calls the model
  judge          score the trials; land winners in MEMORY.md or a draft pull request
  local [run] [--today YYYY-MM-DD] [--days N]
                 the same loop with fixed advice and no model, in LEARN_STATE_DIR/local
  local init | local impact
                 init and impact for the local loop

Inside an agent session:
  hook [--codex] show or hold out lessons for the JSON payload on stdin; records what it showed;
                 prints one JSON line or nothing and always exits 0
  local hook [--codex]
                 the hook for the local loop

Exit codes: 0 done, 1 failed while running, 2 usage error.
After exit 1 or 2, stderr ends with a fix: line (what to change) and a retry: line (whether running again
gives another answer). run exits 0 even when a stage failed: use run --strict to get exit 1 and a partial:
line naming each stage's result.";

/// learn.py's flags (`--today`, `--days`, `--rebuild`), parsed like its argparse.
#[derive(Debug, Default, Clone, PartialEq)]
struct Flags {
    today: Option<String>,
    days: Option<i64>,
    rebuild: bool,
}

fn parse_flags(cmd: &str, args: &[String]) -> Result<Flags, String> {
    let takes_range = matches!(cmd, "retain" | "run" | "scan");
    let mut flags = Flags::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) if arg.starts_with("--") => (n, Some(v.to_string())),
            _ => (arg.as_str(), None),
        };
        let mut value = || {
            inline
                .clone()
                .or_else(|| it.next().cloned())
                .ok_or(format!("{name}: expected one argument"))
        };
        match name {
            "--today" if takes_range => flags.today = Some(value()?),
            "--days" if takes_range => {
                let v = value()?;
                flags.days = Some(
                    v.parse()
                        .map_err(|_| format!("--days: invalid int value: '{v}'"))?,
                );
            }
            "--rebuild" if cmd == "retain" => flags.rebuild = true,
            _ => return Err(format!("unrecognized arguments: {arg}")),
        }
    }
    Ok(flags)
}

/// Where `--strict` stands as a flag of its own. A `--strict` in the place of a `--today` or `--days` value is
/// that value, so the command stays the usage error it would be without `--strict`.
fn strict_at(args: &[String]) -> Option<usize> {
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--strict" => return Some(i),
            "--today" | "--days" => i += 2,
            _ => i += 1,
        }
    }
    None
}

fn flags_of(args: &[String]) -> Flags {
    parse_flags("retain", args).expect("flags were validated")
}

type StepResult = Result<(), String>;

/// How one stage of `run` ended. `run --strict` reports it; plain `run` only tells Ok from Err.
#[derive(Debug, Clone, PartialEq)]
enum Stage {
    Done,
    /// This host is not the lane runner: the stage did nothing, by configuration.
    Skipped,
    /// The stage finished, but this many model calls gave no usable answer.
    Degraded(usize),
    /// retain finished, but this many days of the window had transcripts it could not read; the second number is
    /// the model calls that gave no answer on the days it did read.
    Unread(usize, usize),
    /// judge finished, but this many winning lessons could not be written or proposed in this run.
    Landing(usize),
    /// judge finished, but the history of failed landings could not be read, so a failed landing cannot be ruled out.
    Unchecked,
}

/// What `run --strict` says about the three stages.
#[derive(Debug, PartialEq)]
struct Summary {
    /// The `partial:` line.
    line: String,
    /// A stage failed or was degraded: exit 1.
    bad: bool,
    /// Every stage did all its work: nothing to say.
    complete: bool,
}

fn strict_summary(results: &[(&str, Result<Stage, String>)]) -> Summary {
    let words: Vec<String> = results
        .iter()
        .map(|(name, r)| match r {
            Ok(Stage::Done) => format!("{name} ok"),
            Ok(Stage::Skipped) => format!("{name} skipped"),
            Ok(Stage::Degraded(n)) => format!("{name} degraded (model errors {n})"),
            Ok(Stage::Unread(n, 0)) => format!("{name} incomplete (days unread {n})"),
            Ok(Stage::Landing(n)) => format!("{name} incomplete (landings failed {n})"),
            Ok(Stage::Unchecked) => format!("{name} unchecked (landing history unreadable)"),
            Ok(Stage::Unread(n, m)) => {
                format!("{name} incomplete (days unread {n}, model errors {m})")
            }
            Err(_) => format!("{name} failed"),
        })
        .collect();
    Summary {
        line: format!("partial: {}", words.join(", ")),
        bad: results
            .iter()
            .any(|(_, r)| !matches!(r, Ok(Stage::Done | Stage::Skipped))),
        complete: results.iter().all(|(_, r)| *r == Ok(Stage::Done)),
    }
}

/// The transcript sources `SUTDOL_SOURCES` lists, always in the order claude, codex, pi.
fn composite_source(cfg: &sutdol_core::config::Config) -> sutdol_core::source::Composite {
    use sutdol_core::source::{
        Composite, TranscriptSource, claude_code::ClaudeCode, codex::Codex, pi::Pi,
    };
    let listed = |name: &str| cfg.sources.iter().any(|s| s == name);
    let mut sources: Vec<Box<dyn TranscriptSource>> = Vec::new();
    if listed("claude") {
        sources.push(Box::new(ClaudeCode::new(&cfg.projects_dir)));
    }
    if listed("codex") {
        sources.push(Box::new(Codex::new(&cfg.codex_dir)));
    }
    if listed("pi") {
        sources.push(Box::new(Pi::new(&cfg.pi_dir)));
    }
    Composite::new(sources)
}

/// learn.py `cmd_retain`.
fn retain_step(flags: &Flags) -> Result<Stage, String> {
    let cfg = sutdol_core::config::Config::from_env();
    let source = composite_source(&cfg);
    let days = flags.days.unwrap_or(3);
    let model = sutdol_core::model::CliModel::new(&cfg);
    sutdol_core::retain::run(
        &cfg,
        &source,
        &model,
        flags.today.as_deref(),
        days,
        flags.rebuild,
    )
    .map(|r| match r {
        None => Stage::Skipped,
        Some(report) if report.unread > 0 => Stage::Unread(report.unread, report.model_failed),
        Some(report) if report.model_failed > 0 => Stage::Degraded(report.model_failed),
        Some(_) => Stage::Done,
    })
    .map_err(|e| e.to_string())
}

/// learn.py `cmd_consolidate`.
fn consolidate_step() -> Result<Stage, String> {
    let cfg = sutdol_core::config::Config::from_env();
    let model = sutdol_core::model::CliModel::new(&cfg);
    sutdol_core::consolidate::run(&cfg, &model)
        .map(|r| match r {
            None => Stage::Skipped,
            Some(report) if report.failed > 0 => Stage::Degraded(report.failed),
            Some(_) => Stage::Done,
        })
        .map_err(|e| e.to_string())
}

/// learn.py `cmd_judge`.
fn judge_step() -> Result<Stage, String> {
    let cfg = sutdol_core::config::Config::from_env();
    let failures = || sutdol_core::status::landing_failures(&cfg.state_dir);
    let before = failures();
    sutdol_core::judge::run(&cfg)
        .map(|r| match (r, before, failures()) {
            (None, ..) => Stage::Skipped,
            (Some(_), Ok(before), Ok(after)) if after > before => {
                Stage::Landing(usize::try_from(after - before).unwrap_or(usize::MAX))
            }
            (Some(_), Ok(_), Ok(_)) => Stage::Done,
            // the count could not be read: never report that as "nothing failed"
            (Some(_), ..) => Stage::Unchecked,
        })
        .map_err(|e| e.to_string())
}

/// A lone step errors out with exit 1 like Python's traceback.
fn single(name: &str, r: StepResult, state_dir: &std::path::Path) -> ExitCode {
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("sutdol: {name} failed: {e}");
            hint::failure(&e, state_dir);
            ExitCode::from(1)
        }
    }
}

/// learn.py `cmd_run`: a failing step is reported on stderr and the next one still runs; always exit 0.
/// `--strict` (not in learn.py) keeps all of that and then exits 1 when a stage failed or was degraded, after a
/// `partial:` line naming each stage's result and the usual `fix:` and `retry:`.
fn run(flags: &Flags, strict: bool) -> ExitCode {
    let steps: [(&str, Result<Stage, String>); 3] = [
        (
            "retain",
            retain_step(&Flags {
                rebuild: false,
                ..flags.clone()
            }),
        ),
        ("consolidate", consolidate_step()),
        ("judge", judge_step()),
    ];
    for (name, r) in &steps {
        if let Err(e) = r {
            eprintln!("self-improve: {name} failed: Error: {e}");
        }
    }
    let summary = strict_summary(&steps);
    if !strict || summary.complete {
        return ExitCode::SUCCESS;
    }
    // a skipped stage is not a failure, but the caller must be able to tell "nothing ran" from "all done"
    eprintln!("{}", summary.line);
    if !summary.bad {
        return ExitCode::SUCCESS;
    }
    let state_dir = sutdol_core::config::Config::from_env().state_dir;
    // one fix: and retry: pair per kind of trouble, so a second cause is never hidden behind the first
    let any = |want: fn(&Stage) -> bool| steps.iter().any(|(_, r)| r.as_ref().is_ok_and(want));
    if any(|s| matches!(s, Stage::Unread(..))) {
        hint::unread();
    }
    if any(|s| matches!(s, Stage::Degraded(1..) | Stage::Unread(_, 1..))) {
        hint::model();
    }
    if any(|s| matches!(s, Stage::Landing(_))) {
        hint::landing();
    }
    if any(|s| matches!(s, Stage::Unchecked)) {
        hint::failure("landing history unreadable", &state_dir);
    }
    if let Some(e) = steps.iter().find_map(|(_, r)| r.as_ref().err()) {
        hint::failure(e, &state_dir);
    }
    ExitCode::from(1)
}

/// learn.py `cmd_status`: read-only, no runner check.
fn status() -> ExitCode {
    let cfg = sutdol_core::config::Config::from_env();
    match sutdol_core::status::render(&cfg) {
        Ok(text) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("sutdol: status failed: {e}");
            hint::failure(&e.to_string(), &cfg.state_dir);
            ExitCode::from(1)
        }
    }
}

/// `sutdol hook [--codex]`: the recall hook. Always exit 0, with the hook's JSON line or nothing on stdout.
fn hook(args: &[String], cfg: &sutdol_core::config::Config) -> ExitCode {
    use std::io::Read;
    // a panic inside the hook is caught and turns into no output; keep the default panic message off the agent's stderr
    std::panic::set_hook(Box::new(|_| {}));
    let mut stdin = Vec::new();
    if std::io::stdin().read_to_end(&mut stdin).is_ok() {
        let codex = args == ["--codex"];
        let now = sutdol_core::clock::utc_now();
        let out = sutdol_core::hook::run(&stdin, codex, &cfg.state_dir, &cfg.codex_dir, now);
        if !out.is_empty() {
            println!("{out}");
        }
    }
    ExitCode::SUCCESS
}

/// `sutdol init`: the hook settings and a daily schedule for this binary, printed (nothing written).
fn init(cfg: &sutdol_core::config::Config, local: bool) -> ExitCode {
    let bin = std::env::current_exe().map_or_else(
        |_| "sutdol".to_string(),
        |p| p.to_string_lossy().into_owned(),
    );
    let path = std::env::var("PATH").unwrap_or_default();
    let render = if local {
        sutdol_core::setup::local_init_text
    } else {
        sutdol_core::setup::init_text
    };
    print!("{}", render(&bin, &cfg.state_dir, &path));
    ExitCode::SUCCESS
}

/// `sutdol doctor`: one `ok|warn|fail <check> — <detail>` line per prerequisite; exit 1 when one fails.
fn doctor() -> ExitCode {
    let cfg = sutdol_core::config::Config::from_env();
    let home = std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default());
    let path = std::env::var("PATH").unwrap_or_default();
    let checks = sutdol_core::setup::doctor(&cfg, &home, &path);
    for c in &checks {
        println!("{:<4} {} — {}", c.level, c.name, c.detail);
    }
    if checks.iter().any(|c| c.level == "fail") {
        hint::doctor();
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn local(args: &[String]) -> ExitCode {
    let mut cfg = scan::source_config();
    cfg.state_dir.push("local");
    // A local hook must never follow a link back into the model-driven trial state.
    if sutdol_core::judge::local::linked_state(&cfg) {
        if args.first().is_some_and(|arg| arg == "hook") {
            return ExitCode::SUCCESS;
        }
        eprintln!("sutdol local: refusing linked local state");
        hint::failure("refusing linked local state", &cfg.state_dir);
        return ExitCode::FAILURE;
    }
    match args.first().map(String::as_str) {
        Some("hook") => return hook(&args[1..], &cfg),
        Some("init") if args.len() == 1 => return init(&cfg, true),
        Some("impact") if args.len() == 1 => return impact(&cfg),
        _ => {}
    }
    let range = if args.first().is_some_and(|v| v == "run") {
        &args[1..]
    } else {
        args
    };
    let days = match scan::window(range) {
        Ok(days) => days,
        Err(e) => {
            eprintln!("sutdol local: {e}\n{USAGE}");
            hint::usage();
            return ExitCode::from(2);
        }
    };
    let roots = [
        ("claude", &cfg.projects_dir),
        ("codex", &cfg.codex_dir),
        ("pi", &cfg.pi_dir),
    ];
    let selected: Vec<_> = roots
        .iter()
        .filter(|(name, _)| cfg.sources.iter().any(|s| s == name))
        .collect();
    if !selected.iter().any(|(_, dir)| dir.is_dir())
        || (std::env::var("SUTDOL_SOURCES").is_ok_and(|s| !s.trim().is_empty())
            && selected.iter().any(|(_, dir)| !dir.is_dir()))
    {
        eprintln!(
            "sutdol local: missing transcript directory. Check SUTDOL_SOURCES and agent paths."
        );
        hint::no_transcripts();
        return ExitCode::FAILURE;
    }
    let source = composite_source(&cfg);
    single(
        "local",
        sutdol_core::judge::local::run(&cfg, &source, &days).map_err(|e| e.to_string()),
        &cfg.state_dir,
    )
}

fn impact(cfg: &sutdol_core::config::Config) -> ExitCode {
    single(
        "impact",
        sutdol_core::judge::impact(cfg).map_err(|e| e.to_string()),
        &cfg.state_dir,
    )
}

fn main() -> ExitCode {
    use sutdol_core::config::Config;
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("local") => local(&args[1..]),
        Some("impact") if args.len() == 1 => impact(&Config::from_env()),
        Some("scan") => scan::run(&args[1..]),
        Some("demo") if args.len() == 1 => {
            sutdol_core::judge::demo();
            ExitCode::SUCCESS
        }
        Some("hook") => hook(&args[1..], &Config::from_env()),
        Some("init") if args.len() == 1 => init(&Config::from_env(), false),
        Some("doctor") if args.len() == 1 => doctor(),
        Some("--version" | "-V") => {
            println!("sutdol {}", sutdol_core::VERSION);
            ExitCode::SUCCESS
        }
        None => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Some("--help" | "-h") => {
            println!("sutdol {}\n{HELP}", sutdol_core::VERSION);
            ExitCode::SUCCESS
        }
        Some(cmd @ ("retain" | "consolidate" | "judge" | "run" | "status")) => {
            // `--strict` belongs to `run` alone and is not one of learn.py's flags, so it is taken out first
            let mut args = args.clone();
            let at = (cmd == "run").then(|| strict_at(&args[1..])).flatten();
            let strict = at.is_some();
            if let Some(i) = at {
                args.remove(i + 1);
            }
            if let Err(e) = parse_flags(cmd, &args[1..]) {
                eprintln!("sutdol {cmd}: error: {e}\n{USAGE}");
                hint::usage();
                return ExitCode::from(2);
            }
            let state = Config::from_env().state_dir;
            match cmd {
                "retain" => single(
                    "retain",
                    retain_step(&flags_of(&args[1..])).map(drop),
                    &state,
                ),
                "consolidate" => single("consolidate", consolidate_step().map(drop), &state),
                "judge" => single("judge", judge_step().map(drop), &state),
                "run" => run(&flags_of(&args[1..]), strict),
                _ => status(),
            }
        }
        Some(other) => {
            eprintln!("sutdol: unknown argument: {other}\n{USAGE}");
            hint::usage();
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(a: &[&str]) -> Vec<String> {
        a.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn retain_flags() {
        let f = parse_flags(
            "retain",
            &s(&["--today", "2026-11-08", "--days=5", "--rebuild"]),
        )
        .unwrap();
        assert_eq!(
            f,
            Flags {
                today: Some("2026-11-08".into()),
                days: Some(5),
                rebuild: true
            }
        );
    }

    #[test]
    fn strict_summary_names_every_stage_and_flags_failures_and_model_errors() {
        let ok = [
            ("retain", Ok(Stage::Done)),
            ("consolidate", Ok(Stage::Skipped)),
            ("judge", Ok(Stage::Done)),
        ];
        assert_eq!(
            strict_summary(&ok),
            Summary {
                line: "partial: retain ok, consolidate skipped, judge ok".into(),
                bad: false,
                complete: false, // a skipped stage is reported, though it does not fail the run
            }
        );
        assert!(strict_summary(&ok[..1]).complete);
        let degraded = [
            ("retain", Ok(Stage::Done)),
            ("consolidate", Ok(Stage::Degraded(2))),
            ("judge", Err("boom".to_string())),
        ];
        assert_eq!(
            strict_summary(&degraded),
            Summary {
                line: "partial: retain ok, consolidate degraded (model errors 2), judge failed"
                    .into(),
                bad: true,
                complete: false,
            }
        );
        // model errors alone are enough: the run did not do all its work
        assert!(strict_summary(&degraded[..2]).bad);
        assert_eq!(
            strict_summary(&[("judge", Ok(Stage::Landing(1)))]),
            Summary {
                line: "partial: judge incomplete (landings failed 1)".into(),
                bad: true,
                complete: false,
            }
        );
        let unchecked = strict_summary(&[("judge", Ok(Stage::Unchecked))]);
        assert_eq!(
            unchecked.line,
            "partial: judge unchecked (landing history unreadable)"
        );
        assert!(
            unchecked.bad,
            "an unreadable history is never \"nothing failed\""
        );
        // both at once: neither number hides the other
        assert_eq!(
            strict_summary(&[("retain", Ok(Stage::Unread(2, 1)))]).line,
            "partial: retain incomplete (days unread 2, model errors 1)"
        );
        let unread = [("retain", Ok(Stage::Unread(3, 0)))];
        assert_eq!(
            strict_summary(&unread),
            Summary {
                line: "partial: retain incomplete (days unread 3)".into(),
                bad: true,
                complete: false,
            }
        );
    }

    #[test]
    fn strict_is_a_flag_only_where_a_flag_can_stand() {
        assert_eq!(strict_at(&s(&["--strict"])), Some(0));
        assert_eq!(
            strict_at(&s(&["--today", "2026-11-08", "--strict", "--days", "3"])),
            Some(2)
        );
        assert_eq!(strict_at(&s(&["--days=3", "--strict"])), Some(1));
        // here it is the value --today is missing: the command must stay a usage error
        assert_eq!(strict_at(&s(&["--today", "--strict", "2026-11-08"])), None);
        assert!(parse_flags("run", &s(&["--today", "--strict", "2026-11-08"])).is_err());
        assert_eq!(strict_at(&s(&["--days", "--strict"])), None);
        assert_eq!(strict_at(&s(&[])), None);
    }

    #[test]
    fn run_has_no_rebuild_and_judge_no_flags() {
        assert!(parse_flags("run", &s(&["--rebuild"])).is_err());
        assert!(parse_flags("judge", &s(&["--days", "1"])).is_err());
        assert!(parse_flags("retain", &s(&["--days", "x"])).is_err());
    }
}
