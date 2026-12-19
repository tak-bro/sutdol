//! `sutdol init` (what to paste where, nothing written) and `sutdol doctor` (one line per prerequisite).

use crate::config::Config;
use serde_json::{Value, json};
use std::path::Path;

/// `s` as one shell word.
fn shell_quote(s: &str) -> String {
    if !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-+:@".contains(c))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// `s` as XML text.
fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The hook settings, the Codex hooks file and a daily schedule for the binary at `bin` (its log goes next to the
/// state in `state_dir`), as text to copy.
pub fn init_text(bin: &str, state_dir: &Path) -> String {
    let sh_bin = shell_quote(bin);
    let state = state_dir.to_string_lossy();
    // cron reads a bare % as a newline, quoted or not
    let cron = format!(
        "0 12 * * * mkdir -p {dir} && {sh_bin} run >> {log} 2>&1",
        dir = shell_quote(&state),
        log = shell_quote(&format!("{state}/run.log"))
    )
    .replace('%', "\\%");
    let xml_bin = xml_escape(bin);
    let hook = |args: &str| json!({"type": "command", "command": format!("{sh_bin} hook{args}"), "timeout": 5});
    let claude = json!({"hooks": {
        "UserPromptSubmit": [{"hooks": [hook("")]}],
        "PreToolUse": [{"matcher": "Bash|Skill|Read|Edit|Write|REPL", "hooks": [hook("")]}],
    }});
    let codex = json!({"hooks": {
        "UserPromptSubmit": [{"hooks": [hook(" --codex")]}],
        "PreToolUse": [{"matcher": "^Bash$", "hooks": [hook(" --codex")]}],
    }});
    let pretty = |v: &Value| serde_json::to_string_pretty(v).expect("a json! value serializes");
    format!(
        "sutdol init — connect sutdol to your coding agents. Nothing is written: copy what you use.

## 1. Claude Code

Merge into ~/.claude/settings.json (keep the hooks you already have):

```json
{claude}
```

## 2. Codex CLI (optional)

Merge into ~/.codex/hooks.json, then trust the two hooks in Codex's /hooks:

```json
{codex}
```

## 3. Run it once a day

macOS (launchd): save as ~/Library/LaunchAgents/dev.sutdol.run.plist, then `launchctl load` it:

```xml
<?xml version=\"1.0\" encoding=\"UTF-8\"?>
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">
<plist version=\"1.0\"><dict>
  <key>Label</key><string>dev.sutdol.run</string>
  <key>ProgramArguments</key><array><string>{xml_bin}</string><string>run</string></array>
  <key>StartCalendarInterval</key><dict><key>Hour</key><integer>12</integer><key>Minute</key><integer>0</integer></dict>
</dict></plist>
```

Linux (cron): `crontab -e` and add

```
{cron}
```

## 4. Check

`{sh_bin} doctor`
",
        claude = pretty(&claude),
        codex = pretty(&codex),
    )
}

/// One doctor line: `ok`, `warn` (works, something is missing) or `fail` (sutdol cannot learn).
pub struct Check {
    pub level: &'static str,
    pub name: &'static str,
    pub detail: String,
}

fn check(level: &'static str, name: &'static str, detail: impl Into<String>) -> Check {
    Check {
        level,
        name,
        detail: detail.into(),
    }
}

/// Whether `program` is an executable file on `path` (a PATH-style list).
fn on_path(program: &str, path: &str) -> bool {
    std::env::split_paths(path).any(|d| {
        std::fs::metadata(d.join(program)).is_ok_and(|m| {
            use std::os::unix::fs::PermissionsExt;
            m.is_file() && m.permissions().mode() & 0o111 != 0
        })
    })
}

fn mentions_hook(file: &Path) -> bool {
    // `init` writes "<bin> hook", the bin quoted when it needs it: "…/sutdol hook" or "'…/sutdol' hook"
    std::fs::read_to_string(file).is_ok_and(|t| {
        t.contains("sutdol hook") || t.contains("sutdol' hook") || t.contains("learn-recall")
    })
}

/// Every prerequisite of the learning loop, in the order a new user meets them. `home` and `path` are HOME and PATH.
pub fn doctor(cfg: &Config, home: &Path, path: &str) -> Vec<Check> {
    let mut out = vec![check("ok", "sutdol", format!("version {}", crate::VERSION))];
    let model = match &cfg.model_cmd {
        Some(cmd) => {
            let program = crate::pystr::split(cmd)
                .first()
                .map_or("", |w| *w)
                .to_string();
            let found = if program.contains('/') {
                Path::new(&program).is_file()
            } else {
                on_path(&program, path)
            };
            if found {
                check("ok", "model", format!("IMPROVE_MODEL_CMD = {cmd}"))
            } else {
                check(
                    "warn",
                    "model",
                    format!(
                        "IMPROVE_MODEL_CMD program `{program}` not found (a shell builtin or function is fine)"
                    ),
                )
            }
        }
        None if on_path("claude", path) => {
            check("ok", "model", format!("claude -p --model {}", cfg.model))
        }
        None => check(
            "fail",
            "model",
            "no `claude` on PATH and no IMPROVE_MODEL_CMD: lessons cannot be written",
        ),
    };
    out.push(model);
    let dir = |p: &Path| p.is_dir();
    let mut sources = Vec::new();
    for (name, root) in [
        ("claude", &cfg.projects_dir),
        ("codex", &cfg.codex_dir),
        ("pi", &cfg.pi_dir),
    ] {
        if cfg.sources.iter().any(|s| s == name) && dir(root) {
            sources.push(name);
        }
    }
    out.push(if sources.is_empty() {
        check("fail", "transcripts", "no Claude Code, Codex or pi sessions found (CLAUDE_PROJECTS_DIR, CODEX_SESSIONS_DIR, PI_CODING_AGENT_SESSION_DIR)")
    } else {
        check("ok", "transcripts", sources.join(", "))
    });
    let claude_hook = mentions_hook(&home.join(".claude/settings.json"));
    let codex_hook = mentions_hook(&home.join(".codex/hooks.json"));
    out.push(match (claude_hook, codex_hook) {
        (false, false) => check("warn", "recall hook", "not in ~/.claude/settings.json or ~/.codex/hooks.json: no exposures, so no winner (see `sutdol init`)"),
        (c, x) => check("ok", "recall hook", [("claude", c), ("codex", x)].iter().filter(|p| p.1).map(|p| p.0).collect::<Vec<_>>().join(", ")),
    });
    out.push(if cfg.state_dir.join("learn.db").is_file() {
        check("ok", "state", cfg.state_dir.display().to_string())
    } else {
        check(
            "warn",
            "state",
            format!(
                "no learn.db in {} yet: run `sutdol run`",
                cfg.state_dir.display()
            ),
        )
    });
    out.push(if cfg.state_dir.join("exposures.jsonl").is_file() {
        check("ok", "exposures", "the hook is recording")
    } else {
        check(
            "warn",
            "exposures",
            "none recorded yet: the hook has not shown a lesson",
        )
    });
    out.push(match &cfg.improve_repo {
        Some(repo) if repo.join(".git").exists() => {
            check("ok", "landing checkout", repo.display().to_string())
        }
        Some(repo) => check(
            "warn",
            "landing checkout",
            format!("{} is not a git checkout", repo.display()),
        ),
        None => check(
            "ok",
            "landing checkout",
            "none: project lessons land in MEMORY.md; skill and global-rule PRs are off",
        ),
    });
    if cfg.improve_repo.is_some()
        && !on_path(&cfg.gh_cmd, path)
        && !Path::new(&cfg.gh_cmd).is_file()
    {
        out.push(check(
            "warn",
            "gh",
            format!(
                "`{}` not found: skill and global-rule PRs cannot open",
                cfg.gh_cmd
            ),
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init_json_blocks_parse_and_name_the_binary() {
        let text = init_text("/opt/bin/sutdol", Path::new("/s/learn"));
        let blocks: Vec<&str> = text
            .split("```json\n")
            .skip(1)
            .map(|b| b.split("```").next().unwrap())
            .collect();
        assert_eq!(blocks.len(), 2);
        for b in blocks {
            let v: Value = serde_json::from_str(b).unwrap();
            let cmd = v["hooks"]["UserPromptSubmit"][0]["hooks"][0]["command"]
                .as_str()
                .unwrap();
            assert!(cmd.starts_with("/opt/bin/sutdol hook"), "{cmd}");
            assert!(v["hooks"]["PreToolUse"][0]["matcher"].is_string());
        }
        assert!(text.contains("<string>/opt/bin/sutdol</string><string>run</string>"));
        assert!(text.contains(
            "0 12 * * * mkdir -p /s/learn && /opt/bin/sutdol run >> /s/learn/run.log 2>&1"
        ));
    }

    #[test]
    fn init_quotes_a_binary_path_with_spaces_and_xml_characters() {
        let text = init_text("/Users/A B/bin/sut&dol", Path::new("/h/state dir"));
        let block = text
            .split("```json\n")
            .nth(1)
            .unwrap()
            .split("```")
            .next()
            .unwrap();
        let v: Value = serde_json::from_str(block).unwrap();
        assert_eq!(
            v["hooks"]["UserPromptSubmit"][0]["hooks"][0]["command"],
            "'/Users/A B/bin/sut&dol' hook"
        );
        assert!(text.contains("<string>/Users/A B/bin/sut&amp;dol</string>"));
        assert!(text.contains(
            "mkdir -p '/h/state dir' && '/Users/A B/bin/sut&dol' run >> '/h/state dir/run.log' 2>&1"
        ));
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
        let pct = init_text("/opt/sutdol", Path::new("/h/50%"));
        assert!(
            pct.contains("mkdir -p '/h/50\\%' && /opt/sutdol run >> '/h/50\\%/run.log' 2>&1"),
            "cron % escaped"
        );
    }

    #[test]
    fn doctor_sees_a_hook_installed_with_a_quoted_path() {
        let home = std::env::temp_dir().join(format!("sutdol-doctor-q-{}", std::process::id()));
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        let text = init_text("/Users/A B/bin/sutdol", Path::new("/s"));
        let block = text
            .split("```json\n")
            .nth(1)
            .unwrap()
            .split("```")
            .next()
            .unwrap();
        std::fs::write(home.join(".claude/settings.json"), block).unwrap();
        assert!(mentions_hook(&home.join(".claude/settings.json")));
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn doctor_on_an_empty_home_fails_only_what_blocks_learning() {
        let home = std::env::temp_dir().join(format!("sutdol-doctor-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let h = home.to_string_lossy().into_owned();
        let cfg = Config::from_lookup(|k| (k == "HOME").then(|| h.clone()));
        let checks = doctor(&cfg, &home, "");
        let level = |name: &str| checks.iter().find(|c| c.name == name).map(|c| c.level);
        assert_eq!(level("model"), Some("fail"));
        assert_eq!(level("transcripts"), Some("fail"));
        assert_eq!(level("recall hook"), Some("warn"));
        assert_eq!(level("landing checkout"), Some("ok"));
        std::fs::create_dir_all(home.join(".claude/projects")).unwrap();
        std::fs::write(
            home.join(".claude/settings.json"),
            r#"{"hooks": {"x": "/usr/local/bin/sutdol hook"}}"#,
        )
        .unwrap();
        let cfg = Config::from_lookup(|k| match k {
            "HOME" => Some(h.clone()),
            "IMPROVE_MODEL_CMD" => Some("cat".into()),
            _ => None,
        });
        let checks = doctor(&cfg, &home, "");
        assert!(
            checks.iter().all(|c| c.level != "fail"),
            "{:?}",
            checks.iter().map(|c| (c.name, c.level)).collect::<Vec<_>>()
        );
        std::fs::remove_dir_all(&home).unwrap();
    }
}
