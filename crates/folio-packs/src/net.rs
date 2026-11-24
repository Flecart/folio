//! HTTPS downloads (ADR-0013): `ureq` with rustls (ring) and the Mozilla root
//! certificates; `HTTPS_PROXY`/`ALL_PROXY` are honoured. Only `https://` mirrors are
//! used unless `FOLIO_PACKS_ALLOW_HTTP=1` (a local or LAN mirror; integrity still comes
//! from the signed index, but a plain-HTTP fetch reveals the pack to the network).

use crate::cache::Cache;
use crate::{pack_url, Pack, PackError};
use std::time::Duration;

/// A configured client.
#[derive(Debug, Clone)]
pub struct Client {
    agent: ureq::Agent,
    /// Mirrors (base URLs), tried in order.
    pub mirrors: Vec<String>,
}

/// Is `url` allowed (`https://`, or `http://` when `allow_http`)?
pub fn allowed(url: &str, allow_http: bool) -> bool {
    url.starts_with("https://") || (allow_http && url.starts_with("http://"))
}

impl Client {
    pub fn new(mirrors: Vec<String>) -> Client {
        let agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_global(Some(Duration::from_secs(300)))
            .user_agent(format!("folio/{}", env!("CARGO_PKG_VERSION")))
            .proxy(ureq::Proxy::try_from_env())
            .build()
            .new_agent();
        Client { agent, mirrors }
    }

    /// GETs `url` (at most `limit` bytes).
    pub fn get(&self, url: &str, limit: u64) -> Result<Vec<u8>, String> {
        let mut r = self
            .agent
            .get(url)
            .call()
            .map_err(|e| format!("{url}: {e}"))?;
        r.body_mut()
            .with_config()
            .limit(limit)
            .read_to_vec()
            .map_err(|e| format!("{url}: {e}"))
    }

    /// GETs the first mirror that answers: `path(base)` gives the URL.
    pub fn get_any(&self, path: &dyn Fn(&str) -> String, limit: u64) -> Result<Vec<u8>, String> {
        let mut errs = Vec::new();
        for m in &self.mirrors {
            match self.get(&path(m), limit) {
                Ok(b) => return Ok(b),
                Err(e) => errs.push(e),
            }
        }
        if errs.is_empty() {
            errs.push("no mirror is configured".into());
        }
        Err(errs.join("; "))
    }

    /// Downloads pack `p` of index `version` and installs it: each mirror in turn, until
    /// one gives the right bytes (a mirror that serves a corrupted pack is skipped).
    pub fn fetch_pack(&self, cache: &Cache, version: &str, p: &Pack) -> Result<(), PackError> {
        if cache.has_pack(&p.sha256) {
            return Ok(());
        }
        let mut fetch_errs = Vec::new();
        let mut integrity = None;
        // keep: gzip of incompressible data is at most slightly larger than its input
        let limit = p.size + p.size / 16 + 4096;
        for m in &self.mirrors {
            let url = pack_url(m, version, &p.sha256);
            match self.get(&url, limit) {
                Ok(b) => match cache.install_pack(p, &b) {
                    Ok(_) => return Ok(()),
                    Err(PackError::Integrity(e)) => integrity = Some(format!("{e} (from {url})")),
                    Err(e) => return Err(e),
                },
                Err(e) => fetch_errs.push(e),
            }
        }
        if let Some(e) = integrity {
            return Err(PackError::Integrity(e));
        }
        if fetch_errs.is_empty() {
            fetch_errs.push("no mirror is configured".into());
        }
        Err(PackError::Fetch(fetch_errs.join("; ")))
    }

    /// Fetches `packs` in parallel (at most `jobs` at a time); one result per pack, in
    /// order.
    pub fn fetch_all(
        &self,
        cache: &Cache,
        version: &str,
        packs: &[Pack],
        jobs: usize,
    ) -> Vec<Result<(), PackError>> {
        let next = std::sync::atomic::AtomicUsize::new(0);
        let results: Vec<std::sync::Mutex<Option<Result<(), PackError>>>> =
            packs.iter().map(|_| std::sync::Mutex::new(None)).collect();
        std::thread::scope(|s| {
            for _ in 0..jobs.clamp(1, packs.len().max(1)) {
                s.spawn(|| loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(p) = packs.get(i) else { break };
                    let r = self.fetch_pack(cache, version, p);
                    if let Ok(mut slot) = results[i].lock() {
                        *slot = Some(r);
                    }
                });
            }
        });
        results
            .into_iter()
            .map(|m| {
                m.into_inner()
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| Err(PackError::Fetch("not attempted".into())))
            })
            .collect()
    }
}
