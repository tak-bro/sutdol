mod hint;
mod scan;

use std::process::ExitCode;

const USAGE: &str = "usage: sutdol [--version | --help]\n       sutdol local [run] [--today YYYY-MM-DD] [--days N]\n       sutdol local init | local hook [--codex] | local impact | impact\n       sutdol scan [--today YYYY-MM-DD] [--days N] [--details | --rules]\n       sutdol demo               (offline A/B examples)\n       sutdol retain [--today YYYY-MM-DD] [--days N] [--rebuild]\n       sutdol consolidate | judge | status\n       sutdol run [--today YYYY-MM-DD] [--days N]\n       sutdol hook [--codex]      (an agent hook: JSON payload on stdin)\n       sutdol init | doctor       (what to paste where; what is missing)";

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

fn flags_of(args: &[String]) -> Flags {
    parse_flags("retain", args).expect("flags were validated")
}

type StepResult = Result<(), String>;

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
fn retain_step(flags: &Flags) -> StepResult {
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
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// learn.py `cmd_consolidate`.
fn consolidate_step() -> StepResult {
    let cfg = sutdol_core::config::Config::from_env();
    let model = sutdol_core::model::CliModel::new(&cfg);
    sutdol_core::consolidate::run(&cfg, &model)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// learn.py `cmd_judge`.
fn judge_step() -> StepResult {
    let cfg = sutdol_core::config::Config::from_env();
    sutdol_core::judge::run(&cfg)
        .map(|_| ())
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
fn run(flags: &Flags) -> ExitCode {
    let steps: [(&str, StepResult); 3] = [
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
    for (name, r) in steps {
        if let Err(e) = r {
            eprintln!("self-improve: {name} failed: Error: {e}");
        }
    }
    ExitCode::SUCCESS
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
        None | Some("--help" | "-h") => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Some(cmd @ ("retain" | "consolidate" | "judge" | "run" | "status")) => {
            if let Err(e) = parse_flags(cmd, &args[1..]) {
                eprintln!("sutdol {cmd}: error: {e}\n{USAGE}");
                hint::usage();
                return ExitCode::from(2);
            }
            let state = Config::from_env().state_dir;
            match cmd {
                "retain" => single("retain", retain_step(&flags_of(&args[1..])), &state),
                "consolidate" => single("consolidate", consolidate_step(), &state),
                "judge" => single("judge", judge_step(), &state),
                "run" => run(&flags_of(&args[1..])),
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
    fn run_has_no_rebuild_and_judge_no_flags() {
        assert!(parse_flags("run", &s(&["--rebuild"])).is_err());
        assert!(parse_flags("judge", &s(&["--days", "1"])).is_err());
        assert!(parse_flags("retain", &s(&["--days", "x"])).is_err());
    }
}
