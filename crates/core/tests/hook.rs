//! `sutdol hook` against learn-recall.py. The vectors in fixtures/hook-vectors.json are the Python hook's output on
//! fixtures/hook-cases.json (learn-recall.py with its HEADER set to sutdol's English one; the generator is
//! scripts/hook-vectors.py): the text of every call, the shown files and exposures.jsonl.

use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use sutdol_core::hook;

fn fixture(name: &str) -> Value {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    serde_json::from_str(&fs::read_to_string(p).unwrap()).unwrap()
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sutdol-hook-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn every_case_matches_learn_recall_py() {
    let cases = fixture("hook-cases.json");
    let want = fixture("hook-vectors.json");
    let cases = cases.as_array().unwrap();
    assert_eq!(cases.len(), want.as_array().unwrap().len());
    for (case, want) in cases.iter().zip(want.as_array().unwrap()) {
        let name = case["name"].as_str().unwrap();
        let dir = tmp(name);
        fs::write(dir.join("recall.json"), case["recall"].as_str().unwrap()).unwrap();
        let mut texts = Vec::new();
        for step in case["steps"].as_array().unwrap() {
            let now = step["now"].as_i64().unwrap();
            let text = match step["payload"].as_object() {
                Some(p) => hook::recall(p, &dir, now).unwrap_or_else(|_| "ERROR".into()),
                None => String::new(),
            };
            texts.push(Value::String(text));
        }
        let got_texts: Vec<String> = texts
            .iter()
            .map(|t| t.as_str().unwrap().to_string())
            .collect();
        let want_texts: Vec<String> = want["texts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| {
                let t = t.as_str().unwrap();
                if t.starts_with("ERROR") {
                    "ERROR".to_string()
                } else {
                    t.to_string()
                }
            })
            .collect();
        assert_eq!(got_texts, want_texts, "{name}: texts");
        for (session, body) in want["shown"].as_object().unwrap() {
            let got = fs::read_to_string(dir.join("shown").join(session)).unwrap_or_default();
            assert_eq!(got, body.as_str().unwrap(), "{name}: shown/{session}");
        }
        let got = fs::read_to_string(dir.join("exposures.jsonl")).unwrap_or_default();
        assert_eq!(
            got,
            want["exposures"].as_str().unwrap(),
            "{name}: exposures"
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}

#[test]
fn run_wraps_the_text_and_never_fails() {
    let dir = tmp("run");
    fs::write(
        dir.join("recall.json"),
        r#"{"holdout_pct": 0, "scopes": {"tool:Bash": [{"id": "a", "text": "quote paths"}]}}"#,
    )
    .unwrap();
    let payload = br#"{"hook_event_name": "PreToolUse", "session_id": "s1", "tool_name": "Bash", "tool_input": {"command": "ls"}}"#;
    let out = hook::run(payload, false, &dir, &dir, 1_766_100_000);
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["hookSpecificOutput"]["hookEventName"], "PreToolUse");
    assert!(
        v["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap()
            .ends_with("- (tool:Bash) quote paths")
    );
    // anything broken is silence, never an error
    for bad in [&b"not json"[..], b"[1, 2]", b"{}", b"{\"session_id\": 5}"] {
        assert_eq!(hook::run(bad, false, &dir, &dir, 1), "", "{bad:?}");
        assert_eq!(hook::run(bad, true, &dir, &dir, 1), "", "codex {bad:?}");
    }
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn parallel_calls_never_record_a_lesson_twice() {
    let dir = tmp("parallel");
    fs::write(
        dir.join("recall.json"),
        r#"{"holdout_pct": 30, "scopes": {"tool:Edit": [{"id": "e0", "text": "a"}, {"id": "e1", "text": "b"}, {"id": "e2", "text": "c"}, {"id": "e3", "text": "d"}]}}"#,
    )
    .unwrap();
    let payload: Value = serde_json::from_str(r#"{"hook_event_name": "PreToolUse", "session_id": "p1", "tool_name": "Edit", "tool_input": {}}"#).unwrap();
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| hook::recall(payload.as_object().unwrap(), &dir, 1).unwrap());
        }
    });
    let rows = fs::read_to_string(dir.join("exposures.jsonl")).unwrap();
    let mut obs: Vec<&str> = rows
        .lines()
        .map(|l| {
            l.split("\"obs\": \"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap()
        })
        .collect();
    obs.sort();
    assert_eq!(
        obs,
        ["e0", "e1", "e2", "e3"],
        "each lesson recorded once across 8 parallel calls"
    );
    fs::remove_dir_all(&dir).unwrap();
}

/// Python's str.split() whitespace (\x1c–\x1f included) separates shown ids; an unreadable shown file silences the hook.
#[test]
fn shown_file_splits_like_python_and_bad_utf8_is_silent() {
    let dir = tmp("shown");
    fs::write(
        dir.join("recall.json"),
        r#"{"holdout_pct": 0, "scopes": {"tool:Read": [{"id": "a", "text": "x"}, {"id": "b", "text": "y"}]}}"#,
    )
    .unwrap();
    fs::create_dir_all(dir.join("shown")).unwrap();
    let payload: Value = serde_json::from_str(r#"{"hook_event_name": "PreToolUse", "session_id": "s1", "tool_name": "Read", "tool_input": {}}"#).unwrap();
    fs::write(dir.join("shown/s1"), "a\u{1c}b").unwrap();
    assert_eq!(
        hook::recall(payload.as_object().unwrap(), &dir, 1).unwrap(),
        "",
        "a and b already shown"
    );
    fs::write(dir.join("shown/s1"), b"\xff\xfe").unwrap();
    assert!(hook::recall(payload.as_object().unwrap(), &dir, 1).is_err());
    fs::remove_dir_all(&dir).unwrap();
}

/// Codex: the hook's session UUID becomes retain's `codex-<rollout stem>`; exec sessions and look-alikes do not.
#[test]
fn codex_session_maps_interactive_rollouts_only() {
    let root = tmp("codex");
    let sid = "0193aaaa-bbbb-7ccc-8ddd-eeeeeeeeeeee";
    let day = root.join("2026/12/18");
    fs::create_dir_all(&day).unwrap();
    let rollout = day.join(format!("rollout-2026-12-18T01-00-00-{sid}.jsonl"));
    let meta =
        |extra: &str| format!(r#"{{"type": "session_meta", "payload": {{"id": "{sid}"{extra}}}}}"#);
    let map = |v: Value| v.as_object().unwrap().clone();
    let payload =
        map(serde_json::json!({"session_id": sid, "transcript_path": rollout.to_str().unwrap()}));
    let root_c = fs::canonicalize(&root).unwrap();
    fs::write(&rollout, meta("") + "\n").unwrap();
    let want = format!("codex-rollout-2026-12-18T01-00-00-{sid}");
    let given = map(
        serde_json::json!({"session_id": sid, "transcript_path": fs::canonicalize(&rollout).unwrap().to_str().unwrap()}),
    );
    assert_eq!(
        hook::codex_session(&given, &root_c).unwrap(),
        want,
        "given path"
    );
    let globbed = map(serde_json::json!({"session_id": sid}));
    assert_eq!(
        hook::codex_session(&globbed, &root_c).unwrap(),
        want,
        "found under the root"
    );
    // only the first line is read, so a long session's rollout is mapped at any size
    fs::File::options()
        .write(true)
        .open(&rollout)
        .unwrap()
        .set_len(65 << 20)
        .unwrap();
    assert_eq!(
        hook::codex_session(&given, &root_c).unwrap(),
        want,
        "over 64 MiB"
    );
    for extra in [
        r#", "originator": "codex_exec""#,
        r#", "source": "exec""#,
        r#", "source": {"x": 1}"#,
    ] {
        fs::write(&rollout, meta(extra) + "\n").unwrap();
        assert_eq!(
            hook::codex_session(&payload, &root_c).unwrap(),
            "",
            "{extra}"
        );
    }
    let numeric_path = map(serde_json::json!({"session_id": sid, "transcript_path": 7}));
    assert!(
        hook::codex_session(&numeric_path, &root_c).is_err(),
        "Python's Path(7) raises"
    );
    let bad = map(serde_json::json!({"session_id": "not-a-uuid"}));
    assert_eq!(hook::codex_session(&bad, &root_c).unwrap(), "");
    fs::remove_dir_all(&root).unwrap();
}
