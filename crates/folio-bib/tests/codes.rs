//! R8 (docs/MAINTAINABILITY.md): every diagnostic code that folio-bib declares is
//! registered in folio-diag, with a matching severity class. folio-doc reports an
//! unregistered code as an internal error, so this test is what keeps that path dead.

/// `(name, code)` for every `pub const NAME: &str = "CODE";` in `message.rs`'s `codes`
/// module. Parsed from the source so that a new constant cannot be forgotten here.
fn declared() -> Vec<(String, String)> {
    let src = include_str!("../src/message.rs");
    let start = src
        .find("pub mod codes {")
        .expect("message.rs has a `codes` module");
    let module = &src[start..];
    let end = module.find("\n}").expect("`codes` module ends");
    module[..end]
        .lines()
        .filter_map(|l| {
            let rest = l.trim().strip_prefix("pub const ")?;
            let (name, rest) = rest.split_once(':')?;
            let code = rest.split('"').nth(1)?;
            Some((name.trim().to_owned(), code.to_owned()))
        })
        .collect()
}

// SPEC §10: all codes are registered in folio-diag's one table.
#[test]
fn s10_every_bib_code_is_registered() {
    let codes = declared();
    assert!(
        codes.len() >= 16,
        "parsed only {} codes from message.rs: did its format change?",
        codes.len()
    );
    let mut missing = Vec::new();
    for (name, id) in &codes {
        match folio_diag::codes::lookup(id) {
            None => missing.push(format!("{name} = {id}")),
            Some(c) => {
                let is_error = matches!(
                    c.severity,
                    folio_diag::Severity::Error | folio_diag::Severity::Fatal
                );
                assert_eq!(
                    id.starts_with('E'),
                    is_error,
                    "{name} = {id} has severity {:?} in folio-diag",
                    c.severity
                );
            }
        }
    }
    assert!(
        missing.is_empty(),
        "folio-bib codes not in folio-diag/src/codes.rs: {missing:?}"
    );
}
