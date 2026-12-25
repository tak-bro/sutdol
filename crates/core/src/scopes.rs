//! The scope names of a call (from learn-recall.py `scope`, `bash_program`, `script_of`): retain and the hook share them, so a
//! stored name is the one the hook looks up. Unlike the Python reference, `bash_program` never takes a keyword, a loop
//! header or a flag for a program.

use crate::pystr::{clip, compile, found, split};
use fancy_regex::Regex;
use std::sync::LazyLock;

const WRAPPERS: [&str; 8] = [
    "rtk", "proxy", "env", "command", "time", "nohup", "exec", "sudo",
];
const SETUP_PROGRAMS: [&str; 11] = [
    "export", "cd", "set", "source", ".", "unset", "local", "pushd", "popd", "true", ":",
];

static ASSIGN: LazyLock<Regex> = LazyLock::new(|| compile(r"^[A-Za-z_]\w*=", ""));
static PROGRAM: LazyLock<Regex> = LazyLock::new(|| compile(r"\A[\w.+][\w.+-]{0,39}\z", ""));
static INTERPRETERS: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"\A(?:python[\d.]*|bash|sh|zsh|node|bun|deno|ruby|perl)\z",
        "",
    )
});
static SCRIPT: LazyLock<Regex> =
    LazyLock::new(|| compile(r"\.(?:py|sh|bash|zsh|js|mjs|cjs|ts|rb|pl)$", ""));
static CE: LazyLock<Regex> = LazyLock::new(|| compile(r"[ce]", ""));
/// A heredoc operator (not `<<<`, not a shift like `1<<2`) and its marker.
static HEREDOC: LazyLock<Regex> =
    LazyLock::new(|| compile(r#"(?<!<)<<-?[ \t]*(['"]?)([A-Za-z_]\w*)\1"#, ""));
static SUB: LazyLock<Regex> = LazyLock::new(|| compile(r"\A[a-z][a-z0-9-]{0,30}\z", ""));

/// Programs that read, print, glue or move files: they say nothing about which routine a turn ran, and between its steps they would
/// split one routine into many signatures.
const NOISE: [&str; 45] = [
    "ls", "cat", "head", "tail", "less", "rg", "grep", "egrep", "find", "fd", "wc", "echo",
    "printf", "pwd", "sed", "awk", "sort", "uniq", "cut", "tr", "jq", "xargs", "sleep", "test",
    "[", "which", "date", "file", "stat", "tee", "diff", "tree", "false", "read", "rm", "mkdir",
    "cp", "mv", "touch", "chmod", "ln", "open", "lsof", "kill", "pkill",
];
/// git subcommands that only look.
const GIT_READ: [&str; 9] = [
    "status",
    "diff",
    "log",
    "show",
    "branch",
    "rev-parse",
    "remote",
    "ls-files",
    "blame",
];
/// Programs whose first word is a subcommand (`git push`, `cargo test`). Any other program's words may be a host, a
/// user or a file, so they never become part of a step — scripts excepted (`team.sh ticket`), see `bash_steps`.
const SUBCOMMANDS: [&str; 30] = [
    "git",
    "gh",
    "cargo",
    "npm",
    "pnpm",
    "yarn",
    "bun",
    "npx",
    "bunx",
    "docker",
    "kubectl",
    "go",
    "uv",
    "pip",
    "pip3",
    "make",
    "just",
    "brew",
    "xcrun",
    "swift",
    "flutter",
    "gradle",
    "gradlew",
    "terraform",
    "aws",
    "gcloud",
    "rustup",
    "deno",
    "tmux",
    "launchctl",
];

/// `scope(kind, name)`: `kind:name` with the name cut to `[A-Za-z0-9_.:-]` and 60 code points; None when it is empty.
pub fn scope(kind: &str, name: Option<&str>) -> Option<String> {
    let kept: String = name
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '-'))
        .collect();
    let name = clip(&kept, 60);
    (!name.is_empty()).then(|| format!("{kind}:{name}"))
}

/// `os.path.basename`.
fn basename(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}

/// `re.split(r"&&|\|\||[;|\n]", cmd)`.
fn segments(cmd: &str) -> Vec<&str> {
    let (mut out, mut start, mut i) = (Vec::new(), 0, 0);
    let b = cmd.as_bytes();
    while i < b.len() {
        let width = match b[i] {
            b'&' if b.get(i + 1) == Some(&b'&') => 2,
            b'|' if b.get(i + 1) == Some(&b'|') => 2,
            b';' | b'|' | b'\n' => 1,
            _ => 0,
        };
        if width == 0 {
            i += 1;
        } else {
            out.push(&cmd[start..i]);
            i += width;
            start = i;
        }
    }
    out.push(&cmd[start..]);
    out
}

/// The program a Bash command runs: the first segment's past VAR=x, wrappers, shell setup and shell syntax (a loop or
/// case header, a keyword, `[[ … ]]`), so `for f in *; do sips …` is `sips`; "" when none reads as one. A flag is
/// never a program, and neither is a word inside an assignment's `$(…)` (`d=$(git rev-parse HEAD)`).
pub fn bash_program(cmd: Option<&str>) -> String {
    for seg in segments(cmd.unwrap_or("")) {
        let mut words = split(seg);
        let skip = words
            .iter()
            .take_while(|w| WRAPPERS.contains(w) || OPENERS.contains(w) || found(&ASSIGN, w))
            .count();
        // `d=$(git rev-parse HEAD)` splits inside the substitution: what follows is its arguments, not a command
        let inside = words[..skip].iter().any(|w| {
            w.matches('(').count() > w.matches(')').count() || w.matches('`').count() % 2 == 1
        });
        words.drain(..skip);
        let Some(first) = words.first() else { continue };
        if inside || HEADERS.contains(first) || KEYWORDS.contains(first) {
            continue;
        }
        let mut name = basename(first.trim_matches(&['\'', '"', '(', ')'][..])).to_string();
        if SETUP_PROGRAMS.contains(&name.as_str()) {
            continue;
        }
        if found(&INTERPRETERS, &name) {
            let script = script_of(&words[1..]);
            if !script.is_empty() {
                name = script;
            }
        }
        return if found(&PROGRAM, &name) {
            name
        } else {
            String::new()
        };
    }
    String::new()
}

/// Shell words that open, continue or close a compound command: never a program.
const KEYWORDS: [&str; 23] = [
    "if", "then", "else", "elif", "fi", "while", "until", "do", "done", "esac", "in", "break",
    "continue", "return", "exit", "{", "}", "!", "[[", "]]", "[", "(", ")",
];
/// The `KEYWORDS` a command can follow in the same segment (`do cargo test`, `if git diff --quiet`).
const OPENERS: [&str; 9] = [
    "if", "then", "else", "elif", "while", "until", "do", "!", "{",
];
/// A segment opening with one of these is a loop or case header: its words are names and patterns.
const HEADERS: [&str; 4] = ["for", "case", "select", "function"];

/// Drops each heredoc body (the lines after its operator up to the marker line); the command around it stays.
fn strip_heredocs(cmd: &str) -> String {
    let mut out = String::with_capacity(cmd.len());
    let mut lines = cmd.split('\n');
    while let Some(line) = lines.next() {
        out.push_str(line);
        out.push('\n');
        let markers: Vec<String> = HEREDOC
            .captures_iter(line)
            .filter_map(Result::ok)
            .filter_map(|c| c.get(2).map(|m| m.as_str().to_string()))
            .collect();
        for marker in markers {
            lines.by_ref().find(|l| l.trim() == marker);
        }
    }
    out
}

/// Each quoted span (single or double, across lines too) -> `''`, and each `#` comment dropped: a message, a script or
/// a JSON body is data, and the separators inside it split nothing.
fn unquote(cmd: &str) -> String {
    let mut out = String::with_capacity(cmd.len());
    let mut chars = cmd.chars();
    while let Some(c) = chars.next() {
        match c {
            '#' if out.is_empty() || out.ends_with(char::is_whitespace) => {
                chars.by_ref().find(|&n| n == '\n');
                out.push('\n');
            }
            '\\' => {
                out.push(c);
                out.extend(chars.next());
            }
            '\'' => {
                chars.by_ref().find(|&n| n == '\'');
                out.push_str("''");
            }
            '"' => {
                let mut escaped = false;
                for n in chars.by_ref() {
                    if escaped {
                        escaped = false;
                    } else if n == '\\' {
                        escaped = true;
                    } else if n == '"' {
                        break;
                    }
                }
                out.push_str("''");
            }
            _ => out.push(c),
        }
    }
    out
}

/// The steps a Bash command takes, one per segment: the program and its subcommand (two for `gh`, `npm run`, `docker compose`), with
/// `NOISE` programs, read-only git, shell setup and keywords left out. Quoted text is data, and a heredoc's body too
/// (the command goes on after its marker line). A subcommand is a bare lowercase word, so a path, flag, quoted message or
/// `feat/x` branch never becomes a step.
pub fn bash_steps(cmd: &str) -> Vec<String> {
    let cmd = unquote(&strip_heredocs(cmd));
    let mut out = Vec::new();
    for seg in segments(&cmd) {
        let words = split(seg);
        let rest: Vec<&str> = words
            .iter()
            .copied()
            .skip_while(|w| KEYWORDS.contains(w) || WRAPPERS.contains(w) || found(&ASSIGN, w))
            .collect();
        let name = bash_program(Some(&rest.join(" ")));
        // an inline interpreter (`python3 -c`, `node -e`, a heredoc) runs code no step can name
        if name.is_empty() || NOISE.contains(&name.as_str()) || found(&INTERPRETERS, &name) {
            continue;
        }
        // an interpreter running a script names the script; its arguments are not subcommands
        let named = rest
            .first()
            .is_some_and(|w| basename(w.trim_matches(&['\'', '"', '(', ')'][..])) == name);
        // a subcommand only where the program has them, or a script's first word (`team.sh ticket`)
        let takes = SUBCOMMANDS.contains(&name.as_str()) || found(&SCRIPT, &name);
        let mut args = if named && takes { &rest[1..] } else { &[][..] };
        while name == "git" && args.len() >= 2 && matches!(args[0], "-C" | "-c") {
            args = &args[2..];
        }
        // a second word only where it picks the action: `gh pr create`, `npm run build`, `docker compose up` — never
        // a package or container name (`npm install lodash`, `docker exec box`)
        let second = matches!(
            (name.as_str(), args.first().copied()),
            ("gh", _)
                | ("npm" | "pnpm" | "yarn" | "bun", Some("run"))
                | ("docker", Some("compose"))
        );
        let subs = args
            .iter()
            .copied()
            .take_while(|w| found(&SUB, w))
            .take(if second { 2 } else { 1 });
        let step: Vec<&str> = std::iter::once(name.as_str()).chain(subs).collect();
        if step.len() > 1 && step[0] == "git" && GIT_READ.contains(&step[1]) {
            continue;
        }
        out.push(step.join(" "));
    }
    out
}

/// An interpreter's arguments -> the script it runs, or "" so the interpreter names the scope.
fn script_of(args: &[&str]) -> String {
    for (i, word) in args.iter().enumerate() {
        if *word == "-m" {
            let module = args.get(i + 1).copied().unwrap_or("");
            return if found(&PROGRAM, module) {
                module.into()
            } else {
                String::new()
            };
        }
        if let Some(flags) = word.strip_prefix('-') {
            if !word.starts_with("--") && found(&CE, flags) {
                return String::new();
            }
            continue;
        }
        let quote = word.chars().next().filter(|c| matches!(c, '\'' | '"'));
        if let Some(q) = quote
            && !(word.chars().count() > 1 && word.ends_with(q))
        {
            return String::new();
        }
        let path = word.trim_matches(&['\'', '"'][..]);
        if found(&SCRIPT, path) {
            let temp = ["/tmp/", "/var/folders/", "/private/"]
                .iter()
                .any(|p| path.starts_with(p));
            return if temp {
                String::new()
            } else {
                basename(path).to_string()
            };
        }
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    // python3 learn-recall.py bash_program / scope (Python reference learn.py @ 83eeea20); the first block is test-learn.py's vectors.
    #[test]
    fn bash_program_vectors() {
        for (cmd, want) in [
            ("FOO=1 env python3 x.py", "x.py"),
            ("python3 -m", "python3"),
            ("python3 -m pytest -q", "pytest"),
            ("bun run dev", "bun"),
            ("deno run x.ts", "x.ts"),
            ("cd /tmp", ""),
            ("python3 <<EOF", "python3"),
            ("export X=1 && cd d; gh api x", "gh"),
            ("rtk gh pr view 12", "gh"),
            ("python3 -c 'print(1)'", "python3"),
            ("bash /tmp/run.sh", "bash"),
            ("bash ./scripts/check.sh", "check.sh"),
            ("python3 \"my script.py\"", "python3"),
            ("(cd x) && ls | wc -l", "ls"),
            ("한글명 --x", "한글명"),
            ("a:b --x", ""),
            ("/usr/bin/git status", "git"),
            ("git/", ""),
            ("a||b", "a"),
            ("true && false", "false"),
            ("", ""),
        ] {
            assert_eq!(bash_program(Some(cmd)), want, "{cmd}");
        }
        assert_eq!(bash_program(None), "");
    }

    #[test]
    fn bash_program_skips_shell_syntax() {
        for (cmd, want) in [
            ("for f in a.png b.png; do sips -Z 100 $f; done", "sips"),
            ("for f in *.md", ""),
            ("if git diff --quiet; then echo ok; fi", "git"),
            ("while ! nc -z localhost 80; do sleep 1; done", "nc"),
            ("[[ -d x ]] && cargo test", "cargo"),
            ("case $x in", ""),
            ("done", ""),
            ("d=$(ls -d foo)", ""),
            ("d=$(git rev-parse HEAD)", ""),
            ("d=$(ls -d foo) && cargo test", "cargo"),
            ("if [ -f x ]; then make build; fi", "make"),
            ("FOO=$(pwd) cargo test", "cargo"),
            ("cd wt && for n in 7 8; do gh pr view $n; done", "gh"),
        ] {
            assert_eq!(bash_program(Some(cmd)), want, "{cmd}");
        }
    }

    #[test]
    fn bash_steps_keep_program_and_subcommand_only() {
        for (cmd, want) in [
            (
                "git worktree add ../wt -b feat/x origin/main",
                vec!["git worktree"],
            ),
            ("rtk gh pr create --fill --title 'x'", vec!["gh pr create"]),
            (
                "cd ../wt && cargo test --workspace | tail -3",
                vec!["cargo test"],
            ),
            ("ls -la && git status; git diff --stat", vec![]),
            ("FOO=1 npm run build", vec!["npm run build"]),
            ("python3 tools/x.py --flag value", vec!["x.py"]),
            (
                "git commit -m 'feat: x' && git push -u origin HEAD",
                vec!["git commit", "git push"],
            ),
            (
                "cat <<EOF | sqlite3 state.db\nrm -rf x\nEOF",
                vec!["sqlite3"],
            ),
            ("/usr/bin/git -C /x fetch origin", vec!["git fetch"]),
            ("git -C /x status --short", vec![]),
            (
                "git commit -m \"feat: x\n\n1. one; 2. two\" && gh pr ready 12",
                vec!["git commit", "gh pr ready"],
            ),
            ("python3 -c 'import x\ndef f():\n    return 1'", vec![]),
            ("for f in a b; do curl -s x; done", vec!["curl"]),
            ("if [ -f x ]; then make build; fi", vec!["make build"]),
            (
                "while read l; do ./tools/x.sh tab; done < f",
                vec!["x.sh tab"],
            ),
            ("ssh prod-db uptime", vec!["ssh"]),
            (
                "mysql prod -e 'select 1' && passwd hunter",
                vec!["mysql", "passwd"],
            ),
            (
                "git commit -F - <<EOF\nmsg; rm x\nEOF\ngit push -u origin HEAD",
                vec!["git commit", "git push"],
            ),
            (
                "cat <<-'END' > f\nbody\n  END\ncargo test",
                vec!["cargo test"],
            ),
            ("grep x <<< \"$v\" && gh pr create", vec!["gh pr create"]),
            ("echo $((1<<2)) && cargo build", vec!["cargo build"]),
            ("# don't push yet\ngit push", vec!["git push"]),
            (
                "docker exec box ls && docker compose up -d",
                vec!["docker exec", "docker compose up"],
            ),
            (
                "npm install lodash && pnpm run build",
                vec!["npm install", "pnpm run build"],
            ),
            ("", vec![]),
        ] {
            assert_eq!(bash_steps(cmd), want, "{cmd}");
        }
    }

    #[test]
    fn scope_names() {
        assert_eq!(scope("bash", Some("gh")).as_deref(), Some("bash:gh"));
        assert_eq!(
            scope("hook", Some("commit-convention.py")).as_deref(),
            Some("hook:commit-convention.py")
        );
        assert_eq!(
            scope("skill", Some("한글 x/y")).as_deref(),
            Some("skill:xy")
        );
        assert_eq!(scope("project", Some("한글")), None);
        assert_eq!(scope("tool", None), None);
        let long = "a".repeat(70);
        assert_eq!(scope("x", Some(&long)).unwrap().len(), 2 + 60);
    }
}
