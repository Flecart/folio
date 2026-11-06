//! Downloading corpus sources: arXiv e-prints, git repositories pinned at a commit, and
//! archives pinned by their SHA-256.
//!
//! Everything lands in `<cache>/dl/` and is never downloaded twice; several documents
//! may share one download (the TeX Live `beamer.doc` archive holds many talks):
//!
//! ```text
//! dl/<id>v<N>                       an arXiv e-print as downloaded
//! dl/tarball-<sha256[..16]>.<ext>   an archive, verified against the manifest's sha256
//! dl/tarball-<sha256[..16]>.d/      ... unpacked (pristine)
//! dl/git-<slug>-<rev[..12]>.d/      a shallow checkout of one commit (no .git)
//! ```
//!
//! Politeness: one request every [`REQUEST_INTERVAL`] across all hosts, a descriptive
//! User-Agent, and a cap on the downloads one cache may hold. Sources are untrusted
//! data: archives are unpacked without owners/permissions, members escaping the target
//! are refused by tar/unzip, symbolic links are deleted, and git checks out with
//! `core.symlinks=false` and no hooks, submodules, LFS or credentials prompts.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::manifest::{Paper, Source};
use super::source;
use crate::util::{self, Result};

/// Minimum time between two requests (arXiv's robots policy asks for one request every
/// three seconds; the other hosts get the same courtesy).
pub const REQUEST_INTERVAL: Duration = Duration::from_secs(3);
const USER_AGENT: &str = "folio-conformance/0.1 (LaTeX compiler test corpus; one request per 3 s; sources cached, not redistributed)";

/// Rate limiter shared by every fetch of one invocation.
#[derive(Default)]
pub struct Polite {
    last: Option<Instant>,
}

impl Polite {
    fn wait(&mut self) {
        if let Some(t) = self.last {
            let since = t.elapsed();
            if since < REQUEST_INTERVAL {
                std::thread::sleep(REQUEST_INTERVAL - since);
            }
        }
    }
    fn done(&mut self) {
        self.last = Some(Instant::now());
    }
}

/// Downloads already in `dl/` (partial files excluded; an unpacked `.d` of an archive
/// is not a second download).
fn downloads(dl: &Path) -> usize {
    std::fs::read_dir(dl).map_or(0, |r| {
        r.flatten()
            .filter(|e| {
                let n = e.file_name().to_string_lossy().into_owned();
                let ext = Path::new(&n)
                    .extension()
                    .map(|x| x.to_string_lossy().into_owned());
                let unpacked = n.starts_with("tarball-") && ext.as_deref() == Some("d");
                !(ext.as_deref() == Some("part") || unpacked || n.starts_with('.'))
            })
            .count()
    })
}

fn slug(url: &str) -> String {
    let s = url
        .trim_end_matches('/')
        .trim_end_matches(".git")
        .rsplit('/')
        .take(2)
        .collect::<Vec<_>>();
    let s: String = s
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join("-")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    s.to_ascii_lowercase()
}

fn archive_ext(url: &str) -> Option<&'static str> {
    let u = url
        .split(['?', '#'])
        .next()
        .unwrap_or(url)
        .to_ascii_lowercase();
    [
        (".tar.xz", "tar.xz"),
        (".txz", "tar.xz"),
        (".tar.gz", "tar.gz"),
        (".tgz", "tar.gz"),
        (".tar.bz2", "tar.bz2"),
        (".tar", "tar"),
        (".zip", "zip"),
    ]
    .into_iter()
    .find(|(s, _)| u.ends_with(s))
    .map(|x| x.1)
}

/// The download of `p` (a blob for arXiv, else the pristine unpacked/checked-out tree).
pub fn location(p: &Paper, cache: &Path) -> PathBuf {
    let dl = cache.join("dl");
    match &p.source {
        Source::Arxiv { .. } => dl.join(p.key()),
        Source::Tarball { sha256, .. } => dl.join(format!("tarball-{}.d", &sha256[..16])),
        Source::Git { url, rev } => dl.join(format!("git-{}-{}.d", slug(url), &rev[..12])),
    }
}

fn curl(url: &str, out: &Path) -> bool {
    eprintln!("  fetch {url}");
    Command::new("curl")
        .args([
            "-sS",
            "-L",
            "--fail",
            "--max-time",
            "600",
            "-A",
            USER_AGENT,
            "-o",
        ])
        .arg(out)
        .arg(url)
        .status()
        .is_ok_and(|s| s.success())
}

fn sha256_of(f: &Path) -> Option<String> {
    let out = util::capture(Command::new("sha256sum").arg("--").arg(f))?;
    out.split_whitespace().next().map(str::to_ascii_lowercase)
}

fn unpack_archive(blob: &Path, ext: &str, dest: &Path) -> Result<()> {
    std::fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    let mut cmd = if ext == "zip" {
        let mut c = Command::new("unzip");
        // unzip refuses `..` members and strips absolute paths
        c.args(["-q", "-o", "--"]).arg(blob).arg("-d").arg(dest);
        c
    } else {
        let flag = match ext {
            "tar.xz" => "-xJf",
            "tar.gz" => "-xzf",
            "tar.bz2" => "-xjf",
            _ => "-xf",
        };
        let mut c = Command::new("tar");
        c.arg(flag).arg(blob).arg("-C").arg(dest).args([
            "--no-same-owner",
            "--no-same-permissions",
            "--delay-directory-restore",
        ]);
        c
    };
    let ok = cmd
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        return Err(format!("cannot unpack {}", blob.display()));
    }
    source::remove_symlinks(dest);
    let _ = Command::new("chmod")
        .args(["-R", "u+rwX"])
        .arg(dest)
        .status();
    Ok(())
}

fn git(dir: &Path) -> Command {
    let mut c = Command::new("git");
    c.arg("-C")
        .arg(dir)
        .args([
            "-c",
            "protocol.file.allow=never",
            "-c",
            "core.symlinks=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "advice.detachedHead=false",
            "-c",
            "submodule.recurse=false",
        ])
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_LFS_SKIP_SMUDGE", "1")
        .env("GIT_CONFIG_NOSYSTEM", "1");
    c
}

fn git_checkout(url: &str, rev: &str, dest: &Path) -> Result<()> {
    let part = dest.with_extension("part");
    let _ = std::fs::remove_dir_all(&part);
    std::fs::create_dir_all(&part).map_err(|e| e.to_string())?;
    eprintln!("  fetch {url} @ {}", &rev[..12]);
    let run = |args: &[&str]| -> Result<()> {
        let ok = git(&part)
            .args(args)
            .stdout(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        ok.then_some(())
            .ok_or_else(|| format!("git {} failed", args[0]))
    };
    let r = run(&["init", "-q"])
        .and_then(|()| run(&["fetch", "-q", "--depth", "1", "--no-tags", url, rev]))
        .and_then(|()| run(&["checkout", "-q", "FETCH_HEAD"]));
    if let Err(e) = r {
        let _ = std::fs::remove_dir_all(&part);
        return Err(e);
    }
    let head = util::capture(git(&part).args(["rev-parse", "HEAD"])).unwrap_or_default();
    if head.trim() != rev {
        let _ = std::fs::remove_dir_all(&part);
        return Err(format!("checked out {} instead of {rev}", head.trim()));
    }
    std::fs::remove_dir_all(part.join(".git")).map_err(|e| e.to_string())?;
    source::remove_symlinks(&part);
    std::fs::write(part.join(".folio-rev"), format!("{url} {rev}\n")).map_err(|e| e.to_string())?;
    std::fs::rename(&part, dest).map_err(|e| e.to_string())
}

/// Make sure the source of `p` is downloaded; `cap` bounds the downloads in the cache.
pub fn ensure(p: &Paper, cache: &Path, polite: &mut Polite, cap: usize) -> Result<()> {
    let dl = cache.join("dl");
    std::fs::create_dir_all(&dl).map_err(|e| e.to_string())?;
    let loc = location(p, cache);
    if loc.exists() {
        return Ok(());
    }
    let have = downloads(&dl);
    if have >= cap {
        return Err(format!(
            "{have} sources already in {} (cap {cap}); not downloading more",
            dl.display()
        ));
    }
    polite.wait();
    let r = match &p.source {
        Source::Arxiv { .. } => {
            let part = dl.join(format!("{}.part", p.key()));
            let ok = curl(&format!("https://arxiv.org/e-print/{}", p.key()), &part);
            if ok {
                std::fs::rename(&part, &loc).map_err(|e| e.to_string())
            } else {
                let _ = std::fs::remove_file(&part);
                Err("download failed".into())
            }
        }
        Source::Tarball { url, sha256 } => {
            let ext = archive_ext(url).ok_or_else(|| format!("unknown archive type: {url}"))?;
            let blob = dl.join(format!("tarball-{}.{ext}", &sha256[..16]));
            let mut r = Ok(());
            if !blob.is_file() {
                let part = blob.with_extension("part");
                if curl(url, &part) {
                    match sha256_of(&part) {
                        Some(h) if h == *sha256 => {
                            r = std::fs::rename(&part, &blob).map_err(|e| e.to_string());
                        }
                        h => {
                            let _ = std::fs::remove_file(&part);
                            r = Err(format!(
                                "sha256 mismatch: got {}, manifest pins {sha256}",
                                h.unwrap_or_default()
                            ));
                        }
                    }
                } else {
                    let _ = std::fs::remove_file(&part);
                    r = Err("download failed".into());
                }
            }
            r.and_then(|()| {
                let tmp = loc.with_extension("part");
                let _ = std::fs::remove_dir_all(&tmp);
                unpack_archive(&blob, ext, &tmp)?;
                std::fs::rename(&tmp, &loc).map_err(|e| e.to_string())
            })
        }
        Source::Git { url, rev } => git_checkout(url, rev, &loc),
    };
    polite.done();
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_and_archive_types() {
        assert_eq!(slug("https://github.com/HoTT/book"), "hott-book");
        assert_eq!(
            slug("https://gitlab.com/jim.hefferon/linear-algebra.git"),
            "jim.hefferon-linear-algebra"
        );
        assert_eq!(archive_ext("https://x/y/beamer.doc.tar.xz"), Some("tar.xz"));
        assert_eq!(archive_ext("https://x/english.zip?x=1"), Some("zip"));
        assert_eq!(archive_ext("https://x/y.tgz"), Some("tar.gz"));
        assert_eq!(archive_ext("https://x/y.pdf"), None);
    }
}
