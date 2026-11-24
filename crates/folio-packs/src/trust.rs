//! Index verification (ADR-0013). An index is accepted when it carries a valid Minisign
//! signature by a trusted key (the pin's keys, plus `FOLIO_PACKS_PUBKEY`), and, for the
//! pinned version, when its SHA-256 is the pinned one. Packs need no signature: the
//! accepted index gives each pack's SHA-256.

use crate::pin::Pin;
use crate::sha256::sha256_hex;
use minisign_verify::{PublicKey, Signature};

/// Why an index was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejected(pub String);

impl std::fmt::Display for Rejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// The trusted keys: the pin's, then those of `FOLIO_PACKS_PUBKEY` (base64 keys or
/// `.pub` file contents, separated by whitespace or `,`).
pub fn trusted_keys(pin: &Pin, env: Option<&str>) -> Vec<String> {
    let mut k = pin.keys.clone();
    if let Some(e) = env {
        k.extend(
            e.split([',', ' ', '\n'])
                .map(str::trim)
                .filter(|s| s.len() > 40 && !s.starts_with("untrusted")) // keep: a key line
                .map(str::to_string),
        );
    }
    k
}

/// Checks `index` (the bytes of the index file of version `version`) and its
/// signature `sig` (a `.minisig` file).
pub fn verify_index(
    index: &[u8],
    version: &str,
    sig: Option<&str>,
    pin: &Pin,
    keys: &[String],
) -> Result<(), Rejected> {
    if version == pin.index {
        let got = sha256_hex(index);
        if got != pin.sha256 {
            return Err(Rejected(format!(
                "index {version}: SHA-256 {got} is not the one this folio pins ({})",
                pin.sha256
            )));
        }
    }
    let sig = sig.ok_or_else(|| Rejected(format!("index {version}: no signature")))?;
    let sig = Signature::decode(sig)
        .map_err(|e| Rejected(format!("index {version}: malformed signature ({e})")))?;
    if keys.is_empty() {
        return Err(Rejected(format!(
            "index {version}: no trusted signing key (this build trusts none; set \
             FOLIO_PACKS_PUBKEY)"
        )));
    }
    let mut why = String::from("no trusted key");
    for k in keys {
        let Ok(pk) = PublicKey::from_base64(k) else {
            why = format!("bad trusted key `{k}`");
            continue;
        };
        match pk.verify(index, &sig, false) {
            Ok(()) => {
                // keep: the trusted comment names the version: a signature cannot be moved to
                // another index version
                let tc = sig.trusted_comment();
                if tc.split_whitespace().any(|w| w == version) {
                    return Ok(());
                }
                why = format!("the signature is for `{tc}`, not index {version}");
            }
            Err(minisign_verify::Error::UnexpectedKeyId) => {}
            Err(e) => why = e.to_string(),
        }
    }
    Err(Rejected(format!(
        "index {version}: signature rejected ({why})"
    )))
}
