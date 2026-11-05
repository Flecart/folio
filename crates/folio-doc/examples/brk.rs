#![allow(clippy::unwrap_used)]
use folio_layout::{
    badness, break_paragraph, FontSize, FontStore, HListBuilder, Hyphenator, KpseResolver, Node,
    ParParams, Scaled, TextParams,
};
fn main() {
    let kpse = KpseResolver::new("pdflatex");
    let mut fonts = FontStore::new();
    let rm = fonts.load(&kpse, "cmr10", FontSize::Design).unwrap();
    let hyph = Hyphenator::english(&kpse).unwrap();
    let mut par = ParParams::latex_article_10pt();
    par.hsize = Scaled::from_decimal(125, "25");
    let mut b = HListBuilder::new(&fonts, rm, TextParams::default());
    b.indent(Scaled::ZERO);
    b.text("A long cell with text that wraps across several lines in a flexible X column.");
    let p = break_paragraph(b.finish(), &par, &fonts, Some(&hyph));
    for l in &p.lines {
        println!("{} {:?}", l.badness, l.problem);
    }
    println!("pass {}", p.pass);
    let mut b = HListBuilder::new(&fonts, rm, TextParams::default());
    b.text("A long cell with text that");
    let l = b.finish();
    let w: Scaled = l.iter().map(Node::width).sum();
    let st: Scaled = l
        .iter()
        .map(|n| {
            if let Node::Glue(g) = n {
                g.spec.stretch
            } else {
                Scaled::ZERO
            }
        })
        .sum();
    println!(
        "natural {w} stretch {st} badness {}",
        badness(par.hsize - w, st)
    );
}
#[allow(dead_code)]
fn x() {}
