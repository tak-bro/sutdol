//! Ports learn.py `read_exposures`, `one_sided_p`, `arm_counts` and the verdict half of `cmd_judge`.
//!
//! The acting loop, `cleanup` and `SI.notify` live in `act.rs`; `run` calls them in Python's order.

pub mod local;

use crate::act::{act_all, cleanup, notify};
use crate::clock::{utc_now, utc_stamp};
use crate::config::Config;
use crate::consolidate::{note, set_status};
use crate::memory::follow_proposed;
use crate::pyjson::py_str;
use crate::pystr::clip;
use crate::recall::write_recall;
use crate::runner::runner_ok;
use crate::store::connect;
use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

/// Exposed sessions per arm before a verdict.
const MIN_ARM: i64 = 15;
/// One-sided two-proportion z-test threshold.
const P_DECIDE: f64 = 0.1;

/// One exposure row (`exposures.jsonl`): the arm, the session, the first-shown time, the observation.
pub struct Exposure {
    arm: String,
    ts: String,
    pub(crate) obs: Option<String>,
    session: String,
}

/// `read_exposures`: strict UTF-8 (invalid bytes are an error, like Python's UnicodeDecodeError); a missing or
/// unreadable file is no exposures; a line that is not a JSON object, or has another arm or a non-string ts, is skipped.
pub fn read_exposures(cfg: &Config) -> Result<Vec<Exposure>, std::str::Utf8Error> {
    let Ok(bytes) = std::fs::read(cfg.state_dir.join("exposures.jsonl")) else {
        return Ok(Vec::new());
    };
    let text = std::str::from_utf8(&bytes)?;
    Ok(text
        .split(['\n', '\r'])
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter_map(|row| {
            let arm = row
                .get("arm")?
                .as_str()
                .filter(|a| matches!(*a, "treat" | "holdout"))?;
            let ts = row.get("ts")?.as_str()?;
            Some(Exposure {
                arm: arm.into(),
                ts: ts.into(),
                obs: row.get("obs").and_then(Value::as_str).map(String::from),
                // `str(r.get("session"))`: a missing key reads as None
                session: row.get("session").map_or_else(|| "None".into(), py_str),
            })
        })
        .collect())
}

/// P-value for "arm a recurs less than arm b" (pooled two-proportion z-test); 1.0 when it cannot say.
pub fn one_sided_p(k_a: i64, n_a: i64, k_b: i64, n_b: i64) -> f64 {
    if n_a == 0 || n_b == 0 {
        return 1.0;
    }
    let (fa, fb) = (n_a as f64, n_b as f64);
    let p = (k_a + k_b) as f64 / (n_a + n_b) as f64;
    if p <= 0.0 || p >= 1.0 {
        return 1.0;
    }
    let se = (p * (1.0 - p) * (1.0 / fa + 1.0 / fb)).sqrt();
    let z = (k_b as f64 / fb - k_a as f64 / fa) / se;
    0.5 * libm::erfc(z / 2.0_f64.sqrt())
}

/// Python `round(x, 4)`: the exact decimal value rounded half to even, back to the nearest float.
fn round4(x: f64) -> f64 {
    format!("{x:.4}").parse().unwrap_or(x)
}

/// Per arm: [sessions, sessions where a signature of the observation recurred after the first exposure, sessions where
/// a person corrected the agent after it].
type Arm = [i64; 3];

fn arm_counts(
    con: &Connection,
    obs_id: &str,
    exposures: &[Exposure],
    retained: &HashSet<String>,
) -> rusqlite::Result<(Arm, Arm)> {
    let sigs: Vec<Option<String>> = con
        .prepare(
            "SELECT DISTINCT e.sig FROM evidence v JOIN facts f ON f.id = v.fact \
             JOIN events e ON e.id = f.event WHERE v.obs = ?",
        )?
        .query_map([obs_id], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    // The hook writes UTC seconds. Remove Z so a positive fractional suffix sorts later.
    // Keep the first assignment even when shown/ expires and the percentage changes.
    let mut first: BTreeMap<&str, (&str, &str)> = BTreeMap::new();
    for r in exposures {
        let day: String = r.ts.chars().take(10).collect();
        if r.obs.as_deref() == Some(obs_id) && retained.contains(&day) {
            let ts = r.ts.trim_end_matches('Z');
            let entry = first.entry(&r.session).or_insert((&r.arm, ts));
            if ts < entry.1 {
                *entry = (&r.arm, ts);
            }
        }
    }
    let (mut treat, mut holdout) = ([0; 3], [0; 3]);
    let mut events = con.prepare(
        "SELECT e.ts,e.sig,e.kind FROM events e JOIN days d ON d.day=e.day
        WHERE e.session=? AND d.events_done=1",
    )?;
    for (session, (arm, ts)) in first {
        let out = if arm == "treat" {
            &mut treat
        } else {
            &mut holdout
        };
        out[0] += 1;
        let mut rows = events.query([session])?;
        let (mut recurred, mut corrected) = (false, false);
        while let Some(row) = rows.next()? {
            let Some(stamp) = row.get::<_, Option<String>>(0)? else {
                continue;
            };
            let stamp = stamp.trim_end_matches('Z');
            let stamp = if stamp.contains('.') {
                stamp.trim_end_matches('0').trim_end_matches('.')
            } else {
                stamp
            };
            if stamp <= ts {
                continue;
            }
            let sig = row.get::<_, Option<String>>(1)?;
            recurred |= sig.is_some() && sigs.contains(&sig);
            corrected |= row.get::<_, Option<String>>(2)?.as_deref() == Some("correction");
            if recurred && corrected {
                break;
            }
        }
        out[1] += i64::from(recurred);
        out[2] += i64::from(corrected);
    }
    Ok((treat, holdout))
}

fn evaluate([n_t, k_t, c_t]: Arm, [n_h, k_h, c_h]: Arm) -> Option<(&'static str, f64, f64)> {
    if n_t.min(n_h) < MIN_ARM {
        return None;
    }
    let p_win = one_sided_p(k_t, n_t, k_h, n_h);
    let p_loss = one_sided_p(k_h, n_h, k_t, n_t);
    let mut verdict = if p_win < P_DECIDE {
        "win"
    } else if p_loss < P_DECIDE {
        "loss"
    } else {
        "open"
    };
    if verdict == "win" && one_sided_p(c_h, n_h, c_t, n_t) < P_DECIDE {
        verdict = "guard"; // fewer recurrences but more corrections
    }
    Some((verdict, p_win, p_loss))
}

/// Run independent synthetic cases through the judge without reading or writing state.
pub fn demo() {
    println!("sutdol demo · synthetic sessions · offline");
    println!("Lesson: Switch to a feature branch before running gh pr create.");
    println!();
    println!("         Repeat mistake    Human correction");
    println!("Result   Shown   Hidden    Shown   Hidden");
    for (shown, hidden) in [
        ([10, 1, 1], [20, 10, 1]),
        ([20, 9, 1], [20, 10, 1]),
        ([20, 2, 1], [20, 10, 1]),
        ([20, 10, 1], [20, 2, 1]),
        ([20, 2, 9], [20, 10, 1]),
    ] {
        let result = evaluate(shown, hidden).map_or("wait", |(v, _, _)| v);
        let ([n, k, c], [m, l, d]) = (shown, hidden);
        println!("{result:<8} {k:>2}/{n}   {l:>2}/{m}     {c:>2}/{n}   {d:>2}/{m}");
    }
    println!();
    println!("wait = need {MIN_ARM} sessions per group · open = no clear difference");
    println!("guard = fewer mistakes, but more human corrections");
    println!("Promotion or retirement takes two consecutive wins or losses with new data.");
}

struct Prev {
    verdict: Option<String>,
    counts: [Option<i64>; 4],
}

/// `cmd_judge`. Returns the decided lines (`retired <id>`, `winner <id>`, then what acting did), or None when this
/// host is not the lane runner.
pub fn run(cfg: &Config) -> Result<Option<Vec<String>>, Box<dyn std::error::Error>> {
    if !runner_ok(cfg.lane_runner.as_deref()) {
        return Ok(None);
    }
    let con = connect(&cfg.state_dir)?;
    let mut decided = score(cfg, &con, None)?;
    // a PR merged since the last run is settled before act_all looks at winners
    decided.extend(follow_proposed(cfg, &con));
    decided.extend(act_all(cfg, &con)?);
    write_recall(&con, cfg)?;
    cleanup(cfg, utc_now());
    if !decided.is_empty() {
        let body = decided.join("\n");
        notify(
            cfg,
            &format!("learn: {} decided", decided.len()),
            clip(&body, 500),
            false,
        );
    }
    println!(
        "judge: {}",
        if decided.is_empty() {
            "nothing decided".to_string()
        } else {
            decided.join("; ")
        }
    );
    Ok(Some(decided))
}

fn retained_days(con: &Connection) -> rusqlite::Result<HashSet<String>> {
    con.prepare("SELECT day FROM days WHERE events_done = 1")?
        .query_map([], |r| r.get(0))?
        .collect()
}

// Only statistical decisions. Local trials stop here, before any external actions.
fn score(
    cfg: &Config,
    con: &Connection,
    local_cutoff: Option<&str>,
) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let exposures = read_exposures(cfg)?;
    let mut retained = retained_days(con)?;
    if let Some(cutoff) = local_cutoff {
        retained.retain(|day| day.as_str() >= cutoff);
    }
    let observations: Vec<(String, Option<String>, Option<String>)> = con
        .prepare(
            "SELECT id, text, status FROM observations WHERE status IN ('active', 'winner') \
             AND kind = 'lesson' ORDER BY id",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    let mut decided = Vec::new();
    for (id, text, status) in observations {
        let (t, h) = arm_counts(con, &id, &exposures, &retained)?;
        let ([n_t, k_t, c_t], [n_h, k_h, c_h]) = (t, h);
        let Some((verdict, p_win, p_loss)) = evaluate(t, h) else {
            continue;
        };
        let prev: Option<Prev> = con
            .query_row(
                "SELECT verdict, n_t, k_t, n_h, k_h FROM verdicts WHERE obs = ? ORDER BY rowid DESC LIMIT 1",
                [&id],
                |r| {
                    Ok(Prev {
                        verdict: r.get(0)?,
                        counts: [r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?],
                    })
                },
            )
            .optional()?;
        if prev.as_ref().is_some_and(|p| {
            let counts = [Some(n_t), Some(k_t), Some(n_h), Some(k_h)];
            // Losing old sessions alone cannot confirm a local win or loss.
            let only_shrank =
                local_cutoff.is_some() && counts.iter().zip(&p.counts).all(|(new, old)| new <= old);
            p.verdict.as_deref() == Some(verdict) && (p.counts == counts || only_shrank)
        }) {
            continue; // no new data since the last test
        }
        con.execute(
            "INSERT INTO verdicts VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            rusqlite::params![
                id,
                utc_stamp(),
                n_t,
                k_t,
                n_h,
                k_h,
                round4(p_win),
                round4(p_loss),
                verdict
            ],
        )?;
        let settled = prev.is_some_and(|p| p.verdict.as_deref() == Some(verdict));
        if verdict == "guard" {
            note(
                con,
                &id,
                &text,
                &status,
                &format!(
                    "guard: corrected treat {c_t}/{n_t} vs holdout {c_h}/{n_h} (p {:.3})",
                    one_sided_p(c_h, n_h, c_t, n_t)
                ),
            )?;
        }
        let why = format!(
            "holdout: treat {k_t}/{n_t} vs holdout {k_h}/{n_h} (p {:.3}, twice)",
            p_win.min(p_loss)
        );
        if verdict == "loss" && settled {
            set_status(con, &id, "retired", &why)?;
            decided.push(format!("retired {id}"));
        } else if verdict == "win" && settled && status.as_deref() == Some("active") {
            set_status(con, &id, "winner", &why)?;
            decided.push(format!("winner {id}"));
        }
    }
    Ok(decided)
}

/// A live snapshot, including groups too small to have a stored verdict. Never settles a trial.
pub fn impact(cfg: &Config) -> Result<(), Box<dyn std::error::Error>> {
    use rusqlite::OpenFlags;
    let path = cfg.state_dir.join("learn.db");
    if !path.try_exists()? {
        println!("No trials yet.");
        return Ok(());
    }
    let con = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let tx = con.unchecked_transaction()?;
    let retained = retained_days(&tx)?;
    let exposures = read_exposures(cfg)?;
    let mut st = tx.prepare("SELECT id,scope,status,text FROM observations WHERE kind='lesson' AND status!='candidate' ORDER BY status,scope,id")?;
    let mut rows = st.query([])?;
    let mut count = 0;
    println!("Lesson impact · shown vs hidden · completed days only");
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let (t, h) = arm_counts(&tx, &id, &exposures, &retained)?;
        let ([n, k, c], [m, l, d]) = (t, h);
        let rate = |hits: i64, total: i64| {
            if total == 0 {
                "—".to_string()
            } else {
                format!(
                    "{hits}/{total} ({:.0}%)",
                    100.0 * hits as f64 / total as f64
                )
            }
        };
        let verdict = evaluate(t, h).map_or_else(
            || {
                format!(
                    "wait · need {} shown, {} hidden",
                    (MIN_ARM - n).max(0),
                    (MIN_ARM - m).max(0)
                )
            },
            |(v, _, _)| v.to_string(),
        );
        let field = |i: usize| -> rusqlite::Result<String> {
            Ok(row
                .get::<_, Option<String>>(i)?
                .unwrap_or_default()
                .escape_debug()
                .to_string())
        };
        println!("\n{} [{}]  {}", field(1)?, field(2)?, field(3)?);
        println!("  Repeat mistake    {} vs {}", rate(k, n), rate(l, m));
        println!("  Human correction  {} vs {}", rate(c, n), rate(d, m));
        println!("  Current sample    {verdict}");
        count += 1;
    }
    if count == 0 {
        println!("No trials yet.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Expected values: python3 learn.one_sided_p / round (Python reference learn.py @ 83eeea20).
    #[test]
    fn p_value_matches_python() {
        assert_eq!(one_sided_p(0, 10, 0, 10), 1.0);
        assert_eq!(one_sided_p(1, 0, 1, 5), 1.0);
        let p = one_sided_p(2, 20, 12, 20);
        assert!((p - 0.000458).abs() < 1e-6, "{p}");
        assert!(one_sided_p(12, 20, 2, 20) > 0.99);
        assert_eq!(round4(0.03125), 0.0312); // a tie rounds to even
        assert_eq!(round4(0.5), 0.5);
    }
}
