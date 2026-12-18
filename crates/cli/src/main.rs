use std::process::ExitCode;

const USAGE: &str = "usage: sutdol [--version | --help]\n       sutdol retain [--today YYYY-MM-DD] [--days N] [--rebuild]\n       sutdol consolidate | judge | status\n       sutdol run [--today YYYY-MM-DD] [--days N]";

/// learn.py's flags (`--today`, `--days`, `--rebuild`), parsed like its argparse.
#[derive(Debug, Default, PartialEq)]
struct Flags {
    today: Option<String>,
    days: Option<i64>,
    rebuild: bool,
}

fn parse_flags(cmd: &str, args: &[String]) -> Result<Flags, String> {
    let takes_range = matches!(cmd, "retain" | "run");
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

/// learn.py `cmd_retain`: errors exit 1 like Python's traceback.
fn retain(flags: &Flags) -> ExitCode {
    let cfg = sutdol_core::config::Config::from_env();
    let source = sutdol_core::source::claude_code::ClaudeCode::new(&cfg.projects_dir);
    let days = flags.days.unwrap_or(3);
    let model = sutdol_core::model::CliModel::new(&cfg);
    match sutdol_core::retain::run(
        &cfg,
        &source,
        &model,
        flags.today.as_deref(),
        days,
        flags.rebuild,
    ) {
        Ok(_) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("sutdol: retain failed: {e}");
            ExitCode::from(1)
        }
    }
}

/// learn.py `cmd_consolidate`: errors exit 1 like Python's traceback.
fn consolidate() -> ExitCode {
    let cfg = sutdol_core::config::Config::from_env();
    let model = sutdol_core::model::CliModel::new(&cfg);
    match sutdol_core::consolidate::run(&cfg, &model) {
        Ok(_) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("sutdol: consolidate failed: {e}");
            ExitCode::from(1)
        }
    }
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
            ExitCode::from(1)
        }
    }
}

/// learn.py `cmd_judge` (verdicts only until slice 07 adds the acting loop).
fn judge() -> ExitCode {
    let cfg = sutdol_core::config::Config::from_env();
    match sutdol_core::judge::run(&cfg) {
        Ok(_) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("sutdol: judge failed: {e}");
            ExitCode::from(1)
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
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
                return ExitCode::from(2);
            }
            if cmd == "retain" {
                return retain(&flags_of(&args[1..]));
            }
            if cmd == "consolidate" {
                return consolidate();
            }
            if cmd == "judge" {
                return judge();
            }
            if cmd == "status" {
                return status();
            }
            // Ported one slice at a time; the differential harness turns green per stage.
            eprintln!("sutdol: {cmd} not implemented");
            ExitCode::from(2)
        }
        Some(other) => {
            eprintln!("sutdol: unknown argument: {other}\n{USAGE}");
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
