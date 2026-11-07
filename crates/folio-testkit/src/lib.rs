//! Test-only helpers shared by folio's test suites (maintainability item R5).
//!
//! Many tests need inputs from a TeX Live installation (TFM, PK and `.bst` files,
//! hyphenation patterns). On a machine without them the test is skipped with a notice.
//! With `FOLIO_REQUIRE_TEXLIVE=1`, which `cargo xtask ci` sets, a missing input is a
//! failure instead, so a CI image that lost a package cannot pass by skipping.
//!
//! ```
//! # fn find_cmr10() -> Option<u32> { Some(1) }
//! let Some(font) = folio_testkit::require(find_cmr10(), "cmr10.tfm") else {
//!     return;
//! };
//! # let _ = font;
//! ```
//!
//! Only use this for TeX Live inputs. Inputs that are absent by design (private,
//! gitignored files) stay plain skips: no CI can provide them.
//!
//! A compile that *runs around* a missing input (NFSS substitutes a font, `W0310`; a
//! language falls back from its patterns; a `.bst` is not found) would only show up as
//! a confusing golden snapshot diff. [`check_inputs`] turns that into a failure naming
//! the missing files and, where `kpsewhich` + `dpkg -S` (or `apt-file`) know it, the
//! Debian package that provides each one ([`debian_package`]). folio-doc's
//! `testing::resolver` and the golden test call it; `cargo xtask ci-deps` checks ahead
//! of time that `.github/workflows/ci.yml` installs every package the tests read from.

/// The environment variable that turns skips into failures.
pub const REQUIRE_TEXLIVE: &str = "FOLIO_REQUIRE_TEXLIVE";

/// Whether `FOLIO_REQUIRE_TEXLIVE=1` is set.
pub fn texlive_required() -> bool {
    std::env::var_os(REQUIRE_TEXLIVE).is_some_and(|v| v == "1")
}

/// Report that a TeX Live input (`what`) is missing: prints a skip notice, or panics
/// when [`texlive_required`]. The caller returns right after.
///
/// # Panics
/// When `FOLIO_REQUIRE_TEXLIVE=1` is set.
#[track_caller]
pub fn skip(what: &str) {
    assert!(
        !texlive_required(),
        "TeX Live input missing: {what} ({REQUIRE_TEXLIVE}=1, so this is a failure, not a skip)"
    );
    eprintln!("skip: TeX Live input missing: {what} (set {REQUIRE_TEXLIVE}=1 to make this fail)");
}

/// `value`, or a [`skip`] notice for `what` when it is `None`.
///
/// # Panics
/// When `value` is `None` and `FOLIO_REQUIRE_TEXLIVE=1` is set.
#[track_caller]
pub fn require<T>(value: Option<T>, what: &str) -> Option<T> {
    if value.is_none() {
        skip(what);
    }
    value
}

/// What to do when a CI test needs a TeX package the runner lacks.
pub const CI_HINT: &str = "add the Debian package to the TeX Live step of \
    .github/workflows/ci.yml (`cargo xtask ci-deps`, run where TeX Live is installed, lists \
    the packages the tests read from)";

/// Reports a compile (`what`: a document or test) that looked up TeX inputs and did not
/// find them (`missing`: file names), or degraded because of them (`degraded`: the
/// diagnostics, `W0310 font shape .. substituted`). Nothing when both are empty;
/// otherwise a notice, or a panic under [`texlive_required`] whose message names every
/// file and the Debian package that provides it, where known.
///
/// # Panics
/// When something is missing or degraded and `FOLIO_REQUIRE_TEXLIVE=1` is set.
#[track_caller]
pub fn check_inputs(what: &str, missing: &[String], degraded: &[String]) {
    use std::fmt::Write as _;
    if missing.is_empty() && degraded.is_empty() {
        return;
    }
    let mut msg = format!("TeX Live inputs missing while compiling {what}:");
    for f in missing {
        match debian_package(f) {
            Some(p) => {
                let _ = write!(msg, "\n  {f}  (Debian package: {p})");
            }
            None => {
                let _ = write!(msg, "\n  {f}");
            }
        }
    }
    for d in degraded {
        let _ = write!(msg, "\n  degraded: {d}");
    }
    assert!(
        !texlive_required(),
        "{msg}\n({REQUIRE_TEXLIVE}=1, so this is a failure, not a skip: {CI_HINT})"
    );
    eprintln!("note: {msg}\n(set {REQUIRE_TEXLIVE}=1 to make this fail)");
}

/// The Debian package that provides the TeX file `name` (`qhvr8t.tfm`), if this
/// machine can tell: `kpsewhich` finds it and `dpkg -S` names its owner, or `apt-file`
/// (when installed) knows a package with a file of that name. Runs subprocesses, so
/// call it only to explain a failure.
pub fn debian_package(name: &str) -> Option<String> {
    use std::process::Command;
    let out = |c: &mut Command| {
        c.output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    };
    if let Some(path) = out(Command::new("kpsewhich").arg(name)) {
        let path = path.trim();
        let canon = std::fs::canonicalize(path).ok();
        let mut paths = vec![path.to_string()];
        paths.extend(canon.map(|c| c.to_string_lossy().into_owned()));
        for p in paths.iter().filter(|p| !p.is_empty()) {
            // `texlive-base: /usr/share/texlive/texmf-dist/fonts/tfm/public/cm/cmr10.tfm`
            if let Some(s) = out(Command::new("dpkg").args(["-S", p])) {
                if let Some((pkg, _)) = s.lines().next().and_then(|l| l.split_once(": ")) {
                    return Some(pkg.to_string());
                }
            }
        }
    }
    let re = format!("/{}$", name.replace('.', "\\."));
    let s = out(Command::new("apt-file").args(["-l", "-x", "search", &re]))?;
    let pkgs: Vec<&str> = s.lines().filter(|l| !l.is_empty()).collect();
    (!pkgs.is_empty()).then(|| pkgs.join(" or "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn present_values_pass_through() {
        assert_eq!(require(Some(3), "x"), Some(3));
    }

    #[test]
    fn nothing_missing_is_silent() {
        check_inputs("x.tex", &[], &[]);
    }
}
