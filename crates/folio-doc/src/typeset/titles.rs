//! The title blocks and abstracts of the native class modules (SPEC §5.7,
//! `crate::classes`): `IEEEtran`, acmart, llncs, elsarticle and revtex4-2.
//!
//! Each `\maketitle` follows its class's `\@maketitle`: fonts, sizes and the skips
//! between the parts are the class's, and in two-column mode the block is the
//! optional argument of `\twocolumn` (`\@topnewpage`), as the classes set it. Author
//! rows: `IEEEtran`'s `\halign` blocks of natural width and its quantized title space,
//! acmart's `\@mkauthors@iii` rows, revtex's grouped addresses. acmart's journal formats
//! (`manuscript`, `acmsmall`, `acmlarge`, `acmtog`) are `acmtitle.rs`.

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

/// The styles of an author block: names, then the other lines.
type BlockStyle<'a, E> = (&'a dyn Fn(&mut E), &'a dyn Fn(&mut E));

/// A revtex author group: first and last author + 1, its affiliations, its
/// collaboration.
type RevtexGroup<'a> = (usize, usize, Vec<&'a Vec<Node>>, Option<&'a Vec<Node>>);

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
    out.retain(|l| !is_blank(l));
    out
}

/// Splits nodes into lines at every `\\`, also inside groups: a group cut by a `\\`
/// continues on the next line with its font declarations (`\IEEEauthorblockA{..\\..}`
/// is a group of lines).
fn deep_lines(nodes: &[Node]) -> Vec<Vec<Node>> {
    let mut out = vec![Vec::new()];
    for n in nodes {
        match n {
            Node::LineBreak { .. } => out.push(Vec::new()),
            Node::Group(inner) if has_line_break(inner) => {
                let parts = deep_lines(inner);
                let decls: Vec<Node> = parts
                    .first()
                    .map(|p| {
                        p.iter()
                            .filter(|x| matches!(x, Node::Font(_)))
                            .cloned()
                            .collect()
                    })
                    .unwrap_or_default();
                for (i, part) in parts.into_iter().enumerate() {
                    if i > 0 {
                        out.push(Vec::new());
                    }
                    let mut g = if i > 0 { decls.clone() } else { Vec::new() };
                    g.extend(part);
                    if let Some(l) = out.last_mut() {
                        l.push(Node::Group(g));
                    }
                }
            }
            other => {
                if let Some(l) = out.last_mut() {
                    l.push(other.clone());
                }
            }
        }
    }
    out
}

/// revtex's `description` in the abstract (`frontmatter@description`): no margins, each
/// item a paragraph run in after its label in bold with a colon. SPEC §5.7.
fn revtex_abstract_descriptions(body: &[Node]) -> Vec<Node> {
    let mut out = Vec::new();
    for n in body {
        match n {
            Node::List {
                kind: crate::tree::ListKind::Description,
                items,
                ..
            } => {
                for it in items {
                    // \topsep and \itemsep (+ \parsep) of the abstract's \small
                    out.push(Node::ParBreak);
                    out.push(Node::VSkip {
                        len: crate::tree::LengthExpr("3.2pt".into()),
                        add: true,
                    });
                    out.push(Node::NoIndent);
                    let mut label = vec![Node::Font(FontDecl::Series(Series::Bold))];
                    label.extend(it.label.iter().cloned());
                    label.push(Node::Text(":".into()));
                    out.push(Node::Group(label));
                    out.push(Node::Space);
                    out.extend(
                        it.body
                            .iter()
                            .skip_while(|x| matches!(x, Node::Space))
                            .cloned(),
                    );
                    out.push(Node::ParBreak);
                }
                out.push(Node::VSkip {
                    len: crate::tree::LengthExpr("3.2pt".into()),
                    add: true,
                });
            }
            other => out.push(other.clone()),
        }
    }
    out
}

/// The nodes with each footnote replaced by its mark; the notes (mark, text) are
/// appended to `notes` in order.
fn take_notes(nodes: &[Node], notes: &mut Vec<(String, Vec<Node>)>) -> Vec<Node> {
    nodes
        .iter()
        .map(|n| match n {
            Node::Footnote { mark, body, .. } => {
                notes.push((mark.clone(), body.clone()));
                Node::FootnoteMark(mark.clone())
            }
            Node::Group(g) => Node::Group(take_notes(g, notes)),
            other => other.clone(),
        })
        .collect()
}

/// `true` if the nodes set no ink: spaces, declarations and empty groups.
fn is_blank(nodes: &[Node]) -> bool {
    nodes.iter().all(|n| match n {
        Node::Space | Node::Font(_) => true,
        Node::Group(g) => is_blank(g),
        _ => false,
    })
}

fn has_line_break(nodes: &[Node]) -> bool {
    nodes.iter().any(|n| match n {
        Node::LineBreak { .. } => true,
        Node::Group(g) => has_line_break(g),
        _ => false,
    })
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

    /// One author block: a `\vtop` of `width` with the centred lines of the names
    /// (`name` style for the first `name_lines` lines) and of the affiliations (`rest`).
    fn author_vtop(
        &mut self,
        who: &[Node],
        affil: &[Vec<Node>],
        width: Scaled,
        name_lines: usize,
        style: BlockStyle<'_, Self>,
    ) -> folio_layout::BoxNode {
        let (name, rest) = style;
        let c = super::Ctx::new(super::CtxKind::VBox, width, Scaled::ZERO);
        self.ctx.push(c);
        self.push_state();
        self.parbox_restore();
        for (i, l) in lines(who).into_iter().enumerate() {
            self.push_state();
            if i < name_lines {
                name(self);
            } else {
                rest(self);
            }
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
        b.width = width;
        b
    }

    /// Author blocks side by side (`\hfill` between them, as `IEEEtran`'s journal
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
            let b = self.author_vtop(who, affil, share, 1, (name, rest));
            row.push(b.into_vlist());
        }
        let r = super::hbox_to(row, w);
        let bs = self.baselineskip();
        self.append_box(r, bs);
    }

    /// acmart's conference author rows (`\@mkauthors@iii`, SPEC §5.7): the authors
    /// given before an `\affiliation` share one block (their names, then the emails
    /// and affiliations in the order given); with g blocks a row holds g of them (up to
    /// 3), 2 for g = 4, 3 beyond; each block is (`\textwidth` − 1pc)/k − 1pc wide and
    /// followed by `\hspace{1pc}` (dropped at the end of a row), the rows centred
    /// and 1pc apart (`\lineskip`).
    fn acm_author_rows(
        &mut self,
        authors: &[AuthorBlock],
        name: &dyn Fn(&mut Self),
        rest: &dyn Fn(&mut Self),
    ) {
        // the groups: an author whose entries are only emails joins the next one
        let mut groups: Vec<(AuthorBlock, usize)> = Vec::new();
        let mut pending: Option<(AuthorBlock, usize)> = None;
        let is_email = |a: &Vec<Node>| matches!(a.as_slice(), [Node::Url(_)]);
        for (who, affil) in authors {
            let (mut g, mut names) = pending.take().unwrap_or_default();
            if !g.0.is_empty() {
                g.0.push(Node::LineBreak {
                    space: None,
                    star: false,
                });
            }
            g.0.extend(who.iter().cloned());
            g.1.extend(affil.iter().cloned());
            names += lines(who).len().max(1);
            let g = (g, names);
            if affil.iter().all(is_email) {
                pending = Some(g);
            } else {
                groups.push(g);
            }
        }
        if let Some(g) = pending {
            groups.push(g);
        }
        if groups.is_empty() {
            return;
        }
        let k: i32 = match groups.len() {
            1 => 1,
            2 | 4 => 2,
            _ => 3,
        };
        let w = self.line_width();
        let sep = pt("12");
        let wd = Scaled((w - sep).0 / k) - sep;
        let bs = self.baselineskip();
        let mut prev_d: Option<Scaled> = None;
        for row in groups.chunks(usize::try_from(k).unwrap_or(1)) {
            let mut list = vec![LNode::glue(Glue::fil())];
            for (i, ((who, affil), names)) in row.iter().enumerate() {
                if i > 0 {
                    list.push(LNode::kern(sep));
                }
                // the block's names are its first lines, in the name style
                let b = self.author_vtop(who, affil, wd, *names, (name, rest));
                list.push(b.into_vlist());
            }
            list.push(LNode::glue(Glue::fil()));
            let r = super::hbox_to(list, w);
            if let Some(pd) = prev_d {
                // \lineskip=1pc between the rows of tall blocks
                let g = bs.width - pd - r.height;
                self.vpush(LNode::glue(Glue::fixed(if g < Scaled::ZERO {
                    sep
                } else {
                    g
                })));
                prev_d = Some(r.depth);
                self.vpush(r.into_hlist());
                if let Some(c) = self.ctx.last_mut() {
                    c.v.prev_depth = prev_d;
                }
            } else {
                prev_d = Some(r.depth);
                self.append_box(r, bs);
            }
        }
    }

    /// `IEEEtran`'s (and ieeeconf's) conference author row: `\mbox{}\hfill` block
    /// `\hfill` block .. `\hfill\mbox{}` in one paragraph, each block a centred
    /// `\halign` of its natural width (`@IEEEauthorhalign`); the paragraph breaks at the
    /// `\hfill`s when the blocks do not fit on one line (the glue at a break is
    /// discarded). The rows of a block are spaced by struts alone (`\baselineskip` and
    /// `\lineskip` 0): 70% above and 30% below the baseline of 2.6ex (name rows, in the
    /// name font) or 2.75ex (affiliation rows); a block ended by `\and` has one more,
    /// empty, row (the `\and`'s optional-argument test starts it). SPEC §5.7.
    fn author_row_natural(
        &mut self,
        authors: &[AuthorBlock],
        name: &dyn Fn(&mut Self),
        rest: &dyn Fn(&mut Self),
    ) {
        if authors.is_empty() {
            return;
        }
        let w = self.line_width();
        let count = authors.len();
        let mut blocks = Vec::new();
        for (bi, (who, affil)) in authors.iter().enumerate() {
            let mut lines_of: Vec<(bool, Vec<Node>)> = Vec::new();
            let mut first = true;
            for l in deep_lines(who).into_iter().filter(|l| !is_blank(l)) {
                lines_of.push((first, l));
                first = false;
            }
            for a in affil {
                for l in deep_lines(a).into_iter().filter(|l| !is_blank(l)) {
                    lines_of.push((false, l));
                }
            }
            // `\IEEEauthorblockN`/`A` end their rows with `\crcr` (a `\\` here) and set
            // the strut; plain author text has the default 2.7ex strut and no extra row
            let last_break = who
                .iter()
                .rposition(|n| matches!(n, Node::LineBreak { .. }));
            let crcr = last_break.is_some_and(|i| is_blank(&who[i + 1..]));
            // material after the last `\crcr` (a `\thanks`, kept as an empty group)
            // starts one more row, as `\and` does
            let more = last_break.is_some_and(|i| {
                who[i + 1..]
                    .iter()
                    .any(|n| !matches!(n, Node::Space | Node::Font(_)))
            });
            // each row: its box and its strut (height, depth)
            let mut rows: Vec<(folio_layout::BoxNode, Scaled, Scaled)> = Vec::new();
            let mut last_strut = (Scaled::ZERO, Scaled::ZERO);
            for (is_name, l) in &lines_of {
                self.push_state();
                if *is_name {
                    name(self);
                } else {
                    rest(self);
                }
                let b = self.hbox_of(l);
                let ex = self.ex();
                self.pop_state();
                let total = if last_break.is_none() {
                    ex.xn_over_d(27, 10)
                } else if *is_name {
                    ex.xn_over_d(26, 10)
                } else {
                    ex.xn_over_d(275, 100)
                };
                let sh = total.xn_over_d(7, 10);
                let sd = total.xn_over_d(3, 10);
                last_strut = (sh, sd);
                rows.push((b, sh, sd));
            }
            let bw = rows
                .iter()
                .map(|r| r.0.width)
                .fold(Scaled::ZERO, Scaled::max)
                .min(w);
            let mut list: Vec<LNode> = Vec::new();
            let mut first_h = Scaled::ZERO;
            let mut total = Scaled::ZERO;
            for (i, (b, sh, sd)) in rows.into_iter().enumerate() {
                let (h, d) = (b.height.max(sh), b.depth.max(sd));
                let mut line = super::hbox_to(
                    vec![
                        LNode::glue(Glue::fil()),
                        b.into_hlist(),
                        LNode::glue(Glue::fil()),
                    ],
                    bw,
                );
                line.height = h;
                line.depth = d;
                if i == 0 {
                    first_h = h;
                }
                total = total + h + d;
                list.push(line.into_hlist());
            }
            if last_break.is_some() && (more || (bi + 1 < count && crcr)) {
                let mut e = super::hbox_to(Vec::new(), bw);
                e.height = last_strut.0;
                e.depth = last_strut.1;
                total = total + last_strut.0 + last_strut.1;
                list.push(e.into_hlist());
            }
            // \vtop: the baseline is that of the first row
            let mut b = vbox_nat(list);
            b.height = first_h;
            b.depth = total - first_h;
            b.width = bw;
            blocks.push(b);
        }
        // the lines of the paragraph: as many blocks as fit (the `\hfill`s have no width)
        let mut rows: Vec<Vec<folio_layout::BoxNode>> = vec![Vec::new()];
        let mut used = Scaled::ZERO;
        for b in blocks {
            if rows.last().is_some_and(|r| !r.is_empty()) && used + b.width > w {
                rows.push(Vec::new());
                used = Scaled::ZERO;
            }
            used += b.width;
            if let Some(r) = rows.last_mut() {
                r.push(b);
            }
        }
        let n = rows.len();
        let bs = self.baselineskip();
        // the paragraph's lines, as one box: `\baselineskip`, else no glue between them
        // (pdflatex: the lines of tall blocks touch)
        let mut par: Vec<LNode> = Vec::new();
        let (mut first_h, mut total, mut prev_d) = (Scaled::ZERO, Scaled::ZERO, None);
        for (i, row) in rows.into_iter().enumerate() {
            let mut list = Vec::new();
            if i == 0 {
                list.push(LNode::glue(Glue::fill()));
            }
            for (k, b) in row.into_iter().enumerate() {
                if k > 0 {
                    list.push(LNode::glue(Glue::fill()));
                }
                list.push(b.into_vlist());
            }
            if i + 1 == n {
                list.push(LNode::glue(Glue::fill()));
            }
            let r = super::hbox_to(list, w);
            if let Some(pd) = prev_d {
                let g = (bs.width - pd - r.height).max(Scaled::ZERO);
                par.push(LNode::glue(Glue::fixed(g)));
                total += g;
            } else {
                first_h = r.height;
            }
            total = total + r.height + r.depth;
            prev_d = Some(r.depth);
            par.push(r.into_hlist());
        }
        let mut b = vbox_nat(par);
        b.height = first_h;
        b.depth = total - first_h;
        b.width = w;
        self.append_node(b.into_vlist(), bs);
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
        // revtex: the notes of the title and the authors leave the block (their marks
        // stay) and go to the foot of the first column, as `\footnotetext`s
        let mut notes = Vec::new();
        let stripped;
        let t = if kind == TitleKind::Revtex {
            let mut c = t.clone();
            c.title = c.title.map(|x| take_notes(&x, &mut notes));
            c.authors = c
                .authors
                .iter()
                .map(|a| take_notes(a, &mut notes))
                .collect();
            for th in std::mem::take(&mut c.thanks) {
                take_notes(&th, &mut notes);
            }
            stripped = c;
            &stripped
        } else {
            t
        };
        let build = |e: &mut Self| match kind {
            TitleKind::Ieee => e.ieee_title(t),
            TitleKind::Acm if e.acm_journal().is_some() => e.acm_journal_title(t),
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
        for (mark, body) in &notes {
            self.footnotes += 1;
            self.footnote_insert(mark, body, false, None);
        }
        // what follows the top matter in the first column
        let journal = kind == TitleKind::Acm && self.acm_journal().is_some();
        match kind {
            TitleKind::Acm if journal => {
                // acmart's journal formats (`typeset/acmtitle.rs`): the first page's
                // notes, then the abstract, concepts, keywords and reference format;
                // `\global\@topnum\z@`: no float above the text of the first page
                self.acm_journal_notes(t);
                self.page_marker(PageMarker::NoTopFloats);
                self.acm_journal_front(t);
            }
            TitleKind::Acm => self.acm_abstract(t),
            TitleKind::Els | TitleKind::Revtex | TitleKind::Ieee | TitleKind::Llncs => {}
            TitleKind::Article => {}
        }
        let acm = kind == TitleKind::Acm;
        if acm && !journal {
            // acmart's `\@printendtopmatter`: `\par\bigskip` (sigconf's `\bigskipamount`
            // 7.69997pt plus 7.69997pt, pdflatex probe)
            self.par_end();
            self.vskip(Glue::new(pt("7.69997"), pt("7.69997"), Scaled::ZERO));
        }
        if let Some(c) = self.ctx.last_mut() {
            // acmart's `\maketitle` ends with `\@afterindentfalse\@afterheading`: the
            // next paragraph is not indented and a heading right after it adds no space
            c.no_indent_next = acm;
            if acm {
                c.nobreak = true;
                c.club_next = true;
            }
        }
        true
    }

    /// `IEEEtran`'s `\@maketitle` (conference): `\vskip\IEEEtitletopspace` (½
    /// `\baselineskip`) and 0.2em, the title in `\Huge`, 1em, the author row in
    /// `\sublargesize` (11/13.4pt) after `\vskip-0.25em`, `\addvspace{½\baselineskip}`.
    /// ieeeconf's: `\begin{center}\vskip0.25in`, the title in `\LARGE`, the rest as
    /// `IEEEtran`'s. In conference mode the author row is the `\hfill`-separated
    /// `\halign` blocks ([`Self::author_row_natural`]).
    fn ieee_title(&mut self, t: &TitleData) {
        let em = self.class_size(Size::Normal).0;
        let ieeeconf = self.doc.class.name == "ieeeconf";
        let has = |e: &Self, o: &str| e.doc.class.options.iter().any(|x| x == o);
        let conference = ieeeconf || has(self, "conference");
        let transmag = !conference && has(self, "transmag");
        // transmag sets its authors like a conference (`@IEEEauthorhalign`)
        let rows = conference || transmag;
        if ieeeconf {
            // \vskip0.25in after the centre environment's \topsep (pdflatex probe)
            self.vskip(Glue::fixed(pt("24.07")));
        } else {
            self.vskip(Glue::fixed(pt("6") + em.xn_over_d(2, 10)));
        }
        if let Some(title) = &t.title {
            self.push_state();
            // ieeeconf's \LARGE; transmag's \Huge\bfseries\LARGE; compsoc conferences'
            // `\normalsize\vskip 2\baselineskip\bfseries\Large` (the class's sans
            // serif is Times there); the skip above the title measured against
            // pdflatex (bare_conf_compsoc)
            let compsoc_conf = conference && has(self, "compsoc");
            if compsoc_conf {
                self.vskip(Glue::fixed(pt("42.7")));
                self.size_cmd(Size::Large2);
            } else if ieeeconf || transmag {
                self.size_cmd(Size::Large3);
            } else {
                self.size_cmd(Size::Huge2);
            }
            if transmag || compsoc_conf {
                self.font_decl(FontDecl::Series(Series::Bold));
            }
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
        // \@IEEEauthorblockconfadjspace: -0.25em, compsoc conferences 0.75 of the
        // unity \baselineskip; their affiliations are italic
        let compsoc_conf = conference && has(self, "compsoc");
        if compsoc_conf {
            self.vskip(Glue::fixed(pt("9")));
        } else {
            self.vskip(Glue::fixed(-em.xn_over_d(25, 100)));
        }
        let (authors, shared) = Self::authors_with_affils(t);
        let name = |e: &mut Self| e.fsize(pt("11"), pt("13.4"));
        let rest = |e: &mut Self| {
            e.size_cmd(Size::Normal);
            if compsoc_conf {
                e.font_decl(FontDecl::Shape(Shape::Italic));
            }
        };
        if rows {
            self.author_row_natural(&authors, &name, &rest);
        } else {
            self.author_row(&authors, &name, &rest);
        }
        for a in shared {
            self.centered_lines(&a);
        }
        if let Some(text) = &t.under_authors {
            // transmag: \vspace{0.5\baselineskip}, the abstract and index terms in a
            // \parbox of \textwidth, \vspace{-1\baselineskip}
            self.vskip(Glue::fixed(pt("6")));
            self.push_state();
            self.size_cmd(Size::Normal);
            self.font_decl(FontDecl::Series(Series::Medium));
            let w = self.line_width();
            let list = self.vlist_of(text, w, false);
            self.pop_state();
            let mut b = vbox_nat(list);
            b.width = w;
            let bs = self.baselineskip();
            self.append_node(b.into_vlist(), bs);
            // `\vspace` is `\vskip..\vskip\z@skip`: the `\addvspace` below still adds
            self.vskip(Glue::fixed(-pt("12")));
            self.vskip(Glue::ZERO);
        }
        if rows {
            // `\addvspace{0.5\baselineskip}` (the rows' struts are in the blocks)
            self.addvspace(Glue::fixed(pt("6")));
            if self.doc.class.twocolumn {
                self.ieee_title_space(ieeeconf, conference);
            }
        } else {
            // the journal's `\addvspace{0.5\baselineskip}` and quantized title space
            self.addvspace(Glue::fixed(pt("6")));
            if self.doc.class.twocolumn {
                self.ieee_title_space(false, false);
            }
        }
    }

    /// The space under `IEEEtran`'s two-column title (`\IEEEquantizevspace`, ieeeconf's
    /// `\@IEEEdynamictitlevspace`): about one `\baselineskip` (at least ¾; journals
    /// 2½, at least 2), chosen so that the columns under the title hold a whole number of lines:
    /// `IEEEtran` makes title + space − `\topskip` a multiple of `\baselineskip`,
    /// ieeeconf `\textheight` − title − space − `\topskip`. SPEC §5.7.
    fn ieee_title_space(&mut self, ieeeconf: bool, conference: bool) {
        let u = {
            self.push_state();
            self.size_cmd(Size::Normal);
            let b = self.baselineskip().width;
            self.pop_state();
            b
        };
        if u <= Scaled::ZERO {
            return;
        }
        let items: Vec<LNode> = self
            .ctx
            .last()
            .map(|c| {
                c.v.items
                    .iter()
                    .filter_map(|i| match i {
                        VItem::N(n) => Some(n.clone()),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        let h = vbox_nat(items).height;
        let topskip = self
            .register("topskip")
            .map_or(Scaled::pt(i32::from(self.doc.class.size)), |g| g.width);
        // conferences 1 and ¾ `\baselineskip`, journals 2½ and 2
        let (norm, min) = if conference {
            (u, u.xn_over_d(3, 4))
        } else {
            (u.xn_over_d(5, 2), u.mul_int(2))
        };
        let c = if ieeeconf {
            let m = self.geom.text_height - h - norm - topskip;
            let int = Scaled(m.0.div_euclid(u.0) * u.0);
            let r = int - m + u;
            if r < Scaled(u.0 / 2) {
                let c = norm - r;
                if c < min {
                    c + u
                } else {
                    c
                }
            } else {
                norm - r + u
            }
        } else {
            let a = h - topskip + norm;
            let rem = Scaled(a.0 - (a.0 / u.0) * u.0);
            let up = u - rem;
            let c = if rem < up { norm - rem } else { norm + up };
            if c < min {
                c + rem + up
            } else {
                c
            }
        };
        self.vskip(Glue::fixed(c));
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
        // \@authorfont and \@affiliationfont: sigconf \LARGE and \large, sigplan
        // \Large and \normalsize
        let sigplan = self.doc.class.options.iter().any(|o| o == "sigplan");
        let (name_size, affil_size) = if sigplan {
            (Size::Large2, Size::Normal)
        } else {
            (Size::Large3, Size::Large1)
        };
        let name = |e: &mut Self| e.size_cmd(name_size);
        let rest = |e: &mut Self| {
            e.size_cmd(if anonymous { name_size } else { affil_size });
        };
        if self.acm_conference_format() {
            self.acm_author_rows(&authors, &name, &rest);
        } else {
            self.author_row(&authors, &name, &rest);
        }
        for a in shared {
            self.push_state();
            self.size_cmd(Size::Large1);
            self.centered_lines(&a);
            self.pop_state();
        }
        if let Some(teaser) = &t.under_authors {
            // \@mkteasers: \par\bigskip, the figure (caption type `figure`), \medskip
            self.par_end();
            self.vskip(Glue::new(pt("12"), pt("4"), pt("4")));
            self.push_state();
            self.font_decl(FontDecl::Normal);
            self.font_decl(FontDecl::Size(Size::Normal));
            let w = self.line_width();
            let list = self.vlist_of(teaser, w, false);
            self.pop_state();
            let mut b = vbox_nat(list);
            b.width = w;
            let bs = self.baselineskip();
            self.append_node(b.into_vlist(), bs);
            self.vskip(Glue::new(pt("6"), pt("2"), pt("2")));
        }
        self.addvspace(Glue::fixed(pt("8")));
    }

    /// acmart's conference formats (`sigconf`, the default, and `sigplan`; also
    /// aamas), whose title block `\@mkauthors@iii` sets the authors in rows.
    fn acm_conference_format(&self) -> bool {
        !self.doc.class.options.iter().any(|o| {
            matches!(
                o.as_str(),
                "acmsmall" | "acmlarge" | "acmtog" | "manuscript"
            )
        })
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
            // `\section*{\abstractname}` in the class's section font
            run(self, if style.upper { "ABSTRACT" } else { "Abstract" }, a);
        }
        if let Some(k) = &t.keywords {
            // measured against pdflatex (sigconf): 9pt between the abstract and KEYWORDS
            self.vskip(Glue::fixed(pt("9")));
            run(self, if style.upper { "KEYWORDS" } else { "Keywords" }, k);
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

    /// revtex4-2's front matter (`aps`, `reprint`, grouped addresses; SPEC §5.7): the
    /// title in `\large\bfseries`; the authors in groups, each group ended by its
    /// affiliations (an author followed by an `\affiliation` closes the group) or by a
    /// `\collaboration`: the names joined by `,` and `and` with their note marks, the
    /// affiliations in `\small\itshape`, the collaboration as `(name)`; then `(Dated:
    /// date)` in `\small` and the abstract, narrowed to 400pt.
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
        // the groups: (first author, last author + 1, affiliations, collaboration)
        let n = t.authors.len();
        let mut groups: Vec<RevtexGroup<'_>> = Vec::new();
        let mut start = 0;
        for i in 0..n {
            let affils: Vec<&Vec<Node>> = t
                .affils
                .iter()
                .filter(|(w, _)| *w == i || (*w == usize::MAX && i + 1 == n))
                .map(|(_, a)| a)
                .collect();
            let collab = t
                .collaborations
                .iter()
                .find(|(k, _)| *k == i + 1)
                .map(|(_, c)| c);
            if !affils.is_empty() || collab.is_some() || i + 1 == n {
                groups.push((start, i + 1, affils, collab));
                start = i + 1;
            }
        }
        // aps's \frontmatter@authorformat: \centering with `\@flushglue` 0pt plus
        // .3\hsize, so the interword spaces stretch too
        self.push_state();
        let flush = Glue::new(
            Scaled::ZERO,
            self.line_width().xn_over_d(3, 10),
            Scaled::ZERO,
        );
        self.st_mut().lengths.insert("leftskip".into(), flush);
        self.st_mut().lengths.insert("rightskip".into(), flush);
        let superscript = self
            .doc
            .class
            .options
            .iter()
            .any(|o| o == "superscriptaddress");
        if superscript {
            self.revtex_superscript_addresses(t, &groups);
            groups.clear();
        }
        for (gi, (a, z, affils, collab)) in groups.into_iter().enumerate() {
            self.vskip(Glue::fixed(pt(if gi == 0 { "12.47" } else { "12.0" })));
            // `A, B, and C` (`A and B`)
            let mut names: Vec<Node> = Vec::new();
            for (k, au) in t.authors[a..z].iter().enumerate() {
                if k > 0 {
                    if z - a > 2 {
                        names.push(Node::Text(",".into()));
                    }
                    names.push(Node::Space);
                    if k + 1 == z - a {
                        names.push(Node::Text("and".into()));
                        names.push(Node::Space);
                    }
                }
                names.extend(au.iter().cloned());
            }
            self.centered_par(&names);
            // an author's several affiliations are joined by `and`
            let mut joined: Vec<Node> = Vec::new();
            for (k, af) in affils.iter().enumerate() {
                if k > 0 {
                    joined.push(Node::Space);
                    joined.push(Node::Text("and".into()));
                    joined.push(Node::LineBreak {
                        space: None,
                        star: false,
                    });
                }
                joined.extend(af.iter().cloned());
            }
            if !joined.is_empty() {
                self.push_state();
                self.size_cmd(Size::Small);
                self.font_decl(FontDecl::Shape(Shape::Italic));
                self.centered_lines(&joined);
                self.pop_state();
            }
            if let Some(c) = collab {
                self.vskip(Glue::fixed(pt("2.1")));
                let mut v = vec![Node::Text("(".into())];
                v.extend(c.iter().cloned());
                v.push(Node::Text(")".into()));
                self.centered_par(&v);
            }
        }
        self.pop_state();
        // (Dated: ..), when a `\date` is given (revtex's default is empty)
        if let Some(x) = t.date.as_ref().filter(|x| !is_blank(x)) {
            self.push_state();
            self.size_cmd(Size::Small);
            let mut d = words("(Dated:");
            d.push(Node::Space);
            d.extend(x.iter().cloned());
            d.push(Node::Text(")".into()));
            self.centered_par(&d);
            self.pop_state();
        }
        if let Some(a) = &t.abstract_body {
            self.vskip(Glue::fixed(pt("7.4")));
            self.push_state();
            // \small \parindent1em, 400pt wide (\frontmatter@abstractwidth)
            let pi = self.class_size(Size::Small).0;
            self.st_mut()
                .lengths
                .insert("parindent".into(), Glue::fixed(pi));
            let a = revtex_abstract_descriptions(a);
            let margin = Scaled((self.line_width() - pt("400")).0 / 2).max(Scaled::ZERO);
            self.narrow_block(margin, Size::Small, &a);
            self.pop_state();
        }
        self.vskip(Glue::fixed(pt("16.4")));
    }

    /// revtex's `superscriptaddress`: all names in one paragraph, each followed by the
    /// superscript numbers of its affiliations (numbered in order of first use) and its
    /// note marks; then each affiliation once, after its number, in `\small\itshape`;
    /// the collaborations after them. SPEC §5.7.
    fn revtex_superscript_addresses(&mut self, t: &TitleData, groups: &[RevtexGroup<'_>]) {
        let mut distinct: Vec<(String, &Vec<Node>)> = Vec::new();
        let mut names: Vec<Node> = Vec::new();
        let n = t.authors.len();
        for (a, z, affils, _) in groups {
            for i in *a..*z {
                let mut au = t.authors[i].clone();
                // the note marks at the end of the name join the affiliation numbers
                let mut notes = Vec::new();
                while let Some(last) = au.last() {
                    match last {
                        Node::FootnoteMark(m) => {
                            notes.insert(0, m.clone());
                            au.pop();
                        }
                        Node::Space => {
                            au.pop();
                        }
                        _ => break,
                    }
                }
                let mut marks = Vec::new();
                for af in affils {
                    let key = crate::tree::plain_text(af);
                    let k = distinct
                        .iter()
                        .position(|(d, _)| *d == key)
                        .unwrap_or_else(|| {
                            distinct.push((key, af));
                            distinct.len() - 1
                        });
                    marks.push((k + 1).to_string());
                }
                marks.extend(notes);
                if i > 0 {
                    if n > 2 {
                        names.push(Node::Text(",".into()));
                    }
                    names.push(Node::Space);
                    if i + 1 == n {
                        names.push(Node::Text("and".into()));
                        names.push(Node::Space);
                    }
                }
                names.extend(au);
                if !marks.is_empty() {
                    names.push(Node::FootnoteMark(marks.join(",")));
                }
            }
        }
        self.vskip(Glue::fixed(pt("12.47")));
        self.centered_par(&names);
        // \frontmatter@above@affiliation@script: \addvspace{3.5\p@}
        self.addvspace(Glue::fixed(pt("3.5")));
        self.push_state();
        self.size_cmd(Size::Small);
        self.font_decl(FontDecl::Shape(Shape::Italic));
        for (k, (_, af)) in distinct.iter().enumerate() {
            let mut v = vec![Node::FootnoteMark((k + 1).to_string())];
            v.extend(af.iter().cloned());
            self.centered_lines(&v);
        }
        self.pop_state();
        for (_, c) in &t.collaborations {
            self.vskip(Glue::fixed(pt("2.1")));
            let mut v = vec![Node::Text("(".into())];
            v.extend(c.iter().cloned());
            v.push(Node::Text(")".into()));
            self.centered_par(&v);
        }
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
            AbstractKind::Ieee if self.doc.class.options.iter().any(|o| o == "transmag") => {
                // transmag: no name, `\parindent 1em \small\bfseries\indent`, then
                // \vspace{1.34ex}
                self.par_end();
                self.push_state();
                let em = self.class_size(Size::Normal).0;
                self.size_cmd(Size::Small);
                self.font_decl(FontDecl::Series(Series::Bold));
                self.ensure_par();
                self.push_node(LNode::kern(em));
                let body: Vec<Node> = body
                    .iter()
                    .skip_while(|n| matches!(n, Node::Space | Node::ParBreak))
                    .cloned()
                    .collect();
                self.nodes(&body);
                self.par_end();
                let ex = self.ex();
                self.vskip(Glue::fixed(ex.xn_over_d(134, 100)));
                self.pop_state();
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
                // a list item: its lines break across pages (an abstract that does not
                // fit on the title page continues on the next, as in pdflatex)
                self.push_state();
                self.st_mut()
                    .lengths
                    .insert("parindent".into(), Glue::fixed(Scaled::ZERO));
                self.size_cmd(Size::Small);
                let (old_w, old_l) = {
                    let c = self.ctx_last();
                    (c.width, c.left)
                };
                {
                    let c = self.ctx_last();
                    c.width -= cm.mul_int(2);
                    c.left += cm;
                }
                if let Some(c) = self.ctx.last_mut() {
                    c.no_indent_next = true;
                }
                self.nodes(&b);
                self.par_end();
                {
                    let c = self.ctx_last();
                    c.width = old_w;
                    c.left = old_l;
                }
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
