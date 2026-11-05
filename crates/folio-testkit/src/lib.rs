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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn present_values_pass_through() {
        assert_eq!(require(Some(3), "x"), Some(3));
    }
}
