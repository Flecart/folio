//! The pack index this source tree pins (`dist/packs-pin.txt`, compiled in): its version
//! and SHA-256, the default mirrors and the trusted Minisign public keys (ADR-0013).

/// The pin file.
pub const PIN: &str = include_str!("../../../dist/packs-pin.txt");

/// A parsed pin file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pin {
    /// The index version (`tl2023.1`).
    pub index: String,
    /// The SHA-256 of the index file.
    pub sha256: String,
    /// The mirrors, in order.
    pub urls: Vec<String>,
    /// Trusted Minisign public keys (base64, the second line of a `.pub` file).
    pub keys: Vec<String>,
}

impl Pin {
    /// Parses `key value` lines (`#` comments).
    pub fn parse(text: &str) -> Pin {
        let mut p = Pin::default();
        for l in text.lines().map(str::trim) {
            if l.starts_with('#') || l.is_empty() {
                continue;
            }
            let (k, v) = l.split_once(char::is_whitespace).unwrap_or((l, ""));
            let v = v.trim().to_string();
            match k {
                "index" => p.index = v,
                "sha256" => p.sha256 = v,
                "url" => p.urls.push(v),
                "key" => p.keys.push(v),
                _ => {}
            }
        }
        p
    }

    /// The compiled-in pin.
    pub fn builtin() -> Pin {
        Pin::parse(PIN)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ADR-0013: the pin is complete.
    #[test]
    fn s8_1_builtin_pin() {
        let p = Pin::builtin();
        assert!(!p.index.is_empty());
        assert_eq!(p.sha256.len(), 64);
        assert!(p.urls.iter().all(|u| u.starts_with("https://")));
    }
}
