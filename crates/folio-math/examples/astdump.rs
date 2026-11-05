//! Dumps the folio-syntax AST of a file (debugging aid).
fn main() {
    let path = std::env::args().nth(1).expect("path");
    let src = std::fs::read_to_string(path).expect("read");
    let doc = format!("\\usepackage{{amsmath,amssymb}}{src}");
    let (_sm, ast, diags) = folio_syntax::parse_str(&doc);
    for d in diags {
        eprintln!("{:?}", d.message);
    }
    if std::env::var_os("EXPAND").is_some() {
        let mut sink = folio_diag::DiagSink::new();
        let ex = folio_syntax::expand(&ast, &mut sink);
        print!("{}", ex.ast.dump(false));
    } else {
        print!("{}", ast.dump(false));
    }
}
