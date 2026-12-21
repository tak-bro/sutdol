//! Model-free trials run in an isolated database and never enter the landing pipeline.
use crate::{
    clock::utc_stamp, config::Config, ids::short_id, recall::write_recall, retain,
    source::TranscriptSource, store::connect,
};
use rusqlite::params;

// Match normalized errors only. Never turn arbitrary log text into an instruction.
const PREVENTION: &[(&str, &str, &str)] = &[
    (
        "file has been modified since read",
        "Stale edit",
        "Re-read the changed file and reconcile concurrent edits before retrying a write.",
    ),
    (
        "string to replace not found",
        "Edit target missing",
        "Read the current target and match a unique block including its exact indentation before replacing text.",
    ),
    (
        "file has not been read yet",
        "Blind edit",
        "Read the target file before editing it.",
    ),
    (
        "no matches found:",
        "Unmatched shell glob",
        "Quote literal glob characters in shell arguments. Check matches before expanding a wildcard.",
    ),
    (
        "command not found:",
        "Missing command",
        "Check the executable and project toolchain before retrying a missing command.",
    ),
    (
        "no such file or directory",
        "Missing path",
        "Confirm the working directory and resolve the target path before retrying a failed file operation.",
    ),
    (
        "file does not exist",
        "Missing file",
        "Locate the file in the current checkout before opening it.",
    ),
    (
        "this session is isolated in the worktree",
        "Wrong checkout",
        "Resolve paths from the active worktree root before editing.",
    ),
    (
        "working directory <path> no longer exists",
        "Removed directory",
        "Switch to an existing checkout before running another command after worktree cleanup.",
    ),
    (
        "no commits between",
        "Empty pull request",
        "Compare the head and base branches and verify the intended commits before opening a pull request.",
    ),
    (
        "hook:commit-convention.",
        "Commit hook",
        "Read the repository commit convention and check the subject and body before committing.",
    ),
    (
        "non-fast-forward",
        "Diverged branch",
        "Fetch and inspect the remote changes before retrying a rejected push. Preserve others' commits.",
    ),
    (
        "address already in use",
        "Busy port",
        "Identify the listener and choose an available port before starting another server.",
    ),
    (
        "permission denied",
        "Permission denied",
        "Check the required access and ask for authorization before retrying a denied operation.",
    ),
    (
        "unclosed group",
        "Invalid regular expression",
        "Use fixed-string search for literal text and check escaping before retrying a regular expression.",
    ),
];

/// A fixed label and advice pair shared by scan and local learning.
pub fn prevention(sig: &str) -> Option<(&'static str, &'static str)> {
    let lower = sig.to_ascii_lowercase();
    PREVENTION
        .iter()
        .find(|(needle, _, _)| lower.contains(needle))
        .map(|&(_, label, rule)| (label, rule))
}

/// Use the same tool names as PreToolUse. Never show a command-specific fix on every shell call.
fn target(raw: &str) -> Option<String> {
    let scopes: Vec<String> = serde_json::from_str(raw).ok()?;
    scopes.into_iter().find(|s| {
        (s.starts_with("bash:") && crate::redact::scrub(s) == *s)
            || matches!(
                s.as_str(),
                "tool:Edit" | "tool:Write" | "tool:Read" | "tool:REPL"
            )
    })
}

/// Reject existing links into another trial state before accessing the user's private directory.
pub fn linked_state(cfg: &Config) -> bool {
    cfg.state_dir.is_symlink()
        || ["learn.db", "recall.json", "exposures.jsonl", "shown"]
            .iter()
            .any(|name| cfg.state_dir.join(name).is_symlink())
}

/// Store evidence, score it and publish a fresh hook index. Only fixed advice is eligible.
/// The caller supplies a config rooted in the separate local state directory.
pub fn run(
    cfg: &Config,
    source: &dyn TranscriptSource,
    days: &[String],
) -> Result<(), Box<dyn std::error::Error>> {
    let (events, complete) = retain::walk_days(source, &days.iter().cloned().collect())?;
    if !complete {
        return Err("incomplete input, local lessons unchanged".into());
    }
    if linked_state(cfg) {
        return Err("refusing linked local state".into());
    }
    let mut con = connect(&cfg.state_dir)?;
    let tx = con.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let now = utc_stamp();
    let mut added = 0;
    for e in &events {
        let matched = if e.kind == "error" {
            prevention(&e.sig).zip(target(&e.scopes))
        } else {
            None
        };
        if e.kind != "correction" && matched.is_none() {
            continue;
        }
        // Recurrence is scoped to the same program/tool and failure family, across agents.
        let sig = matched
            .as_ref()
            .map(|((label, _), scope)| short_id(&[scope, label]));
        if tx.execute(
            "INSERT OR IGNORE INTO events(id,session,day,ts,kind,sig) VALUES(?,?,?,?,?,?)",
            params![e.id, e.session, e.day, e.ts, e.kind, sig],
        )? == 0
        {
            continue;
        }
        added += 1;
        let Some(((_, rule), scope)) = matched else {
            continue;
        };
        let id = short_id(&["local", &scope, rule]);
        tx.execute(
            "INSERT OR IGNORE INTO observations(id,scope,text,kind,status,created,updated)
            VALUES(?,?,?,'lesson','candidate',?,?)",
            params![id, scope, rule, now, now],
        )?;
        tx.execute(
            "INSERT INTO facts(id,event,scope,session,day,consolidated) VALUES(?1,?1,?2,?3,?4,1)",
            params![e.id, scope, e.session, e.day],
        )?;
        tx.execute(
            "INSERT INTO evidence(obs,fact) VALUES(?,?)",
            params![id, e.id],
        )?;
    }
    for day in days {
        tx.execute(
            "INSERT OR IGNORE INTO days(day,events_done) VALUES(?,1)",
            [day],
        )?;
    }
    let new = tx.execute(
        "UPDATE observations SET status='active',updated=? WHERE status='candidate'
         AND id IN (SELECT v.obs FROM evidence v JOIN facts f ON v.fact=f.id
                    GROUP BY v.obs HAVING COUNT(DISTINCT f.session)>=2)",
        [&now],
    )?;
    // Expired exposures must not manufacture another verdict on an unchanged rerun.
    let now = crate::clock::utc_now();
    let cutoff = crate::act::exposure_cutoff(now);
    let decided = super::score(cfg, &tx, Some(&cutoff))?;
    let retired = decided.iter().filter(|d| d.starts_with("retired ")).count();
    let winners = decided.iter().filter(|d| d.starts_with("winner ")).count();
    tx.commit()?;
    crate::act::cleanup(cfg, now);
    let ready = write_recall(&con, cfg)?;
    println!(
        "local: {added} new events · {new} new trials · {ready} recall entries · {retired} retired · {winners} winners"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn program_scopes_cannot_carry_recognized_credentials() {
        let scope = format!("bash:ghp_{}", "x".repeat(32));
        assert!(super::target(&serde_json::json!([scope]).to_string()).is_none());
    }
}
