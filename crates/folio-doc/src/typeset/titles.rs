//! The title blocks and abstracts of the native class modules (SPEC §5.7,
//! `crate::classes`): `IEEEtran`, acmart, llncs, elsarticle and revtex4-2.
//!
//! Each `\maketitle` follows its class's `\@maketitle`: fonts, sizes and the skips
//! between the parts are the class's, and in two-column mode the block is the
//! optional argument of `\twocolumn` (`\@topnewpage`), as the classes set it.

use super::{vbox_nat, Engine, PageMarker, VItem};
use crate::classes::{AbstractKind, TitleKind};
use crate::tree::{Family, FontDecl, Node, ParDecl, Series, Shape, Size, TitleData};
use folio_layout::{Glue, Node as LNode, Scaled};

/// Text with interword spaces as [`Node::Space`].
pub(crate) fn words(s: &str) -> Vec<Node> {
    let mut v = Vec::new();
    for (i, w) in s.split(' ').enumerate() {
        if i > 0 {
            v.push(Node::Space);
        }
        if !w.is_empty() {
            v.push(Node::Text(w.to_string()));
        }
    }
    v
}

/// An author and the affiliations set under them.
type AuthorBlock = (Vec<Node>, Vec<Vec<Node>>);

fn pt(s: &str) -> Scaled {
    crate::class::pt(s)
}

/// Splits nodes at top-level `\\` into lines.
fn lines(nodes: &[Node]) -> Vec<Vec<Node>> {
    let mut out = vec![Vec::new()];
    for n in nodes {
        match n {
            Node::LineBreak { .. } => out.push(Vec::new()),
            other => {
                if let Some(l) = out.last_mut() {
                    l.push(other.clone());
                }
            }
        }
    }
    out.retain(|l| l.iter().any(|n| !matches!(n, Node::Space)));
    out
}

impl Engine<'_> {
    /// Sets the font size (`\fontsize{size}{skip}\selectfont`).
    fn fsize(&mut self, size: Scaled, skip: Scaled) {
        let st = self.st_mut();
        st.size_sp = Some(size.0);
        st.lengths.insert("baselineskip".into(), Glue::fixed(skip));
    }

    /// The size and `\baselineskip` of a size command in the class.
    fn class_size(&self, s: Size) -> (Scaled, Scaled) {
        crate::class::sized(self.doc.class.size, s, &self.doc.settings.size_overrides)
    }

    fn size_cmd(&mut self, s: Size) {
        self.font_decl(FontDecl::Size(s));
    }

    /// One centred paragraph of `nodes` in the current font.
    fn centered_par(&mut self, nodes: &[Node]) {
        self.push_state();
        self.node(&Node::Par(ParDecl::Centering));
        self.noindent();
        self.nodes(nodes);
        self.par_end();
        self.pop_state();
    }

    /// A centred line per `\\`-separated part.
    fn centered_lines(&mut self, nodes: &[Node]) {
        for l in lines(nodes) {
            self.centered_par(&l);
        }
    }

    /// Author blocks side by side (`\hfill` between them, as `IEEEtran`'s and acmart's
    /// author rows): each block is centred in an equal share of the line; `name`
    /// styles the first line of a block, `rest` the others.
    fn author_row(
        &mut self,
        authors: &[AuthorBlock],
        name: &dyn Fn(&mut Self),
        rest: &dyn Fn(&mut Self),
    ) {
        if authors.is_empty() {
            return;
        }
        let w = self.line_width();
        let n = i32::try_from(authors.len()).unwrap_or(1).clamp(1, 4);
        let share = Scaled(w.0 / n);
        let mut row = Vec::new();
        for (i, (who, affil)) in authors.iter().enumerate() {
            if i > 0 && i % 4 == 0 {
                let r = super::hbox_to(std::mem::take(&mut row), w);
                self.append_box(r, Glue::ZERO);
            }
            let c = super::Ctx::new(super::CtxKind::VBox, share, Scaled::ZERO);
            self.ctx.push(c);
            self.push_state();
            self.parbox_restore();
            let mut first = true;
            for l in lines(who) {
                self.push_state();
                if first {
                    name(self);
                } else {
                    rest(self);
                }
                first = false;
                self.centered_par(&l);
                self.pop_state();
            }
            for a in affil {
                self.push_state();
                rest(self);
                self.centered_lines(a);
                self.pop_state();
            }
            self.par_end();
            self.pop_state();
            let list: Vec<LNode> = self
                .ctx
                .pop()
                .map(|c| c.v.items)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|i| match i {
                    VItem::N(n) => Some(n),
                    _ => None,
                })
                .collect();
            // \vtop: the baseline is that of the first line
            let mut b = vbox_nat(list);
            let first_h = b
                .list
                .iter()
                .find_map(|n| match n {
                    LNode::HList(x) => Some(x.height),
                    _ => None,
                })
                .unwrap_or(Scaled::ZERO);
            let total = b.height + b.depth;
            b.height = first_h;
            b.depth = total - first_h;
            b.width = share;
            row.push(b.into_vlist());
        }
        let r = super::hbox_to(row, w);
        let bs = self.baselineskip();
        self.append_box(r, bs);
        let (_, d) = (Scaled::ZERO, Scaled::ZERO);
        let _ = d;
    }

    /// Authors with their affiliations: an affiliation follows the author it was
    /// given after (`usize::MAX`: shared, set below all of them).
    fn authors_with_affils(t: &TitleData) -> (Vec<AuthorBlock>, Vec<Vec<Node>>) {
        let mut v: Vec<AuthorBlock> = t.authors.iter().map(|a| (a.clone(), Vec::new())).collect();
        let mut shared = Vec::new();
        for (who, a) in &t.affils {
            match v.get_mut(*who) {
                Some(e) => e.1.push(a.clone()),
                None => shared.push(a.clone()),
            }
        }
        (v, shared)
    }

    /// `\maketitle` of a native class module; `false` for the article family.
    pub(crate) fn class_title(&mut self, t: &TitleData) -> bool {
        let kind = self.doc.settings.class_style.title;
        if kind == TitleKind::Article {
            return false;
        }
        self.par_end();
        let two = self.cols == 2 && self.is_main();
        let tw = self.geom.text_width;
        let build = |e: &mut Self| match kind {
            TitleKind::Ieee => e.ieee_title(t),
            TitleKind::Acm => e.acm_title(t),
            TitleKind::Revtex => e.revtex_title(t),
            TitleKind::Llncs => e.llncs_title(t),
            TitleKind::Els => e.els_title(t),
            TitleKind::Article => {}
        };
        if two {
            let b = self.top_matter(tw, build);
            self.vitem(VItem::Columns(2, Some(b)));
        } else {
            self.push_state();
            build(self);
            self.par_end();
            self.pop_state();
        }
        // what follows the top matter in the first column
        match kind {
            TitleKind::Acm => self.acm_abstract(t),
            TitleKind::Els | TitleKind::Revtex | TitleKind::Ieee | TitleKind::Llncs => {}
            TitleKind::Article => {}
        }
        if let Some(c) = self.ctx.last_mut() {
            c.no_indent_next = false;
        }
        true
    }

    /// `IEEEtran`'s `\@maketitle` (conference): `\vskip\IEEEtitletopspace` (½
    /// `\baselineskip`) and 0.2em, the title in `\Huge`, 1em, the author row in
    /// `\sublargesize` (11/13.4pt) after `\vskip-0.25em`, `\addvspace{½\baselineskip}`.
    fn ieee_title(&mut self, t: &TitleData) {
        let em = self.class_size(Size::Normal).0;
        self.vskip(Glue::fixed(pt("6") + em.xn_over_d(2, 10)));
        if let Some(title) = &t.title {
            self.push_state();
            self.size_cmd(Size::Huge2);
            self.centered_par(title);
            self.pop_state();
        }
        self.vskip(Glue::fixed(em));
        // `\mbox{}\vskip-0.25em`: an empty line before the author row
        self.push_state();
        self.size_cmd(Size::Normal);
        let bs = self.baselineskip();
        self.append_box(folio_layout::BoxNode::default(), bs);
        self.pop_state();
        self.vskip(Glue::fixed(-em.xn_over_d(25, 100)));
        let (authors, shared) = Self::authors_with_affils(t);
        self.author_row(
            &authors,
            &|e: &mut Self| e.fsize(pt("11"), pt("13.4")),
            &|e: &mut Self| e.size_cmd(Size::Normal),
        );
        for a in shared {
            self.centered_lines(&a);
        }
        // the struts of the author `\halign` (2.7ex rows) and `\addvspace{0.5\baselineskip}`
        self.addvspace(Glue::fixed(pt("27.94")));
    }

    /// acmart's top matter (`sigconf`): the title in `\Huge\sffamily\bfseries`, the
    /// authors in `\LARGE` with their affiliations in `\large`, side by side.
    fn acm_title(&mut self, t: &TitleData) {
        if let Some(title) = &t.title {
            self.push_state();
            self.size_cmd(Size::Huge2);
            self.font_decl(FontDecl::Family(Family::Sans));
            self.font_decl(FontDecl::Series(Series::Bold));
            self.centered_par(title);
            self.pop_state();
        }
        self.vskip(Glue::fixed(pt("10.37")));
        let (mut authors, shared) = Self::authors_with_affils(t);
        let anonymous = self.doc.class.options.iter().any(|o| o == "anonymous");
        if anonymous {
            // acmart `anonymous`: the authors are hidden; the submission id is a second
            // line of the author name (`\@author{Anonymous Author(s)\\Submission Id: ..}`)
            let mut who = words("Anonymous Author(s)");
            if let Some(id) = self.doc.settings.names.get("@acmSubmissionID") {
                who.push(Node::LineBreak {
                    space: None,
                    star: false,
                });
                who.extend(words(&format!("Submission Id: {}", id.trim())));
            }
            authors = vec![(who, Vec::new())];
        }
        self.author_row(
            &authors,
            &|e: &mut Self| e.size_cmd(Size::Large3),
            &|e: &mut Self| {
                e.size_cmd(if anonymous {
                    Size::Large3
                } else {
                    Size::Large1
                });
            },
        );
        for a in shared {
            self.push_state();
            self.size_cmd(Size::Large1);
            self.centered_lines(&a);
            self.pop_state();
        }
        self.addvspace(Glue::fixed(pt("8")));
    }

    /// acmart sets the abstract (and keywords) in the first column after the top
    /// matter: an `ABSTRACT` heading in the section style, then the text.
    fn acm_abstract(&mut self, t: &TitleData) {
        let style = self
            .doc
            .settings
            .section_styles
            .get(&1)
            .cloned()
            .unwrap_or_default();
        let run = |e: &mut Self, head: &str, body: &[Node]| {
            e.push_state();
            e.size_cmd(style.size);
            if style.sans {
                e.font_decl(FontDecl::Family(Family::Sans));
            }
            e.font_decl(FontDecl::Series(Series::Bold));
            e.noindent();
            e.nodes(&words(head));
            e.par_end();
            e.pop_state();
            e.vpush(LNode::Penalty(10_000));
            e.vskip(Glue::fixed(pt("2.75")));
            if let Some(c) = e.ctx.last_mut() {
                c.no_indent_next = true;
                c.club_next = true;
            }
            e.nodes(body);
            e.par_end();
        };
        if let Some(a) = &t.abstract_body {
            run(self, "ABSTRACT", a);
        }
        if let Some(k) = &t.keywords {
            // measured against pdflatex (sigconf): 9pt between the abstract and KEYWORDS
            self.vskip(Glue::fixed(pt("9")));
            run(self, "KEYWORDS", k);
        }
        self.aamas_bibstrip(t);
    }

    /// aamas.cls (not `nonacm`): `\@mkbibcitation` after the keywords (`\medskip\small`,
    /// **ACM Reference Format:**, then authors. year. title. In *name, venue, date*,
    /// IFAAMAS, N pages.) and the copyright block of `\footnotetextcopyrightpermission`
    /// (an unmarked footnote: *name, editors, date, venue*. © year IFAAMAS and the
    /// CC-BY licence). SPEC §5.7.
    fn aamas_bibstrip(&mut self, t: &TitleData) {
        let opts = &self.doc.class.options;
        if self.doc.settings.class_style.module != Some("aamas")
            || opts.iter().any(|o| o == "nonacm")
            || t.acm_conference.len() < 4
        {
            return;
        }
        let year = t
            .acm_year
            .clone()
            .or_else(|| t.copyright_year.clone())
            .unwrap_or_default();
        let flat = |v: &[Node]| -> Vec<Node> {
            v.iter()
                .map(|n| match n {
                    Node::LineBreak { .. } => Node::Space,
                    n => n.clone(),
                })
                .collect()
        };
        let italic = |v: Vec<Node>| -> Node {
            let mut g = vec![Node::Font(FontDecl::Shape(Shape::Italic))];
            g.extend(v);
            Node::Group(g)
        };
        let comma = |parts: &[&Vec<Node>]| -> Vec<Node> {
            let mut out = Vec::new();
            for (i, p) in parts.iter().enumerate() {
                if i > 0 {
                    out.push(Node::Text(",".into()));
                    out.push(Node::Space);
                }
                out.extend(flat(p));
            }
            out
        };
        let c = &t.acm_conference; // name, date, venue, editors
        let mut authors = Vec::new();
        if opts.iter().any(|o| o == "anonymous") {
            authors = words("Anonymous Author(s)");
        } else {
            for (i, a) in t.authors.iter().enumerate() {
                if i > 0 {
                    authors.push(Node::Text(",".into()));
                    authors.push(Node::Space);
                }
                authors.extend(flat(a));
            }
        }
        // \medskip = 6pt plus 2pt minus 2pt
        self.par_end();
        self.vskip(Glue::new(pt("6"), pt("2"), pt("2")));
        self.push_state();
        self.size_cmd(Size::Small);
        self.noindent();
        self.push_state();
        self.font_decl(FontDecl::Series(Series::Bold));
        self.nodes(&words("ACM Reference Format:"));
        self.pop_state();
        self.par_end();
        self.vpush(LNode::Penalty(10_000));
        self.noindent();
        let mut p = authors;
        p.push(Node::Text(".".into()));
        p.push(Node::Space);
        p.extend(words(&format!("{year}.")));
        p.push(Node::Space);
        p.extend(flat(t.title.as_deref().unwrap_or(&[])));
        p.push(Node::Text(".".into()));
        p.push(Node::Space);
        p.push(Node::Text("In".into()));
        p.push(Node::Space);
        p.push(italic(comma(&[&c[0], &c[2], &c[1]])));
        p.push(Node::Text(",".into()));
        p.push(Node::Space);
        p.extend(words("IFAAMAS,"));
        p.push(Node::Space);
        p.push(Node::Ref {
            kind: crate::tree::RefKind::PageRef,
            keys: vec!["LastPage".into()],
            text: None,
        });
        p.push(Node::Tie);
        p.push(Node::Text("pages.".into()));
        self.nodes(&p);
        // the copyright block, in the first column's footnotes
        let mut note = vec![italic(comma(&[&c[0], &c[3], &c[1], &c[2]]))];
        note.push(Node::Text(".".into()));
        note.push(Node::Space);
        let year = t.copyright_year.clone().unwrap_or(year);
        note.extend(words(&format!(
            "\u{a9} {year} International Foundation for Autonomous Agents and Multiagent \
             Systems (www.ifaamas.org). This work is licenced under the Creative Commons \
             Attribution 4.0 International (CC-BY 4.0) licence."
        )));
        self.footnote("", &note, false);
        self.par_end();
        self.pop_state();
    }

    /// revtex4-2's front matter (`aps`): the title in `\large\bfseries`, the authors in
    /// `\normalsize`, affiliations in `\small\itshape`, the abstract in `\small`,
    /// narrowed by 0.5in on each side.
    fn revtex_title(&mut self, t: &TitleData) {
        // the skips are measured against pdflatex (revtex's \frontmatter@title@above etc.)
        self.vskip(Glue::fixed(pt("1.66")));
        if let Some(title) = &t.title {
            self.push_state();
            self.size_cmd(Size::Large1);
            self.font_decl(FontDecl::Series(Series::Bold));
            self.centered_par(title);
            self.pop_state();
        }
        self.vskip(Glue::fixed(pt("12.47")));
        for (i, a) in t.authors.iter().enumerate() {
            self.centered_lines(a);
            for (who, af) in &t.affils {
                if *who == i || (*who == usize::MAX && i + 1 == t.authors.len()) {
                    self.push_state();
                    self.size_cmd(Size::Small);
                    self.font_decl(FontDecl::Shape(Shape::Italic));
                    self.centered_lines(af);
                    self.pop_state();
                }
            }
        }
        if let Some(a) = &t.abstract_body {
            self.vskip(Glue::fixed(pt("11.48")));
            self.push_state();
            let pi = self.class_size(Size::Normal).0;
            self.st_mut()
                .lengths
                .insert("parindent".into(), Glue::fixed(pi));
            self.narrow_block(pt("55.75"), Size::Small, a);
            self.pop_state();
        }
        self.vskip(Glue::fixed(pt("20")));
    }

    /// A block of paragraphs narrowed by `margin` on both sides, in `size`.
    fn narrow_block(&mut self, margin: Scaled, size: Size, body: &[Node]) {
        let w = self.line_width() - margin.mul_int(2);
        self.push_state();
        self.size_cmd(size);
        let list = self.vlist_in(body, w, false);
        self.pop_state();
        let mut b = vbox_nat(list);
        b.shift = margin;
        let bs = self.baselineskip();
        self.append_node(b.into_vlist(), bs);
    }

    /// llncs's `\@maketitle`: centred `\Large\bfseries` title, `.8cm`, the authors,
    /// `.35cm`, the institutes in `\small`.
    fn llncs_title(&mut self, t: &TitleData) {
        self.page_marker(PageMarker::NoTopFloats);
        if let Some(title) = &t.title {
            self.push_state();
            self.size_cmd(Size::Large2);
            self.font_decl(FontDecl::Series(Series::Bold));
            self.centered_par(title);
            self.pop_state();
        }
        self.vskip(Glue::fixed(pt("23.29")));
        let mut names: Vec<Node> = Vec::new();
        for (i, a) in t.authors.iter().enumerate() {
            if i > 0 {
                names.push(Node::Text(
                    if i + 1 == t.authors.len() {
                        " and"
                    } else {
                        ","
                    }
                    .into(),
                ));
                names.push(Node::Space);
            }
            names.extend(a.iter().cloned());
        }
        self.centered_par(&names);
        self.vskip(Glue::fixed(pt("9.95")));
        self.push_state();
        self.size_cmd(Size::Small);
        let affils: Vec<Vec<Node>> = t.affils.iter().map(|(_, a)| a.clone()).collect();
        for a in &affils {
            self.centered_lines(a);
        }
        self.pop_state();
        // \end{center} and the rest of \maketitle (measured: 18.2pt before the abstract's
        // own \topsep)
        self.vskip(Glue::new(pt("18.21"), pt("2"), pt("4")));
        self.vpush(LNode::kern(Scaled::ZERO));
    }

    /// elsarticle's `\pprintMaketitle`: `\Large` title, 18pt, authors, 10pt,
    /// addresses in `\footnotesize\itshape`, 36pt, `\hrule`, 12pt, **Abstract**,
    /// 10pt, keywords, `\hrule`, 12pt; the page has the `pprintTitle` style.
    fn els_title(&mut self, t: &TitleData) {
        self.page_marker(PageMarker::PageStyle {
            style: "pprintTitle".into(),
            this_page: true,
        });
        if let Some(title) = &t.title {
            self.push_state();
            self.size_cmd(Size::Large2);
            self.centered_par(title);
            self.pop_state();
        }
        self.vskip(Glue::fixed(pt("18")));
        let mut names: Vec<Node> = Vec::new();
        for (i, a) in t.authors.iter().enumerate() {
            if i > 0 {
                names.push(Node::Text(",".into()));
                names.push(Node::Space);
            }
            names.extend(a.iter().cloned());
        }
        self.centered_par(&names);
        self.vskip(Glue::fixed(pt("10")));
        self.push_state();
        self.size_cmd(Size::Footnote);
        self.font_decl(FontDecl::Shape(Shape::Italic));
        for (_, a) in &t.affils {
            self.centered_lines(a);
        }
        self.pop_state();
        // 36pt, less what the empty address paragraph does not add (measured)
        self.vskip(Glue::fixed(pt("29.86")));
        let w = self.line_width();
        let rule = |e: &mut Self| {
            e.vpush(LNode::Rule(folio_layout::Rule {
                width: Some(w),
                height: Some(pt("0.4")),
                depth: Some(Scaled::ZERO),
            }));
            e.set_ctx_prev_depth(Some(Scaled::ZERO));
        };
        rule(self);
        self.vskip(Glue::fixed(pt("12")));
        if let Some(a) = &t.abstract_body {
            self.push_state();
            self.st_mut()
                .lengths
                .insert("parindent".into(), Glue::fixed(Scaled::ZERO));
            self.noindent();
            self.push_state();
            self.font_decl(FontDecl::Series(Series::Bold));
            self.text("Abstract");
            self.pop_state();
            self.par_end();
            self.vskip(Glue::new(pt("6"), pt("2"), pt("2")));
            self.noindent();
            self.nodes(a);
            self.par_end();
            self.pop_state();
            self.vskip(Glue::fixed(pt("3.85")));
        }
        if let Some(k) = &t.keywords {
            self.noindent();
            self.push_state();
            self.font_decl(FontDecl::Shape(Shape::Italic));
            self.text("Keywords:");
            self.pop_state();
            self.nodes(&[Node::Space]);
            self.nodes(k);
            self.par_end();
            self.vskip(Glue::fixed(pt("10")));
        }
        rule(self);
        self.vskip(Glue::fixed(pt("12")));
    }

    /// The `abstract` environment of a native class; `false` for the article family.
    pub(crate) fn class_abstract(&mut self, body: &[Node]) -> bool {
        match self.doc.settings.class_style.abstract_kind {
            AbstractKind::Article => false,
            AbstractKind::InTitle => {
                self.nodes(body);
                true
            }
            AbstractKind::Ieee => {
                // \small\bfseries\textit{Abstract}---, then \vspace{0ex}\par
                self.par_end();
                if let Some(c) = self.ctx.last_mut() {
                    c.no_indent_next = false;
                    c.endpe = false;
                }
                self.push_state();
                self.size_cmd(Size::Small);
                self.font_decl(FontDecl::Series(Series::Bold));
                self.ensure_par();
                self.push_state();
                self.font_decl(FontDecl::Shape(Shape::Italic));
                self.text("Abstract");
                self.pop_state();
                self.text("\u{2014}");
                let body: Vec<Node> = body
                    .iter()
                    .skip_while(|n| matches!(n, Node::Space | Node::ParBreak))
                    .cloned()
                    .collect();
                self.nodes(&body);
                self.par_end();
                self.pop_state();
                true
            }
            AbstractKind::Icml => {
                // \centerline{\large\bf Abstract}\vspace{-0.12in}\begin{quote}..\end{quote}
                // \vskip 0.12in
                self.par_end();
                self.push_state();
                self.size_cmd(Size::Large1);
                self.font_decl(FontDecl::Series(Series::Bold));
                self.centered_par(&[Node::Text("Abstract".into())]);
                self.pop_state();
                // \vspace is `\vskip -0.12in \vskip\z@skip`: the quote's \addvspace
                // adds to it (it does not replace a negative skip)
                self.vskip(Glue::fixed(-pt("8.67")));
                self.vskip(Glue::ZERO);
                self.env(crate::tree::EnvKind::Quote, body);
                self.vskip(Glue::fixed(pt("8.67")));
                true
            }
            AbstractKind::Llncs => {
                // \list{}{\small \leftmargin=1cm \rightmargin\leftmargin
                //   \advance\topsep by 0.35cm}\item[\bfseries\abstractname]
                self.par_end();
                let cm = Scaled::parse("1cm").unwrap_or_default();
                self.addvspace(Glue::new(pt("8") + cm.xn_over_d(35, 100), pt("2"), pt("4")));
                let mut b = vec![
                    Node::Group(vec![
                        Node::Font(FontDecl::Series(Series::Bold)),
                        Node::Text("Abstract.".into()),
                    ]),
                    Node::Space,
                ];
                b.extend(
                    body.iter()
                        .skip_while(|n| matches!(n, Node::Space | Node::ParBreak))
                        .cloned(),
                );
                self.push_state();
                self.st_mut()
                    .lengths
                    .insert("parindent".into(), Glue::fixed(Scaled::ZERO));
                self.narrow_block(cm, Size::Small, &b);
                self.pop_state();
                // the list's \topsep and \partopsep below (measured against pdflatex)
                self.addvspace(Glue::new(
                    pt("12.2") + cm.xn_over_d(35, 100),
                    pt("2"),
                    pt("4"),
                ));
                if let Some(c) = self.ctx.last_mut() {
                    c.no_indent_next = false;
                }
                true
            }
        }
    }
}
