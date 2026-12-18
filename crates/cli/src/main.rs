use std::process::ExitCode;

const USAGE: &str = "usage: sutdol [--version | --help]";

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
        Some(other) => {
            eprintln!("sutdol: unknown argument: {other}\n{USAGE}");
            ExitCode::from(2)
        }
    }
}
