//! Small helpers shared by the subcommands: process execution, paths, hashing, time.

use std::fmt::Write as _;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Errors are plain messages: xtask prints them and exits non-zero.
pub type Result<T, E = String> = std::result::Result<T, E>;

/// The repository root: `$FOLIO_ROOT` if set, else the parent of `xtask/`.
pub fn root() -> PathBuf {
    if let Some(r) = std::env::var_os("FOLIO_ROOT") {
        return PathBuf::from(r);
    }
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    // Invariant: xtask/ always lives directly under the workspace root.
    manifest
        .parent()
        .map_or_else(|| manifest.to_path_buf(), Path::to_path_buf)
}

/// A `cargo` command using the same cargo binary that runs xtask.
pub fn cargo() -> Command {
    let mut cmd = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    cmd.current_dir(root());
    cmd
}

/// Render a command line for logging.
pub fn display(cmd: &Command) -> String {
    let mut s = String::new();
    for (k, v) in cmd.get_envs() {
        if let Some(v) = v {
            let _ = write!(s, "{}={} ", k.to_string_lossy(), v.to_string_lossy());
        }
    }
    s.push_str(&cmd.get_program().to_string_lossy());
    for a in cmd.get_args() {
        s.push(' ');
        s.push_str(&a.to_string_lossy());
    }
    s
}

/// Run a command inheriting stdio; error if it cannot start or exits non-zero.
pub fn run(cmd: &mut Command) -> Result<()> {
    eprintln!("$ {}", display(cmd));
    let status = cmd
        .status()
        .map_err(|e| format!("cannot run `{}`: {e}", display(cmd)))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("`{}` failed ({status})", display(cmd)))
    }
}

/// Capture stdout of a command (stderr discarded). `None` if it fails to start or exits non-zero.
pub fn capture(cmd: &mut Command) -> Option<String> {
    let out = cmd.stderr(Stdio::null()).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Outcome of [`run_with_timeout`].
#[derive(Debug)]
pub enum Exit {
    /// The process exited (or was killed by a signal: `code` is `None`).
    Status(ExitStatus),
    /// The process ran longer than the timeout and was killed.
    Timeout,
    /// The program could not be started.
    SpawnError(String),
}

impl Exit {
    pub fn code(&self) -> Option<i32> {
        match self {
            Exit::Status(s) => s.code(),
            _ => None,
        }
    }
    pub fn describe(&self) -> String {
        match self {
            Exit::Status(s) => s.code().map_or_else(|| "signal".into(), |c| c.to_string()),
            Exit::Timeout => "timeout".into(),
            Exit::SpawnError(e) => format!("spawn error: {e}"),
        }
    }
}

/// Run `cmd` with stdout+stderr redirected to `log`, killing it after `timeout`.
///
/// The calling thread blocks in `wait()` (no polling), so a stopwatch around this call
/// measures the child's wall time without poll-interval error. A watchdog thread kills
/// the child's whole process group on timeout, which also reaches grandchildren such as
/// the engine under a `/usr/bin/time` wrapper.
pub fn run_with_timeout(cmd: &mut Command, log: &Path, timeout: Duration) -> Exit {
    let (out, err) = match File::create(log).and_then(|f| Ok((f.try_clone()?, f))) {
        Ok(p) => p,
        Err(e) => return Exit::SpawnError(format!("cannot create {}: {e}", log.display())),
    };
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = match cmd.stdin(Stdio::null()).stdout(out).stderr(err).spawn() {
        Ok(c) => c,
        Err(e) => return Exit::SpawnError(e.to_string()),
    };
    let pid = child.id();
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let watchdog = std::thread::spawn(move || {
        if done_rx.recv_timeout(timeout) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
            // Negative pid = the process group created by `process_group(0)` above.
            let _ = Command::new("kill")
                .args(["-KILL", "--", &format!("-{pid}")])
                .stderr(Stdio::null())
                .status();
            return true;
        }
        false
    });
    let status = child.wait();
    let _ = done_tx.send(());
    let timed_out = watchdog.join().unwrap_or(false);
    match status {
        _ if timed_out => Exit::Timeout,
        Ok(s) => Exit::Status(s),
        Err(e) => Exit::SpawnError(e.to_string()),
    }
}

/// Find an executable on `PATH`.
pub fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

/// 64-bit FNV-1a. Used only for cache keys (not security), so a tiny stable hash is enough
/// and keeps xtask free of a crypto dependency.
#[derive(Debug, Clone, Copy)]
pub struct Fnv(u64);

impl Default for Fnv {
    fn default() -> Self {
        Fnv(0xcbf2_9ce4_8422_2325)
    }
}

impl Fnv {
    pub fn update(&mut self, bytes: &[u8]) -> &mut Self {
        // Length prefix so that ("ab","c") and ("a","bc") hash differently.
        for b in (bytes.len() as u64).to_le_bytes().iter().chain(bytes) {
            self.0 ^= u64::from(*b);
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
        self
    }
    pub fn hex(self) -> String {
        format!("{:016x}", self.0)
    }
}

pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Format a Unix timestamp as `YYYY-MM-DDTHH:MM:SSZ` (UTC).
pub fn iso8601(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Civil-from-days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Whether the folio working tree has uncommitted changes, ignoring
/// `tests/conformance/history.jsonl` itself (a previous recorded run appends to it).
pub fn tree_dirty() -> bool {
    capture(Command::new("git").current_dir(root()).args([
        "status",
        "--porcelain",
        "--",
        ".",
        ":!tests/conformance/history.jsonl",
    ]))
    .is_some_and(|s| !s.trim().is_empty())
}

/// The slimtex revision the workspace builds against (ADR-0004), from `Cargo.lock`.
///
/// A git dependency gives its pinned commit (`f3e7769...`). With the local `[patch]`
/// override from CONTRIBUTING.md the lock entry has no `source`; then the result is
/// `path:<rev of ../slimtex>[-dirty]`, so such records are recognisable.
pub fn slimtex_rev() -> Option<String> {
    let lock = std::fs::read_to_string(root().join("Cargo.lock")).ok()?;
    let mut lines = lock.lines();
    while let Some(l) = lines.next() {
        if l.trim() != "name = \"slimtex-kpse\"" {
            continue;
        }
        for l in lines.by_ref() {
            let l = l.trim();
            if l.is_empty() || l == "[[package]]" {
                break;
            }
            if let Some(src) = l.strip_prefix("source = \"") {
                let src = src.trim_end_matches('"');
                return Some(src.rsplit_once('#').map_or(src, |(_, sha)| sha).to_string());
            }
        }
        // No source: a path dependency (the co-development override).
        let dir = root().join("../slimtex");
        let rev = capture(
            Command::new("git")
                .current_dir(&dir)
                .args(["rev-parse", "HEAD"]),
        )?;
        let dirty = capture(
            Command::new("git")
                .current_dir(&dir)
                .args(["status", "--porcelain"]),
        )
        .is_some_and(|s| !s.trim().is_empty());
        return Some(format!(
            "path:{}{}",
            rev.trim(),
            if dirty { "-dirty" } else { "" }
        ));
    }
    None
}

/// Short git revision of the working tree, with `-dirty` if there are uncommitted changes.
pub fn git_rev() -> Option<String> {
    let rev =
        capture(
            Command::new("git")
                .current_dir(root())
                .args(["rev-parse", "--short", "HEAD"]),
        )?;
    let dirty = capture(
        Command::new("git")
            .current_dir(root())
            .args(["status", "--porcelain"]),
    )
    .is_some_and(|s| !s.trim().is_empty());
    Some(format!(
        "{}{}",
        rev.trim(),
        if dirty { "-dirty" } else { "" }
    ))
}

/// Recursively collect files under `dir` whose name satisfies `keep`, skipping `target`
/// and hidden directories. Sorted for determinism.
pub fn walk(dir: &Path, keep: &dyn Fn(&Path) -> bool) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name();
            let name = name.to_string_lossy();
            if p.is_dir() {
                if name != "target" && !name.starts_with('.') {
                    stack.push(p);
                }
            } else if keep(&p) {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// Path relative to the repo root, for display.
pub fn rel(p: &Path) -> String {
    let r = root();
    p.strip_prefix(&r).unwrap_or(p).display().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slimtex_rev_comes_from_the_lockfile() {
        // ADR-0004: the committed Cargo.lock pins slimtex by commit.
        let rev = slimtex_rev().unwrap_or_default();
        assert!(
            rev.len() == 40 && rev.chars().all(|c| c.is_ascii_hexdigit())
                || rev.starts_with("path:"),
            "unexpected slimtex rev `{rev}`"
        );
    }

    #[test]
    fn iso8601_known_dates() {
        assert_eq!(iso8601(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso8601(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(iso8601(1_793_877_045), "2026-11-05T11:10:45Z");
    }

    #[test]
    fn fnv_is_length_prefixed() {
        let a = Fnv::default().update(b"ab").update(b"c").hex();
        let b = Fnv::default().update(b"a").update(b"bc").hex();
        assert_ne!(a, b);
    }
}
