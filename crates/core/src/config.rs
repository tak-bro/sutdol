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
    /// LANE_RUNNER.
    pub lane_runner: String,
    /// The agent-config checkout: AGENT_CONFIG, else ~/workspace/tak-bro/agent-config (IMPROVE_REPO overrides below).
    pub agent_config: PathBuf,
    /// IMPROVE_REPO, default = `agent_config`.
    pub improve_repo: PathBuf,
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
}

pub const HOLDOUT_DEFAULT: i64 = 30;

impl Config {
    pub fn from_env() -> Config {
        Config::from_lookup(|k| std::env::var(k).ok())
    }

    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Config {
        // Python `os.environ.get(k) or default`: an empty value counts as unset.
        let set = |k: &str| get(k).filter(|v| !v.is_empty());
        let home = PathBuf::from(set("HOME").unwrap_or_default());
        let agent_config = set("AGENT_CONFIG").map_or_else(
            || home.join("workspace/tak-bro/agent-config"),
            PathBuf::from,
        );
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
                Some(v) => v
                    .trim()
                    .parse::<i64>()
                    .map_or(HOLDOUT_DEFAULT, |n| n.clamp(0, 90)),
            },
            issue_cmd: get("LEARN_ISSUE_CMD").filter(|v| !v.is_empty()),
            model_cmd: set("IMPROVE_MODEL_CMD"),
            lane_runner: set("LANE_RUNNER").unwrap_or_else(|| "louis-lemon".into()),
            improve_repo: set("IMPROVE_REPO").map_or_else(|| agent_config.clone(), PathBuf::from),
            agent_config,
            improve_base: set("IMPROVE_BASE").unwrap_or_else(|| "origin/main".into()),
            ci_cmd: set("CI_CMD"),
            ci_lock_wait: set("CI_LOCK_WAIT")
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(7200),
            gh_cmd: set("GH_CMD").unwrap_or_else(|| "gh".into()),
            notify_cmd: set("NOTIFY_CMD"),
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
    fn python_defaults() {
        let c = cfg(&[("HOME", "/h")]);
        assert_eq!(c.state_dir, PathBuf::from("/h/.claude/state/learn"));
        assert_eq!(c.projects_dir, PathBuf::from("/h/.claude/projects"));
        assert_eq!(
            c.agent_config,
            PathBuf::from("/h/workspace/tak-bro/agent-config")
        );
        assert_eq!(c.improve_repo, c.agent_config);
        assert_eq!(
            (c.model.as_str(), c.holdout_pct, c.ci_lock_wait),
            ("haiku", 30, 7200)
        );
        assert_eq!(
            (
                c.lane_runner.as_str(),
                c.improve_base.as_str(),
                c.gh_cmd.as_str()
            ),
            ("louis-lemon", "origin/main", "gh")
        );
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
            (PathBuf::from("/s"), PathBuf::from("/a"), 90)
        );
        assert_eq!(cfg(&[("LEARN_HOLDOUT_PCT", "-4")]).holdout_pct, 0);
        assert_eq!(cfg(&[("LEARN_HOLDOUT_PCT", "x")]).holdout_pct, 30);
        assert_eq!(cfg(&[("LEARN_HOLDOUT_PCT", " 12 ")]).holdout_pct, 12);
    }
}
