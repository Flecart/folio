// temporary benchmark (P5d), not committed
use folio_layout::{BoxNode, FontStore, ImageNode, Node, PageBox, Scaled};
fn main() {
    let dir = std::env::args().nth(1).unwrap();
    let mut store = folio_pdf::ImageStore::new();
    let mut list = Vec::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_some_and(|x| x == "png" || x == "pdf") {
            let (i, _) = store.add(&p).unwrap();
            list.push(Node::Image(Box::new(ImageNode { image: i, width: Scaled(65536*100), height: Scaled(65536*100), depth: Scaled(0) })));
        }
    }
    let page = PageBox { width: Scaled(65536*600), height: Scaled(65536*800), x: Scaled(0), y: Scaled(0), content: BoxNode { list, ..Default::default() } };
    let kpse = folio_layout::KpseResolver::new("pdflatex");
    let t = std::time::Instant::now();
    let pdf = folio_pdf::write_pdf(&[page], &FontStore::new(), &store, &kpse, &folio_pdf::PdfOptions::default()).unwrap();
    eprintln!("write_pdf {:?}, {} bytes", t.elapsed(), pdf.len());
    std::fs::write("/tmp/claude-1000/-home-flecart/93dabddf-6045-421c-88f7-77a6f08d30a9/scratchpad/imgbench.pdf", pdf).unwrap();
}
