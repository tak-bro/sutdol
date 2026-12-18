//! Ports learn.py `write_recall` (slice 05). Until then consolidate calls it at Python's call site and nothing is
//! written.

use crate::config::Config;
use rusqlite::Connection;

/// Entries written to recall.json; 0 until slice 05 ports the writer.
pub fn write_recall(_con: &Connection, _cfg: &Config) -> rusqlite::Result<usize> {
    Ok(0)
}
