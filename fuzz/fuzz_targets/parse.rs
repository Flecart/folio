//! Fuzz target: the parser (SPEC §3) never panics and always returns an AST plus
//! diagnostics, even for unbalanced braces or mismatched `\begin`/`\end`. Spans stay in
//! bounds, and inputs that parse without errors round-trip through the pretty-printer.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(src) = std::str::from_utf8(data) else {
        return;
    };
    let (sm, ast, diags) = folio_syntax::parse_str(src);
    let len = sm.file(ast.file).text().len() as u32;
    ast.walk(ast.root, |n| {
        let s = ast.span(n);
        assert!(s.start <= s.end && s.end <= len);
    });
    let _ = folio_diag::Renderer::plain().render_all(&diags, &sm);
    if diags.iter().all(|d| !d.is_error()) {
        let printed = folio_syntax::print(&ast, false);
        let (_, again, _) = folio_syntax::parse_str(&printed);
        assert_eq!(
            ast.dump(false),
            again.dump(false),
            "round-trip of {printed:?}"
        );
    }
});
