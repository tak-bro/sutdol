//! Ports self-improve.py `runner_ok`: the lane runs only on the host named by LANE_RUNNER.

use std::process::Command;

/// True when this host is the lane runner; otherwise prints one line on stderr and returns false (caller exits 0).
pub fn runner_ok(want: &str) -> bool {
    let host = local_host_name();
    let ok = host == want;
    if !ok {
        eprintln!("self-improve: runner({want}) is not this host({host}) — skipped");
    }
    ok
}

/// `scutil --get LocalHostName`, else the short hostname.
pub(crate) fn local_host_name() -> String {
    let scutil = Command::new("/usr/sbin/scutil")
        .args(["--get", "LocalHostName"])
        .output();
    match scutil {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).trim().to_string(),
        other => {
            let why = other.map_or_else(|e| e.to_string(), |o| format!("exit {}", o.status));
            let full = Command::new("hostname")
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
            let host = full
                .unwrap_or_default()
                .split('.')
                .next()
                .unwrap_or("")
                .to_string();
            eprintln!("self-improve: scutil failed ({why}) — using hostname {host}");
            host
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_host_is_the_runner_and_another_name_is_not() {
        let host = local_host_name();
        assert!(runner_ok(&host));
        assert!(!runner_ok("no-such-host-name"));
    }
}
