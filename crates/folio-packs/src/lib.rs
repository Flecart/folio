//! On-demand data packs (ADR-0013): the client side of folio's pack system, used by the
//! `folio` CLI only (ADR-0005: the libraries never download or write caches).
//!
//! - [`sha256`], [`tar`] and [`gz`]: the pack format. A pack is the canonical tar of its
//!   files ([`tar::write`]), identified by its SHA-256, and served gzip-compressed.
//! - [`pin`]: the index version and hash this source tree pins (`dist/packs-pin.txt`),
//!   the default mirrors and the trusted Minisign keys.
//! - [`trust`]: index verification (Minisign signature by a trusted key, and the pinned
//!   hash for the pinned version).
//! - [`cache`]: the content-addressed cache (`$FOLIO_CACHE`, else
//!   `$XDG_CACHE_HOME/folio`, else `~/.cache/folio`): `packs/<sha256>/` and
//!   `index/<version>.fpi`; atomic installs (temporary directory, then `rename`), so
//!   concurrent processes are safe; `list`, `gc` and `verify`.
//! - [`lock`]: `folio.lock`, the packs a project uses.
//! - [`net`] (feature `net`): HTTPS downloads with mirror failover, several packs at once.

pub mod cache;
pub mod gz;
pub mod lock;
#[cfg(feature = "net")]
pub mod net;
pub mod pin;
pub mod sha256;
pub mod tar;
pub mod trust;

pub use folio_data::packs::{Index, Pack};

/// The URL of pack `sha256` of index `version` under mirror `base`:
/// `<base>/<version>-<first hex digit>/<sha256>.tar.gz` (16 shards, so that a GitHub
/// release, limited to 1000 assets, holds one shard).
pub fn pack_url(base: &str, version: &str, sha256: &str) -> String {
    let shard = &sha256[..1];
    format!(
        "{}/{version}-{shard}/{sha256}.tar.gz",
        base.trim_end_matches('/')
    )
}

/// The URL of the index of `version` under `base` (and of its signature, with
/// `.minisig` instead of `.gz`): `<base>/<version>/index.fpi.gz`.
pub fn index_url(base: &str, version: &str) -> String {
    format!("{}/{version}/index.fpi.gz", base.trim_end_matches('/'))
}

/// The signature URL of the index of `version` under `base`.
pub fn index_sig_url(base: &str, version: &str) -> String {
    format!("{}/{version}/index.fpi.minisig", base.trim_end_matches('/'))
}

/// Why a pack could not be installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackError {
    /// It could not be downloaded from any mirror.
    Fetch(String),
    /// It was downloaded but is not the pack the index names (hash, size or format).
    Integrity(String),
    /// The cache could not be written.
    Cache(String),
}

impl std::fmt::Display for PackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PackError::Fetch(e) | PackError::Integrity(e) | PackError::Cache(e) => f.write_str(e),
        }
    }
}

/// A pack's canonical tar and its files (path, content range in the tar).
pub type Opened = (Vec<u8>, Vec<(String, std::ops::Range<usize>)>);

/// Checks a downloaded pack against its index entry and returns its files.
pub fn open_pack(pack: &Pack, gz_bytes: &[u8]) -> Result<Opened, PackError> {
    let limit = usize::try_from(pack.size).map_err(|e| PackError::Integrity(e.to_string()))?;
    let tar = gz::decompress(gz_bytes, limit)
        .map_err(|e| PackError::Integrity(format!("pack `{}`: {e}", pack.name)))?;
    let got = sha256::sha256_hex(&tar);
    if got != pack.sha256 || tar.len() as u64 != pack.size {
        return Err(PackError::Integrity(format!(
            "pack `{}`: SHA-256 {got} ({} bytes), the signed index says {} ({} bytes)",
            pack.name,
            tar.len(),
            pack.sha256,
            pack.size
        )));
    }
    let files =
        tar::read(&tar).map_err(|e| PackError::Integrity(format!("pack `{}`: {e}", pack.name)))?;
    Ok((tar, files))
}

#[cfg(test)]
mod tests {
    use super::*;

    // ADR-0013: the URL scheme.
    #[test]
    fn s8_1_pack_urls() {
        let h = "ab".repeat(32);
        assert_eq!(
            pack_url("https://h/x/", "tl2023.1", &h),
            format!("https://h/x/tl2023.1-a/{h}.tar.gz")
        );
        assert_eq!(index_url("https://h", "v"), "https://h/v/index.fpi.gz");
    }
}
