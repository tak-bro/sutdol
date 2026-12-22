use std::process::Command;

#[test]
fn demo_runs_every_outcome_without_setup() {
    let out = Command::new(env!("CARGO_BIN_EXE_sutdol"))
        .env_clear()
        .arg("demo")
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("synthetic"));
    let rows: Vec<_> = text
        .lines()
        .filter(|line| line.contains('/'))
        .map(|line| line.split_whitespace().next().unwrap())
        .collect();
    assert_eq!(rows, ["wait", "open", "win", "loss", "guard", "flat"]);
}
