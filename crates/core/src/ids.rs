//! Ports learn.py `short_id` and `nonce`.

use sha1::{Digest, Sha1};
use std::io::Read;

/// sha1 of the parts joined by "|" (no escaping), first 16 hex digits.
pub fn short_id(parts: &[&str]) -> String {
    let digest = Sha1::digest(parts.join("|").as_bytes());
    hex(&digest)[..16].to_string()
}

/// A per-prompt marker: 6 random bytes as hex. Reads the OS entropy source directly (no extra dependency).
pub fn nonce() -> String {
    let mut bytes = [0u8; 6];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .expect("read /dev/urandom");
    hex(&bytes)
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // python3: hashlib.sha1("s1|s1-b1|error".encode()).hexdigest()[:16]
    #[test]
    fn short_id_matches_python() {
        assert_eq!(short_id(&["s1", "s1-b1", "error"]), "df6f2487ea67be13");
        assert_eq!(short_id(&["세션", "🙂", "x"]), "763e2eef4522ddbb");
    }

    #[test]
    fn nonce_is_12_hex_and_varies() {
        let (a, b) = (nonce(), nonce());
        assert_eq!(a.len(), 12);
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }
}
