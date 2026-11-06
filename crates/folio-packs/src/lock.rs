//! `folio.lock` (ADR-0013): the index version and the packs a project's documents use,
//! so that `folio fetch --locked` installs exactly those packs, and a later folio (with a
//! newer pinned index) compiles the project with the locked index.
//!
//! ```text
//! # folio.lock: data packs used by this project (folio fetch --lock); do not edit
//! index tl2023.1 <index sha256>
//! pack cm-super@sfrm <sha256>
//! ```

use std::fmt::Write as _;

/// A lock file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lock {
    /// The index version and its SHA-256.
    pub index: Option<(String, String)>,
    /// (pack name, SHA-256), sorted.
    pub packs: Vec<(String, String)>,
}

/// The file name.
pub const FILE: &str = "folio.lock";

impl Lock {
    pub fn parse(text: &str) -> Result<Lock, String> {
        let mut l = Lock::default();
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let f: Vec<&str> = line.split_whitespace().collect();
            match f.as_slice() {
                ["index", v, h] => l.index = Some(((*v).to_string(), (*h).to_string())),
                ["pack", name, h] if h.len() == 64 => {
                    l.packs.push(((*name).to_string(), (*h).to_string()));
                }
                _ => return Err(format!("{FILE}:{}: cannot parse `{line}`", n + 1)),
            }
        }
        l.packs.sort();
        l.packs.dedup();
        Ok(l)
    }

    pub fn write(&self) -> String {
        let mut s = String::from(
            "# folio.lock: data packs used by this project (folio fetch --lock); do not edit\n",
        );
        if let Some((v, h)) = &self.index {
            let _ = writeln!(s, "index {v} {h}");
        }
        for (n, h) in &self.packs {
            let _ = writeln!(s, "pack {n} {h}");
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ADR-0013: the lock file round-trips.
    #[test]
    fn s8_1_lock_round_trip() {
        let h = "a".repeat(64);
        let l = Lock {
            index: Some(("tl2023.1".into(), h.clone())),
            packs: vec![("cm-super@sfrm".into(), h.clone())],
        };
        assert_eq!(Lock::parse(&l.write()), Ok(l));
        assert!(Lock::parse("pack x short\n").is_err());
    }
}
