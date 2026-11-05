//! Shared helpers for the integration tests.
#![allow(dead_code)]

use folio_diag::{DiagSink, Diagnostic, Renderer, SourceMap};
use folio_syntax::{Ast, Expansion};

#[derive(Debug)]
pub struct Parsed {
    pub sm: SourceMap,
    pub ast: Ast,
    pub diags: Vec<Diagnostic>,
}

pub fn parse(src: &str) -> Parsed {
    let (sm, ast, diags) = folio_syntax::parse_str(src);
    Parsed { sm, ast, diags }
}

pub fn expand(src: &str) -> (Parsed, Expansion, Vec<Diagnostic>) {
    let p = parse(src);
    let mut sink = DiagSink::new();
    let ex = folio_syntax::expand(&p.ast, &mut sink);
    let d = sink.into_vec();
    (p, ex, d)
}

pub fn render(sm: &SourceMap, diags: &[Diagnostic]) -> String {
    Renderer::plain().render_all(diags, sm)
}

pub fn codes(diags: &[Diagnostic]) -> Vec<&'static str> {
    diags.iter().map(|d| d.code.id).collect()
}

/// Parse + dump (no spans), for compact assertions.
pub fn dump(src: &str) -> String {
    parse(src).ast.dump(false)
}

/// Expanded output printed back to LaTeX.
pub fn expanded_source(src: &str) -> String {
    let (_, ex, _) = expand(src);
    folio_syntax::print(&ex.ast, false)
}
