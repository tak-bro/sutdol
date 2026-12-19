//! Ports learn.py `act_on`, `promote_skill`, `route_issue`, `add_learned`, `skill_target`, `is_protected` (with
//! issue-graph.py `protected` / `read_protected_list`), `failures`, `cleanup`, the acting loop of `cmd_judge`, and the
//! self-improve.py git/CI/gh/notify helpers they call (`git`, `changed_paths`, `fetch_base`, `open_worktree`, `run_ci`,
//! `ship`, `notify`).

use crate::clock::{stamp, utc_stamp};
use crate::config::Config;
use crate::consolidate::{note, obs_sessions, set_status};
use crate::facts::clip_str;
use crate::model::{run_with_timeout, tail};
use crate::pyjson::{py_str, truthy};
use crate::pystr::{self, clip, compile, found, is_space, split, strip};
use crate::store::text_or_empty;
use fancy_regex::Regex;
use rusqlite::Connection;
use serde_json::Value;
use std::collections::HashSet;
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, SystemTime};

const PROMOTE_ATTEMPTS: i64 = 2;
const ISSUE_SESSIONS: i64 = 3;
const EXPOSURE_DAYS: i64 = 30;
const SHOWN_DAYS: u64 = 7;
const CI_TIMEOUT: i64 = 1800;
const CI_LOGS_KEEP: usize = 20;
const LEARNED_HEAD: &str = "## Learned";
const LEARNED_NOTE: &str = "<!-- learn.py judge 가 holdout 판정에서 이긴 observation 을 한 줄씩 싣는다(정본 = claude/tools/learn.py 머리말 judge). obs id 로 중복을 막는다. -->";

/// issue-graph.py `PROTECTED_PATHS` / `PROTECTED_ANYWHERE`.
const PROTECTED_PATHS: [&str; 3] = [".github/", "scripts/check.sh", "docs/journeys.md"];
const PROTECTED_ANYWHERE: [&str; 12] = [
    "CLAUDE.md",
    "CLAUDE.local.md",
    "AGENTS.md",
    "AGENTS.override.md",
    "REVIEW.md",
    ".mcp.json",
    "opencode.json",
    "opencode.jsonc",
    ".claude/",
    ".pi/",
    ".opencode/",
    ".codex/",
];

static GUARD_WORDS: LazyLock<Regex> =
    LazyLock::new(|| compile(r"secur|untrusted|guard|deny|permission|secret", "i"));

/// One row of the acting query (`SELECT *` as a dict).
pub(crate) struct Obs {
    pub(crate) id: String,
    pub(crate) scope: String,
    pub(crate) text: String,
    pub(crate) kind: String,
    pub(crate) status: String,
}

/// A finished child: exit code (-1 when killed by a signal), stdout, stderr.
pub(crate) struct Proc {
    pub(crate) code: i32,
    pub(crate) out: String,
    pub(crate) err: String,
}

fn proc_run(argv: &[String], cwd: &Path, secs: u64) -> Result<Proc, String> {
    run_with_timeout(argv, cwd, "", Duration::from_secs(secs)).map(|(code, out, err)| Proc {
        code,
        out,
        err,
    })
}

/// `(r.stderr or r.stdout).strip()[-n:]`.
pub(crate) fn why(r: &Proc, n: usize) -> String {
    let text = if r.err.is_empty() { &r.out } else { &r.err };
    tail(strip(text), n).to_string()
}

fn argv_of(prog: &str, args: &[&str]) -> Vec<String> {
    std::iter::once(prog)
        .chain(args.iter().copied())
        .map(String::from)
        .collect()
}

/// The landing checkout, or why there is none.
pub(crate) fn repo(cfg: &Config) -> Result<&Path, String> {
    cfg.improve_repo
        .as_deref()
        .ok_or_else(|| "no landing checkout (IMPROVE_REPO / AGENT_CONFIG unset)".to_string())
}

/// SI.git: an error carries `git <cmd>: <last 300 chars of stderr>`.
pub(crate) fn git(
    cfg: &Config,
    args: &[&str],
    cwd: Option<&Path>,
    check: bool,
) -> Result<Proc, String> {
    let cwd = match cwd {
        Some(c) => c,
        None => repo(cfg)?,
    };
    let r = proc_run(&argv_of("git", args), cwd, 86_400)?;
    if check && r.code != 0 {
        return Err(format!("git {}: {}", args[0], why(&r, 300)));
    }
    Ok(r)
}

/// SI.changed_paths: every path the worktree differs from HEAD in, ignored files too.
pub(crate) fn changed_paths(cfg: &Config, wt: &Path) -> Result<HashSet<String>, String> {
    let args = [
        "status",
        "--porcelain",
        "-z",
        "--untracked-files=all",
        "--ignored",
    ];
    let out = git(cfg, &args, Some(wt), true)?.out;
    let parts: Vec<&str> = out.split('\0').collect();
    let mut paths = HashSet::new();
    let mut i = 0;
    while i < parts.len() {
        let e = parts[i];
        if e.chars().count() > 3 {
            paths.insert(e.chars().skip(3).collect());
            if e.starts_with(['R', 'C']) {
                i += 1; // a rename carries its source path in the next field
                if i < parts.len() && !parts[i].is_empty() {
                    paths.insert(parts[i].to_string());
                }
            }
        }
        i += 1;
    }
    Ok(paths)
}

/// SI.gh: a missing or hung gh is a failed call (127), not a crash.
pub(crate) fn gh(cfg: &Config, args: &[&str], cwd: &Path) -> Proc {
    proc_run(&argv_of(&cfg.gh_cmd, args), cwd, 300).unwrap_or_else(|e| Proc {
        code: 127,
        out: String::new(),
        err: e,
    })
}

pub(crate) fn fetch_base(cfg: &Config) -> Result<(), String> {
    if let Some((remote, _)) = cfg.improve_base.split_once('/') {
        git(cfg, &["fetch", "-q", remote], None, true)?;
    }
    Ok(())
}

/// SI.open_worktree: branch `self-improve/<name>` in `<repo>-wt-self-improve/<name>`, leftovers removed first.
pub(crate) fn open_worktree(cfg: &Config, name: &str) -> Result<(PathBuf, String), String> {
    let branch = format!("self-improve/{name}");
    let root = repo(cfg)?.to_string_lossy();
    let wt = PathBuf::from(format!("{}-wt-self-improve", root.trim_end_matches('/'))).join(name);
    close_worktree(cfg, &wt, &branch);
    if let Some(dir) = wt.parent() {
        std::fs::create_dir_all(dir).map_err(|e| pystr::os_error(&e, &dir.to_string_lossy()))?;
    }
    let dir = wt.to_string_lossy();
    let args = [
        "worktree",
        "add",
        "-q",
        "-b",
        &branch,
        &dir,
        &cfg.improve_base,
    ];
    git(cfg, &args, None, true)?;
    Ok((wt, branch))
}

pub(crate) fn close_worktree(cfg: &Config, wt: &Path, branch: &str) {
    let dir = wt.to_string_lossy();
    let _ = git(cfg, &["worktree", "remove", "--force", &dir], None, false);
    let _ = git(cfg, &["branch", "-D", branch], None, false);
}

/// SI.keep_ci_logs: a red run's `logs: <tmp dir>` copied under IMPROVE_STATE_DIR/ci-logs (newest 20 kept).
fn keep_ci_logs(cfg: &Config, tail_line: &str) -> String {
    let src = match tail_line.strip_prefix("logs: ") {
        Some(p) if ci_logs_path(p) && Path::new(p).is_dir() => p,
        _ => return tail_line.to_string(),
    };
    let keep = cfg.improve_state_dir.join("ci-logs");
    let base = Path::new(src)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let dest = keep.join(format!("{}-{base}", utc_stamp().replace(':', "")));
    let copied = (|| -> std::io::Result<()> {
        std::os::unix::fs::DirBuilderExt::mode(std::fs::DirBuilder::new().recursive(true), 0o700)
            .create(&keep)?;
        copy_tree(Path::new(src), &dest)?;
        let mut names: Vec<_> = std::fs::read_dir(&keep)?
            .filter_map(|e| e.ok().map(|e| e.file_name()))
            .collect();
        names.sort();
        for old in &names[..names.len().saturating_sub(CI_LOGS_KEEP)] {
            let _ = std::fs::remove_dir_all(keep.join(old));
        }
        Ok(())
    })();
    match copied {
        Ok(()) => format!("logs: {}", dest.display()),
        Err(_) => tail_line.to_string(),
    }
}

/// `re.fullmatch(r"/\S+", p)`: a slash and at least one non-space character after it.
fn ci_logs_path(p: &str) -> bool {
    p.len() > 1 && p.starts_with('/') && !p.chars().any(is_space)
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let target = to.join(e.file_name());
        if e.path().is_dir() {
            copy_tree(&e.path(), &target)?;
        } else {
            std::fs::copy(e.path(), target)?;
        }
    }
    Ok(())
}

/// SI.run_ci -> (status, line): `ok`, `ci-red` or `ci-env` (the runner, not the change, is broken).
pub(crate) fn run_ci(cfg: &Config, wt: &Path) -> (&'static str, String) {
    let argv = match &cfg.ci_cmd {
        Some(cmd) => argv_of("/bin/sh", &["-c", cmd]),
        None => argv_of("bash", &[".github/ci/run.sh", "all"]),
    };
    let limit = CI_TIMEOUT + cfg.ci_lock_wait;
    let r = match proc_run(&argv, wt, limit.max(0) as u64) {
        Ok(r) => r,
        Err(e) if e.contains("timed out") => {
            return ("ci-red", format!("timeout after {limit}s"));
        }
        Err(e) => return ("ci-env", e),
    };
    let both = format!("{}{}", r.out, r.err);
    let last = strip(&both).rsplit('\n').next().unwrap_or("");
    let line = clip(last, 200).to_string();
    if r.code == 0 {
        ("ok", line)
    } else if r.code == 127 || both.contains("command not found") {
        ("ci-env", line)
    } else {
        ("ci-red", keep_ci_logs(cfg, &line))
    }
}

/// SI.ship: push, open a PR, squash-merge it -> Ok(pr url) merged, Err(reason) merge-failed; the outer error is a
/// git failure.
fn ship(
    cfg: &Config,
    wt: &Path,
    branch: &str,
    base: &str,
    subject: &str,
    body: &str,
) -> Result<Result<String, String>, String> {
    let delete = || {
        git(
            cfg,
            &["push", "-q", "origin", "--delete", branch],
            Some(wt),
            false,
        )
    };
    // a run that died after its push left the branch (and maybe a PR) behind: clear both before pushing again
    delete()?;
    let list = [
        "pr", "list", "--head", branch, "--state", "open", "--json", "url", "-q", ".[].url",
    ];
    let r = gh(cfg, &list, wt);
    if r.code == 0 {
        for stale in split(&r.out) {
            gh(cfg, &["pr", "close", stale], wt);
        }
    }
    git(cfg, &["push", "-q", "origin", branch], Some(wt), true)?;
    let to = base.split_once('/').map_or(base, |(_, b)| b);
    let create = [
        "pr", "create", "--base", to, "--head", branch, "--title", subject, "--body", body,
    ];
    let r = gh(cfg, &create, wt);
    let url = if r.code == 0 {
        strip(&r.out).rsplit('\n').next().unwrap_or("").to_string()
    } else {
        String::new()
    };
    if !url.starts_with("https://github.com/") {
        delete()?;
        return Ok(Err(format!("pr create: {}", why(&r, 200))));
    }
    let r = gh(cfg, &["pr", "merge", &url, "--squash", "--admin"], wt);
    let view = ["pr", "view", &url, "--json", "state", "-q", ".state"];
    let state = gh(cfg, &view, wt);
    if r.code != 0 && strip(&state.out) != "MERGED" {
        gh(cfg, &["pr", "close", &url], wt);
        delete()?;
        return Ok(Err(why(&r, 200)));
    }
    delete()?;
    let view = [
        "pr",
        "view",
        &url,
        "--json",
        "mergeCommit",
        "-q",
        ".mergeCommit.oid",
    ];
    gh(cfg, &view, wt);
    Ok(Ok(url))
}

/// SI.notify: one push; a failed one is only logged.
pub fn notify(cfg: &Config, title: &str, body: &str, high: bool) {
    let argv = match &cfg.notify_cmd {
        Some(cmd) => argv_of(
            "/bin/sh",
            &["-c", &format!("{cmd} \"$@\""), "_", title, body],
        ),
        None => argv_of(
            "hwip",
            &[
                "notify",
                "--title",
                title,
                "--body",
                body,
                "--priority",
                if high { "high" } else { "normal" },
            ],
        ),
    };
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    match proc_run(&argv, &cwd, 60) {
        Ok(r) if r.code != 0 => eprintln!(
            "self-improve: notify exited {}: {}",
            r.code,
            tail(strip(&r.err), 200)
        ),
        Ok(_) => {}
        Err(e) => eprintln!("self-improve: notify failed: {e}"),
    }
}

/// Python `str.casefold` for what a path can hold (`ß` is the one common full fold).
fn casefold(s: &str) -> String {
    s.to_lowercase().replace('ß', "ss")
}

/// issue-graph.py `protected`.
fn protected(path: &str, extra: &[String]) -> bool {
    let path = casefold(path);
    let mut dirs: Vec<&str> = path.split('/').collect();
    let name = dirs.pop().unwrap_or("");
    let anywhere = PROTECTED_ANYWHERE.iter().any(|p| {
        let f = casefold(p);
        if p.ends_with('/') {
            let d = f.trim_end_matches('/');
            dirs.contains(&d) || name == d
        } else {
            name == f
        }
    });
    let paths = PROTECTED_PATHS.iter().any(|p| {
        let f = casefold(p);
        if p.ends_with('/') {
            path.starts_with(&f)
        } else {
            path == f
        }
    });
    anywhere
        || paths
        || extra.iter().any(|p| {
            let p = casefold(p);
            if p.contains('/') {
                // a path prefix, at a segment boundary
                let p = p.trim_end_matches('/');
                !p.is_empty() && (path == p || path.starts_with(&format!("{p}/")))
            } else {
                name == p
            }
        })
}

/// issue-graph.py `read_protected_list`: `#` comments, one leading `/` and blanks go; no file -> []; another read
/// error -> None (the caller protects everything).
fn read_protected_list(root: &Path) -> Option<Vec<String>> {
    let bytes = match std::fs::read(root.join(".claude").join("team-protected")) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(Vec::new()),
        Err(_) => return None,
    };
    let text = String::from_utf8_lossy(&bytes);
    Some(
        pystr::splitlines(&text)
            .into_iter()
            .map(|l| strip(l.split('#').next().unwrap_or("")))
            .map(|l| l.strip_prefix('/').unwrap_or(l))
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect(),
    )
}

/// learn.py `is_protected`: issue-graph's list, the checkout's `.claude/team-protected`, or a guard word in the path.
pub(crate) fn is_protected(root: &Path, path: &str) -> bool {
    match read_protected_list(root) {
        None => true,
        Some(extra) => protected(path, &extra) || found(&GUARD_WORDS, path),
    }
}

// Check every component below the checkout, including on the newly fetched base.
fn regular_skill(root: &Path, rel: &str) -> bool {
    let path = root.join(rel);
    path.ancestors()
        .skip(1)
        .take_while(|p| *p != root)
        .all(|p| p.symlink_metadata().is_ok_and(|m| m.is_dir()))
        && path.symlink_metadata().is_ok_and(|m| m.is_file())
}

/// learn.py `skill_target`: `skill:<name>` -> the SKILL.md path (agent-skills first), None when absent or protected.
fn skill_target(cfg: &Config, name: &str) -> Option<String> {
    let root = cfg.improve_repo.as_deref()?;
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    if name.is_empty() || !name.chars().all(word) {
        return None;
    }
    for rel in [
        format!("agent-skills/{name}/SKILL.md"),
        format!("claude/skills/{name}/SKILL.md"),
    ] {
        // a regular file only: a link is skipped like Python's `isfile and not islink`
        if regular_skill(root, &rel) {
            return if is_protected(root, &rel) {
                None
            } else {
                Some(rel)
            };
        }
    }
    None
}

/// learn.py `add_learned` -> (byte offset, block) to insert one `- <text> <!-- obs:<id> -->` line at the end of the
/// `## Learned` section (appended at the end of the file when missing); None when the id is already there.
pub(crate) fn add_learned(body: &str, text: &str, obs_id: &str) -> Option<(usize, String)> {
    if body.contains(&format!("<!-- obs:{obs_id} -->")) {
        return None;
    }
    let line = format!("- {text} <!-- obs:{obs_id} -->\n");
    let lines: Vec<&str> = body.split('\n').collect();
    let Some(start) = lines.iter().position(|l| *l == LEARNED_HEAD) else {
        let lead = if body.is_empty() || body.ends_with('\n') {
            ""
        } else {
            "\n"
        };
        let block = format!("{lead}\n{LEARNED_HEAD}\n\n{LEARNED_NOTE}\n{line}");
        return Some((body.len(), block));
    };
    let mut end = (start + 1..lines.len())
        .find(|&i| lines[i].starts_with("## "))
        .unwrap_or(lines.len());
    while end > start + 1 && strip(lines[end - 1]).is_empty() {
        end -= 1;
    }
    // Python counts code points; bytes compare the same and the offset is a line boundary either way
    let offset: usize = lines[..end].iter().map(|l| l.len() + 1).sum();
    if offset > body.len() {
        // the section runs to the end of a file without a final newline
        return Some((body.len(), format!("\n{}", line.trim_end_matches('\n'))));
    }
    Some((offset, line))
}

/// learn.py `promote_skill` -> (ok, detail): one commit adding the line, local CI, PR, squash merge.
fn promote_skill(cfg: &Config, obs: &Obs, target: &str) -> (bool, String) {
    let name = target.rsplit('/').nth(1).unwrap_or("");
    let subject = format!("docs(learn): promote {} to {name}", obs.id);
    let body = format!(
        "learn.py judge: observation {} (scope {}) recurred less in treated sessions than in holdout ones.\nOnly the '## Learned' section of {target} changes.",
        obs.id, obs.scope
    );
    let opened = fetch_base(cfg).and_then(|()| open_worktree(cfg, &format!("learn-{}", obs.id)));
    let (wt, branch) = match opened {
        Ok(v) => v,
        Err(e) => return (false, format!("git: {e}")),
    };
    let result = (|| -> Result<(bool, String), String> {
        if is_protected(&wt, target) {
            // again on the fresh base: its list may have grown since
            return Ok((false, format!("protected: {target}")));
        }
        let path = wt.join(target);
        // invalid UTF-8 is a failed promotion here; Python's strict read raises UnicodeDecodeError and judge crashes
        let shown = path.to_string_lossy();
        if !regular_skill(&wt, target) {
            let why = match path.symlink_metadata() {
                Err(e) => pystr::os_error(&e, &shown),
                Ok(_) => format!("unsafe skill path: {target}"),
            };
            return Err(why);
        }
        let old = std::fs::read_to_string(&path).map_err(|e| pystr::os_error(&e, &shown))?;
        let Some((offset, block)) = add_learned(&old, &obs.text, &obs.id) else {
            return Ok((true, format!("already in {target}")));
        };
        let new = format!("{}{block}{}", &old[..offset], &old[offset..]);
        std::fs::write(&path, new).map_err(|e| pystr::os_error(&e, &shown))?;
        git(cfg, &["add", "--", target], Some(&wt), true)?;
        if changed_paths(cfg, &wt)? != HashSet::from([target.to_string()]) {
            return Ok((false, format!("diff is not exactly {target}")));
        }
        let commit = ["commit", "-q", "-m", &subject, "-m", &body];
        git(cfg, &commit, Some(&wt), true)?;
        let sha = strip(&git(cfg, &["rev-parse", "HEAD"], Some(&wt), true)?.out).to_string();
        let (status, line) = run_ci(cfg, &wt);
        if status != "ok" {
            return Ok((false, format!("{status}: {line}")));
        }
        Ok(
            match ship(cfg, &wt, &branch, &cfg.improve_base, &subject, &body)? {
                Ok(pr) => (true, format!("{pr} {sha}")),
                Err(reason) => (false, format!("merge-failed: {reason}")),
            },
        )
    })();
    close_worktree(cfg, &wt, &branch);
    result.unwrap_or_else(|e| (false, e))
}

/// learn.py `route_issue` -> (ok, detail): one issue-graph capture with the observation's sanitized text and counts
/// only (no transcript quote), --no-merge.
fn route_issue(cfg: &Config, con: &Connection, obs: &Obs) -> rusqlite::Result<(bool, String)> {
    let workflow = obs.kind == "workflow";
    // a routine is no defect to fix: the person writes a skill for it; its sessions are in its text
    let (verb, seen) = if workflow {
        (
            "",
            "a repeated routine, sessions in the text · evidence: the workflows table".to_string(),
        )
    } else {
        (
            " 고친다",
            format!("seen in {} sessions", obs_sessions(con, &obs.id)?),
        )
    };
    let sentence = clip_str(
        &format!(
            "{}{verb} (learn {})",
            obs.text.trim_end_matches(['.', ' ']),
            obs.scope
        ),
        if workflow { 400 } else { 200 },
    );
    let note_text = clip_str(
        &format!(
            "learn.py observation {} · scope {} · kind {} · {seen} (evidence: learn.py status, ~/.claude/state/learn/learn.db)",
            obs.id, obs.scope, obs.kind
        ),
        600,
    );
    let mut argv: Vec<String> = match &cfg.issue_cmd {
        Some(cmd) => split(cmd).into_iter().map(String::from).collect(),
        None => match repo(cfg) {
            Ok(root) => vec![
                "python3".into(),
                root.join("claude/tools/issue-graph.py")
                    .to_string_lossy()
                    .into_owned(),
            ],
            Err(e) => return Ok((false, e)),
        },
    };
    // `--` before the text: argparse then reads a sentence starting with "--" as the positional, not an option (so the
    // positional goes last; everything after `--` is positional).
    argv.extend([
        "capture".into(),
        "--note".into(),
        note_text,
        "--no-merge".into(),
        "--".into(),
        sentence,
    ]);
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let r = match proc_run(&argv, &cwd, 300) {
        Ok(r) => r,
        Err(e) => return Ok((false, e)),
    };
    let first = strip(&r.out).split('\n').next().unwrap_or("");
    if r.code == 0 && (first.starts_with("created ") || first.starts_with("duplicate #")) {
        return Ok((true, first.to_string()));
    }
    Ok((false, why(&r, 200)))
}

fn failures(con: &Connection, obs_id: &str) -> rusqlite::Result<i64> {
    con.query_row(
        "SELECT COUNT(*) FROM history WHERE obs = ? AND reason LIKE 'promote-failed%'",
        [obs_id],
        |r| r.get(0),
    )
}

/// Whether landing `obs` needs the checkout: a project lesson lands in MEMORY.md, and an issue needs it only for the
/// default capture command (`LEARN_ISSUE_CMD` unset).
fn needs_checkout(cfg: &Config, obs: &Obs) -> bool {
    let kind = obs
        .scope
        .split_once(':')
        .map_or(obs.scope.as_str(), |(k, _)| k);
    let project = cfg.memory && kind == "project" && obs.kind == "lesson";
    let issue = (matches!(kind, "hook" | "tool" | "bash")
        && matches!(obs.kind.as_str(), "bug" | "config"))
        || obs.kind == "workflow";
    !project && !(issue && cfg.issue_cmd.is_some())
}

/// learn.py `act_on` -> a decision line, or None when nothing happened.
fn act_on(cfg: &Config, con: &Connection, obs: &Obs) -> rusqlite::Result<Option<String>> {
    let (kind, name) = obs.scope.split_once(':').unwrap_or((&obs.scope, ""));
    let project = cfg.memory && kind == "project" && obs.kind == "lesson" && obs.status == "winner";
    if needs_checkout(cfg, obs) && cfg.improve_repo.is_none() {
        return Ok(None); // nothing to land in: stays a winner (or active) until a checkout is set
    }
    let global = cfg.memory
        && matches!(kind, "tool" | "bash" | "hook")
        && obs.kind == "lesson"
        && obs.status == "winner";
    let target = if project || global {
        None
    } else if kind == "skill" && obs.kind == "lesson" && obs.status == "winner" {
        match skill_target(cfg, name) {
            Some(t) => Some(t),
            None => return Ok(None),
        }
    } else if (matches!(kind, "hook" | "tool" | "bash")
        && matches!(obs.kind.as_str(), "bug" | "config"))
        || obs.kind == "workflow"
    {
        None // the no-merge issue path; never a promotion
    } else {
        return Ok(None);
    };
    let n = failures(con, &obs.id)?;
    if n >= PROMOTE_ATTEMPTS {
        return Ok(None);
    }
    let (ok, detail) = match &target {
        Some(t) => promote_skill(cfg, obs, t),
        None if project => crate::memory::land_project(cfg, obs),
        None if global => crate::memory::propose_global(cfg, con, obs),
        None => route_issue(cfg, con, obs)?,
    };
    if ok && global {
        // proposed and its PR url in one transaction: a crash never leaves a proposed row without its url
        let tx = con.unchecked_transaction()?;
        set_status(&tx, &obs.id, "proposed", &format!("proposed {detail}"))?;
        tx.commit()?;
        return Ok(Some(format!("proposed {} {detail}", obs.id)));
    }
    if ok {
        set_status(con, &obs.id, "promoted", &format!("promoted {detail}"))?;
        return Ok(Some(format!("promoted {} {detail}", obs.id)));
    }
    let failed = format!("promote-failed {}", clip(&detail, 200));
    note(con, &obs.id, &obs.text, &obs.status, &failed)?;
    if n + 1 >= PROMOTE_ATTEMPTS {
        let gave_up = format!("gave-up after {PROMOTE_ATTEMPTS} attempts");
        note(con, &obs.id, &obs.text, &obs.status, &gave_up)?;
        let body = format!("{} ({}): {}", obs.id, obs.scope, clip(&detail, 200));
        notify(cfg, "learn: promotion gave up", &body, true);
        return Ok(Some(format!("gave-up {}", obs.id)));
    }
    Ok(None)
}

/// The acting half of `cmd_judge`: a winner acts until it is promoted or out of attempts; a bug or config observation
/// acts once ISSUE_SESSIONS sessions show it; a workflow candidate (consolidate `routines`, already counted) acts at
/// once. Returns the decision lines.
pub fn act_all(cfg: &Config, con: &Connection) -> rusqlite::Result<Vec<String>> {
    let acting: Vec<Obs> = con
        .prepare(
            "SELECT id, scope, text, kind, status FROM observations WHERE status = 'winner' \
             OR (status = 'active' AND kind IN ('bug', 'config', 'workflow')) ORDER BY id",
        )?
        .query_map([], |r| {
            Ok(Obs {
                id: text_or_empty(r, 0)?,
                scope: text_or_empty(r, 1)?,
                text: text_or_empty(r, 2)?,
                kind: text_or_empty(r, 3)?,
                status: text_or_empty(r, 4)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    if cfg.improve_repo.is_none() && acting.iter().any(|o| needs_checkout(cfg, o)) {
        eprintln!(
            "learn: no IMPROVE_REPO — skill and global-rule landings wait, and issues too unless LEARN_ISSUE_CMD is set (project lessons still land)"
        );
    }
    let mut decided = Vec::new();
    for obs in acting {
        // A pending winner may have been guarded since its last landing attempt.
        // Require two consecutive wins to resume after a non-win.
        if obs.status == "winner"
            && con.query_row(
                "SELECT EXISTS(SELECT 1 FROM (
                SELECT verdict FROM verdicts WHERE obs=? ORDER BY rowid DESC LIMIT 2
            ) WHERE verdict IS NOT 'win')",
                [&obs.id],
                |r| r.get::<_, bool>(0),
            )?
        {
            continue;
        }
        if matches!(obs.kind.as_str(), "bug" | "config")
            && obs_sessions(con, &obs.id)? < ISSUE_SESSIONS
        {
            continue;
        }
        if let Some(line) = act_on(cfg, con, &obs)? {
            decided.push(line);
        }
    }
    Ok(decided)
}

/// learn.py `exposure_fresh`.
fn exposure_fresh(line: &str, cutoff: &str) -> bool {
    match serde_json::from_str::<Value>(line) {
        Ok(Value::Object(row)) => {
            let ts = row
                .get("ts")
                .filter(|v| truthy(v))
                .map_or_else(String::new, py_str);
            ts.as_str() >= cutoff
        }
        _ => false, // a torn or corrupt row is dropped, not a reason to stop trimming
    }
}

pub(crate) fn exposure_cutoff(now: i64) -> String {
    stamp(now - EXPOSURE_DAYS * 86400)[..10].to_string()
}

/// learn.py `cleanup`: exposures older than EXPOSURE_DAYS (by `now`) dropped under the flock the hook appends under;
/// shown/ files untouched for SHOWN_DAYS (by the file clock) removed.
pub fn cleanup(cfg: &Config, now: i64) {
    let cutoff = exposure_cutoff(now);
    let path = cfg.state_dir.join("exposures.jsonl");
    let _ = (|| -> std::io::Result<()> {
        let mut f = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)?;
        f.lock()?;
        let mut raw = Vec::new();
        f.read_to_end(&mut raw)?;
        let Ok(text) = String::from_utf8(raw) else {
            return Ok(()); // read_exposures stopped judge on invalid UTF-8 before this
        };
        // text-mode read: \r\n and a lone \r are line ends, written back as \n
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        let keep: String = lines
            .iter()
            .filter(|l| exposure_fresh(l, &cutoff))
            .copied()
            .collect();
        if keep.len() != text.len() {
            f.rewind()?;
            f.write_all(keep.as_bytes())?;
            f.set_len(keep.len() as u64)?;
        }
        Ok(())
    })();
    let Ok(entries) = std::fs::read_dir(cfg.state_dir.join("shown")) else {
        return;
    };
    for e in entries.flatten() {
        let old = std::fs::metadata(e.path())
            .and_then(|m| m.modified())
            .ok()
            .and_then(|m| SystemTime::now().duration_since(m).ok())
            .is_some_and(|age| age.as_secs_f64() > (SHOWN_DAYS * 86400) as f64);
        if old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_repo_landings_need_the_checkout() {
        let cfg = |issue: Option<&str>| {
            let mut c = Config::from_lookup(|_| None);
            c.issue_cmd = issue.map(String::from);
            c
        };
        let obs = |scope: &str, kind: &str| Obs {
            id: "o".into(),
            scope: scope.into(),
            text: "t".into(),
            kind: kind.into(),
            status: "winner".into(),
        };
        let (plain, custom) = (cfg(None), cfg(Some("capture-issue")));
        assert!(!needs_checkout(&plain, &obs("project:alpha", "lesson")));
        assert!(needs_checkout(&plain, &obs("skill:orch", "lesson")));
        assert!(
            needs_checkout(&plain, &obs("bash:gh", "lesson")),
            "global rule"
        );
        assert!(
            needs_checkout(&plain, &obs("bash:gh", "bug")),
            "default issue capture lives in the checkout"
        );
        assert!(
            !needs_checkout(&custom, &obs("tool:Bash", "config")),
            "LEARN_ISSUE_CMD needs no checkout"
        );
        assert!(needs_checkout(&custom, &obs("skill:orch", "lesson")));
    }

    use super::*;

    #[test]
    fn learned_section_is_appended_or_extended() {
        let (off, block) = add_learned("# T\n", "x", "o1").unwrap();
        assert_eq!(off, 4);
        assert!(
            block.starts_with("\n## Learned\n\n<!--") && block.ends_with("- x <!-- obs:o1 -->\n")
        );
        let body = "a\n## Learned\n- y <!-- obs:o0 -->\n\n\n## Later\n";
        let (off, block) = add_learned(body, "x", "o1").unwrap();
        assert_eq!(&body[off..], "\n\n## Later\n");
        assert_eq!(block, "- x <!-- obs:o1 -->\n");
        assert!(add_learned(body, "x", "o0").is_none());
        let (off, block) = add_learned("## Learned\n- y", "x", "o1").unwrap();
        assert_eq!((off, block.as_str()), (14, "\n- x <!-- obs:o1 -->"));
    }

    #[test]
    fn ci_logs_tail_needs_a_path_below_the_root() {
        assert!(!ci_logs_path("/"));
        assert!(!ci_logs_path("/x y"));
        assert!(!ci_logs_path("x"));
        assert!(ci_logs_path("/tmp/dir"));
    }

    #[test]
    fn os_error_reads_like_python() {
        let e = std::fs::read("/no/such/file").unwrap_err();
        assert_eq!(
            pystr::os_error(&e, "/no/such/file"),
            "[Errno 2] No such file or directory: '/no/such/file'"
        );
        assert_eq!(pystr::repr("a'b"), "\"a'b\"");
        assert_eq!(pystr::repr("a'b\"c"), "'a\\'b\"c'");
    }

    #[test]
    fn protected_paths_match_issue_graph() {
        let extra = vec!["agent-skills/review/".to_string(), "Owners".to_string()];
        assert!(protected(".github/workflows/ci.yml", &[]));
        assert!(protected("a/b/CLAUDE.md", &[]));
        assert!(protected("x/.CLAUDE/y", &[]));
        assert!(protected("agent-skills/review/SKILL.md", &extra));
        assert!(protected("deep/dir/owners", &extra));
        assert!(!protected("agent-skills/orch/SKILL.md", &extra));
        assert!(!protected("agent-skills/reviewer/SKILL.md", &extra));
    }
}
