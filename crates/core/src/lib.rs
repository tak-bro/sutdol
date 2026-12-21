//! sutdol engine: observe agent sessions, distill lessons, judge them by holdout, apply the winners.
//!
//! M1 ports agent-config `claude/tools/learn.py` (retain -> consolidate -> judge) behind a transcript
//! adapter, so later milestones can add other agents and layers without touching the judge.

pub mod act;
pub mod clock;
pub mod config;
pub mod consolidate;
pub mod facts;
pub mod hook;
pub mod human;
pub mod ids;
pub mod judge;
pub mod memory;
pub mod model;
pub mod pyjson;
pub mod pystr;
pub mod recall;
pub mod redact;
pub mod retain;
pub mod runner;
pub mod scopes;
pub mod setup;
pub mod signature;
pub mod source;
pub mod status;
pub mod store;

/// The crate version, shown by `sutdol --version`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use super::VERSION;

    #[test]
    fn version_is_the_package_version() {
        assert_eq!(VERSION, "0.2.0");
    }
}
