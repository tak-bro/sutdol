//! Env-driven settings with the Python defaults (PORT-MAP section 5). `Config::from_lookup` keeps tests off the process env.

use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    /// LEARN_STATE_DIR (learn-recall.py `state_dir`).
    pub state_dir: PathBuf,
    /// CLAUDE_PROJECTS_DIR (self-improve.py `projects_dir`).
    pub projects_dir: PathBuf,
    /// IMPROVE_STATE_DIR (only ci-logs matter to learn).
    pub improve_state_dir: PathBuf,
    /// LEARN_MODEL.
    pub model: String,
    /// LEARN_HOLDOUT_PCT clamped 0..=90, bad value -> 30.
    pub holdout_pct: i64,
    /// LEARN_ISSUE_CMD; None -> `python3 <agent_config>/claude/tools/issue-graph.py`.
    pub issue_cmd: Option<String>,
    /// IMPROVE_MODEL_CMD; None -> `claude -p`.
    pub model_cmd: Option<String>,
    /// LANE_RUNNER: the only host retain, consolidate and judge run on. None (unset) = any host.
    pub lane_runner: Option<String>,
    /// The checkout skill lessons, global rules and issues land in: IMPROVE_REPO, else AGENT_CONFIG. None (both unset)
    /// = those landings are off; project lessons still land in MEMORY.md.
    pub improve_repo: Option<PathBuf>,
    /// IMPROVE_BASE.
    pub improve_base: String,
    /// CI_CMD; None -> `bash .github/ci/run.sh all`.
    pub ci_cmd: Option<String>,
    /// CI_LOCK_WAIT seconds.
    pub ci_lock_wait: i64,
    /// GH_CMD.
    pub gh_cmd: String,
    /// NOTIFY_CMD; None -> `hwip notify ...`.
    pub notify_cmd: Option<String>,
    /// SUTDOL_MEMORY: land non-skill lesson winners in memory files; on unless "0"/"false"/"off" (any case).
    pub memory: bool,
    /// SUTDOL_SOURCES: which agents' transcripts retain reads (`claude`, `codex`, `pi`), in the order given.
    pub sources: Vec<String>,
    /// CODEX_SESSIONS_DIR, else `$CODEX_HOME/sessions`, else ~/.codex/sessions.
    pub codex_dir: PathBuf,
    /// PI_CODING_AGENT_SESSION_DIR, else ~/.pi/agent/sessions.
    pub pi_dir: PathBuf,
    /// SUTDOL_SKILL_DIRS (`:`-separated), else the agents' skill folders under HOME plus the landing checkout's: a
    /// repeated routine some SKILL.md there already spells out is no new-skill candidate.
    pub skill_dirs: Vec<PathBuf>,
}

pub const SOURCE_NAMES: [&str; 3] = ["claude", "codex", "pi"];

/// A comma list, trimmed and lowercased; unknown names and repeats are dropped; empty -> every source.
fn parse_sources(v: Option<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in v.unwrap_or_default().split(',') {
        let name = name.trim().to_lowercase();
        if SOURCE_NAMES.contains(&name.as_str()) && !out.contains(&name) {
            out.push(name);
        }
    }
    if out.is_empty() {
        out = SOURCE_NAMES.map(String::from).to_vec();
    }
    out
}

pub const HOLDOUT_DEFAULT: i64 = 30;

/// Python `max(0, min(90, int(v)))`; None when `int(v)` raises. Handles the sign, single `_` between digits and
/// ints past i64 (they clamp).
fn py_int_clamped(v: &str) -> Option<i64> {
    let t = crate::pystr::strip(v);
    let (neg, digits) = match t.strip_prefix('-') {
        Some(d) => (true, d),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    let ok = !digits.is_empty()
        && !digits.starts_with('_')
        && !digits.ends_with('_')
        && !digits.contains("__")
        && digits.chars().all(|c| c.is_ascii_digit() || c == '_');
    if !ok {
        return None;
    }
    let nonzero = digits.chars().any(|c| matches!(c, '1'..='9'));
    let big = digits.replace('_', "").trim_start_matches('0').len() > 3;
    Some(match (neg, nonzero, big) {
        (true, _, _) | (_, false, _) => 0,
        (false, true, true) => 90,
        _ => digits.replace('_', "").parse::<i64>().ok()?.min(90),
    })
}

impl Config {
    pub fn from_env() -> Config {
        Config::from_lookup(|k| std::env::var(k).ok())
    }

    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Config {
        // Python `os.environ.get(k) or default`: an empty value counts as unset.
        let set = |k: &str| get(k).filter(|v| !v.is_empty());
        let home = PathBuf::from(set("HOME").unwrap_or_default());
        Config {
            state_dir: set("LEARN_STATE_DIR")
                .map_or_else(|| home.join(".claude/state/learn"), PathBuf::from),
            projects_dir: set("CLAUDE_PROJECTS_DIR")
                .map_or_else(|| home.join(".claude/projects"), PathBuf::from),
            improve_state_dir: set("IMPROVE_STATE_DIR")
                .map_or_else(|| home.join(".claude/state/self-improve"), PathBuf::from),
            model: set("LEARN_MODEL").unwrap_or_else(|| "haiku".into()),
            // Python int(): surrounding whitespace allowed; an unset var is the default, an empty one is a ValueError.
            holdout_pct: match get("LEARN_HOLDOUT_PCT") {
                None => HOLDOUT_DEFAULT,
                Some(v) => py_int_clamped(&v).unwrap_or(HOLDOUT_DEFAULT),
            },
            issue_cmd: get("LEARN_ISSUE_CMD").filter(|v| !v.is_empty()),
            model_cmd: set("IMPROVE_MODEL_CMD"),
            lane_runner: set("LANE_RUNNER"),
            improve_repo: set("IMPROVE_REPO")
                .or_else(|| set("AGENT_CONFIG"))
                .map(PathBuf::from),
            improve_base: set("IMPROVE_BASE").unwrap_or_else(|| "origin/main".into()),
            ci_cmd: set("CI_CMD"),
            ci_lock_wait: set("CI_LOCK_WAIT")
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(7200),
            gh_cmd: set("GH_CMD").unwrap_or_else(|| "gh".into()),
            notify_cmd: set("NOTIFY_CMD"),
            memory: set("SUTDOL_MEMORY").is_none_or(|v| {
                !matches!(
                    v.trim().to_ascii_lowercase().as_str(),
                    "0" | "false" | "off"
                )
            }),
            sources: parse_sources(set("SUTDOL_SOURCES")),
            codex_dir: set("CODEX_SESSIONS_DIR").map_or_else(
                || {
                    set("CODEX_HOME").map_or_else(
                        || home.join(".codex/sessions"),
                        |h| PathBuf::from(h).join("sessions"),
                    )
                },
                PathBuf::from,
            ),
            pi_dir: set("PI_CODING_AGENT_SESSION_DIR")
                .map_or_else(|| home.join(".pi/agent/sessions"), PathBuf::from),
            skill_dirs: match set("SUTDOL_SKILL_DIRS") {
                Some(v) => v
                    .split(':')
                    .filter(|d| !d.is_empty())
                    .map(PathBuf::from)
                    .collect(),
                None => {
                    let repo = set("IMPROVE_REPO").or_else(|| set("AGENT_CONFIG"));
                    [
                        ".claude/skills",
                        ".agents/skills",
                        ".codex/skills",
                        ".pi/agent/skills",
                    ]
                    .iter()
                    .map(|d| home.join(d))
                    .chain(repo.iter().flat_map(|r| {
                        ["agent-skills", "claude/skills"].map(|d| PathBuf::from(r).join(d))
                    }))
                    .collect()
                }
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn cfg(pairs: &[(&str, &str)]) -> Config {
        let m: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Config::from_lookup(|k| m.get(k).cloned())
    }

    #[test]
    fn skill_dirs_default_to_home_and_checkout_or_the_list() {
        let c = cfg(&[("HOME", "/h"), ("IMPROVE_REPO", "/r")]);
        assert_eq!(
            c.skill_dirs,
            [
                "/h/.claude/skills",
                "/h/.agents/skills",
                "/h/.codex/skills",
                "/h/.pi/agent/skills",
                "/r/agent-skills",
                "/r/claude/skills"
            ]
            .map(PathBuf::from)
        );
        let c = cfg(&[("HOME", "/h"), ("SUTDOL_SKILL_DIRS", "/a::/b")]);
        assert_eq!(c.skill_dirs, ["/a", "/b"].map(PathBuf::from));
    }

    #[test]
    fn python_defaults() {
        let c = cfg(&[("HOME", "/h")]);
        assert_eq!(c.state_dir, PathBuf::from("/h/.claude/state/learn"));
        assert_eq!(c.projects_dir, PathBuf::from("/h/.claude/projects"));
        // no landing checkout and no host check until the user names them
        assert_eq!((c.improve_repo, c.lane_runner), (None, None));
        assert_eq!(
            (c.model.as_str(), c.holdout_pct, c.ci_lock_wait),
            ("haiku", 30, 7200)
        );
        assert_eq!(
            (c.improve_base.as_str(), c.gh_cmd.as_str()),
            ("origin/main", "gh")
        );
    }

    #[test]
    fn memory_is_on_unless_switched_off() {
        assert!(cfg(&[]).memory);
        assert!(cfg(&[("SUTDOL_MEMORY", "1")]).memory);
        assert!(cfg(&[("SUTDOL_MEMORY", "")]).memory);
        for v in ["0", "false", "FALSE", "Off", " 0 "] {
            assert!(!cfg(&[("SUTDOL_MEMORY", v)]).memory, "{v}");
        }
    }

    #[test]
    fn overrides_and_holdout_clamp() {
        let c = cfg(&[
            ("HOME", "/h"),
            ("LEARN_STATE_DIR", "/s"),
            ("AGENT_CONFIG", "/a"),
            ("LEARN_HOLDOUT_PCT", "95"),
        ]);
        assert_eq!(
            (c.state_dir, c.improve_repo, c.holdout_pct),
            (PathBuf::from("/s"), Some(PathBuf::from("/a")), 90)
        );
        // IMPROVE_REPO wins over AGENT_CONFIG; LANE_RUNNER is taken as given
        let c = cfg(&[
            ("AGENT_CONFIG", "/a"),
            ("IMPROVE_REPO", "/r"),
            ("LANE_RUNNER", "box"),
        ]);
        assert_eq!(
            (c.improve_repo, c.lane_runner),
            (Some(PathBuf::from("/r")), Some("box".to_string()))
        );
        assert_eq!(cfg(&[("LEARN_HOLDOUT_PCT", "-4")]).holdout_pct, 0);
        assert_eq!(cfg(&[("LEARN_HOLDOUT_PCT", "x")]).holdout_pct, 30);
        assert_eq!(cfg(&[("LEARN_HOLDOUT_PCT", " 12 ")]).holdout_pct, 12);
        let pct = |v: &str| cfg(&[("LEARN_HOLDOUT_PCT", v)]).holdout_pct;
        assert_eq!(
            [
                pct("+5"),
                pct("1_0"),
                pct("1__0"),
                pct("_1"),
                pct(""),
                pct("99999999999999999999"),
                pct("-99999999999999999999"),
                pct("1.5")
            ],
            [5, 10, 30, 30, 30, 90, 0, 30]
        );
    }

    #[test]
    fn sources_default_to_all_and_parse_leniently() {
        let all = ["claude", "codex", "pi"].map(String::from).to_vec();
        assert_eq!(cfg(&[]).sources, all);
        assert_eq!(cfg(&[("SUTDOL_SOURCES", " , ")]).sources, all);
        assert_eq!(cfg(&[("SUTDOL_SOURCES", "bogus")]).sources, all);
        assert_eq!(cfg(&[("SUTDOL_SOURCES", "claude")]).sources, ["claude"]);
        assert_eq!(
            cfg(&[("SUTDOL_SOURCES", " Codex , bogus")]).sources,
            ["codex"]
        );
        assert_eq!(
            cfg(&[("SUTDOL_SOURCES", "pi,claude,pi")]).sources,
            ["pi", "claude"]
        );
    }

    #[test]
    fn codex_and_pi_dirs_follow_their_env_then_defaults() {
        let c = cfg(&[("HOME", "/h")]);
        assert_eq!(c.codex_dir, PathBuf::from("/h/.codex/sessions"));
        assert_eq!(c.pi_dir, PathBuf::from("/h/.pi/agent/sessions"));
        let c = cfg(&[("HOME", "/h"), ("CODEX_HOME", "/ch")]);
        assert_eq!(c.codex_dir, PathBuf::from("/ch/sessions"));
        let c = cfg(&[
            ("CODEX_HOME", "/ch"),
            ("CODEX_SESSIONS_DIR", "/cs"),
            ("PI_CODING_AGENT_SESSION_DIR", "/ps"),
        ]);
        assert_eq!(
            (c.codex_dir, c.pi_dir),
            (PathBuf::from("/cs"), PathBuf::from("/ps"))
        );
    }
}
