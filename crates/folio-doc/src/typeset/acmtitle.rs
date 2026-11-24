//! acmart's journal formats' top matter (SPEC §5.7): `manuscript`, `acmsmall`,
//! `acmlarge` and `acmtog` (`\@mktitle@i`, `\@mkauthors@i`, `\@mkabstract`,
//! `\@specialsection`, `\@mkbibcitation` of acmart.cls). The title is a ragged-right
//! paragraph in the title font; each author line holds the names given before an
//! `\affiliation` (in capitals, joined by `and`), then the affiliations (institution
//! and country); the abstract, *CCS Concepts:*, *Additional Key Words and Phrases:* and
//! the *ACM Reference Format* follow in `\small`; the author notes, the authors'
//! addresses and the copyright block are the first page's notes (the last two as
//! manyfoot classes after the footnotes, `folio_layout::FOOTINS_B`).
//!
//! The data comes from `packages/titleblock.rs` (`TitleData::acm`); the conference
//! formats' title block is `titles.rs` (`acm_title`, `acm_abstract`).

use super::{vbox_nat, Engine, VItem};
use crate::tree::{AcmAddr, Family, FontDecl, Node, ParDecl, Series, Shape, Size, TitleData};
use folio_layout::{Glue, Node as LNode, Scaled};

/// acmart's journals (`\acmJournal` codes): short name and ISSN (`\@journalNameShort`,
/// `\@permissionCodeOne`), from acmart.cls 2024 (v2.03).
const JOURNALS: &[(&str, &str, &str)] = &[
    ("ACMJCSS", "ACM J. Comput. Sustain. Soc.", "2834-5533"),
    ("CIE", "ACM Comput. Entertain.", "1544-3574"),
    ("CSUR", "ACM Comput. Surv.", "0360-0300"),
    ("DGOV", "Digit. Gov. Res. Pract.", "2639-0175"),
    ("DLT", "Distrib. Ledger Technol.", "2769-6472"),
    ("DTRAP", "Digit. Threat. Res. Pract.", "2576-5337"),
    ("FAC", "Form. Asp. Comput.", "0934-5043"),
    ("GAMES", "ACM Games", "2832-5516"),
    ("HEALTH", "ACM Trans. Comput. Healthcare", "2637-8051"),
    (
        "IMWUT",
        "Proc. ACM Interact. Mob. Wearable Ubiquitous Technol.",
        "2474-9567",
    ),
    ("JACM", "J. ACM", "0004-5411"),
    ("JATS", "ACM J. Auton. Transport. Syst.", "2833-0528"),
    ("JDIQ", "ACM J. Data Inform. Quality", "1936-1955"),
    ("JDS", "ACM/IMS J. Data Sci.", "2831-3194"),
    ("JEA", "ACM J. Exp. Algor.", "1084-6654"),
    ("JERIC", "ACM J. Edu. Resources in Comput.", "1073-0516"),
    ("JETC", "ACM J. Emerg. Technol. Comput. Syst.", "1550-4832"),
    ("JOCCH", "ACM J. Comput. Cult. Herit.", "1556-4673"),
    ("JRC", "ACM J. Responsib. Comput.", "2832-0565"),
    (
        "PACMCGIT",
        "Proc. ACM Comput. Graph. Interact. Tech.",
        "2577-6193",
    ),
    ("PACMHCI", "Proc. ACM Hum.-Comput. Interact.", "2573-0142"),
    ("PACMMOD", "Proc. ACM Manag. Data", "2836-6573"),
    ("PACMNET", "Proc. ACM Netw.", "2834-5509"),
    ("PACMPL", "Proc. ACM Program. Lang.", "2475-1421"),
    ("PACMSE", "Proc. ACM Softw. Eng.", "2994-970X"),
    ("POMACS", "Proc. ACM Meas. Anal. Comput. Syst.", "2476-1249"),
    ("TAAS", "ACM Trans. Autonom. Adapt. Syst.", "1556-4665"),
    ("TACCESS", "ACM Trans. Access. Comput.", "1936-7228"),
    ("TACO", "ACM Trans. Arch. Code Optim.", "1544-3566"),
    ("TALG", "ACM Trans. Algor.", "1549-6325"),
    (
        "TALLIP",
        "ACM Trans. Asian Low-Resour. Lang. Inf. Process.",
        "2375-4699",
    ),
    ("TAP", "ACM Trans. Appl. Percept.", "1544-3558"),
    ("TCPS", "ACM Trans. Cyber-Phys. Syst.", "2378-962X"),
    ("TDS", "ACM/IMS Trans. Data Sci.", "2577-3224"),
    ("TEAC", "ACM Trans. Econ. Comput.", "2167-8375"),
    ("TECS", "ACM Trans. Embedd. Comput. Syst.", "1539-9087"),
    ("TELO", "ACM Trans. Evol. Learn.", "2688-3007"),
    ("THRI", "ACM Trans. Hum.-Robot Interact.", "2573-9522"),
    ("TIIS", "ACM Trans. Interact. Intell. Syst.", "2160-6455"),
    ("TIOT", "ACM Trans. Internet Things", "2577-6207"),
    ("TISSEC", "ACM Trans. Info. Syst. Sec.", "1094-9224"),
    ("TIST", "ACM Trans. Intell. Syst. Technol.", "2157-6904"),
    ("TKDD", "ACM Trans. Knowl. Discov. Data.", "1556-4681"),
    ("TMIS", "ACM Trans. Manag. Inform. Syst.", "2158-656X"),
    ("TOCE", "ACM Trans. Comput. Educ.", "1946-6226"),
    ("TOCHI", "ACM Trans. Comput.-Hum. Interact.", "1073-0516"),
    ("TOCL", "ACM Trans. Comput. Logic", "1529-3785"),
    ("TOCS", "ACM Trans. Comput. Syst.", "0734-2071"),
    ("TOCT", "ACM Trans. Comput. Theory", "1942-3454"),
    (
        "TODAES",
        "ACM Trans. Des. Autom. Electron. Syst.",
        "1084-4309",
    ),
    ("TODS", "ACM Trans. Datab. Syst.", "0362-5915"),
    ("TOG", "ACM Trans. Graph.", "0730-0301"),
    ("TOIS", "ACM Trans. Inf. Syst.", "1046-8188"),
    ("TOIT", "ACM Trans. Internet Technol.", "1533-5399"),
    ("TOMACS", "ACM Trans. Model. Comput. Simul.", "1049-3301"),
    (
        "TOMM",
        "ACM Trans. Multimedia Comput. Commun. Appl.",
        "1551-6857",
    ),
    (
        "TOMPECS",
        "ACM Trans. Model. Perform. Eval. Comput. Syst.",
        "2376-3639",
    ),
    ("TOMS", "ACM Trans. Math. Softw.", "0098-3500"),
    ("TOPC", "ACM Trans. Parallel Comput.", "2329-4949"),
    ("TOPS", "ACM Trans. Priv. Sec.", "2471-2566"),
    ("TOPLAS", "ACM Trans. Program. Lang. Syst.", "0164-0925"),
    ("TOPML", "ACM Trans. Probab. Mach. Learn.", "2836-8924"),
    ("TORS", "ACM Trans. Recomm. Syst.", "2770-6699"),
    ("TOS", "ACM Trans. Storage", "1553-3077"),
    ("TOSEM", "ACM Trans. Softw. Eng. Methodol.", "1049-331X"),
    ("TOSN", "ACM Trans. Sensor Netw.", "1550-4859"),
    ("TQC", "ACM Trans. Quantum Comput.", "2643-6817"),
    ("TRETS", "ACM Trans. Reconfig. Technol. Syst.", "1936-7406"),
    ("TSAS", "ACM Trans. Spatial Algorithms Syst.", "2374-0353"),
    ("TSC", "ACM Trans. Soc. Comput.", "2469-7818"),
    ("TSLP", "ACM Trans. Speech Lang. Process.", "1550-4875"),
    ("TWEB", "ACM Trans. Web", "1559-1131"),
];

/// The first sentence of acmart's permission texts.
const DIGITAL: &str = "Permission to make digital or hard copies of all or part of this work \
    for personal or classroom use is granted without fee provided that copies are not made or \
    distributed for profit or commercial advantage and that copies bear this notice and the \
    full citation on the first page.";

/// acmart's `\@copyrightpermission` texts after [`DIGITAL`] (`acmcopyright`,
/// `acmlicensed`), or whole (`usgov`, `usgovmixed`; the other modes take the
/// `rightsretained` text, SPEC §5.7).
fn permission(mode: &str) -> Option<(bool, &'static str)> {
    Some(match mode {
        "none" => return None,
        "acmcopyright" => (
            true,
            "Copyrights for components of this work owned by others than ACM must be \
             honored. Abstracting with credit is permitted. To copy otherwise, or republish, \
             to post on servers or to redistribute to lists, requires prior specific \
             permission and/or a fee. Request permissions from permissions@acm.org.",
        ),
        "acmlicensed" => (
            true,
            "Copyrights for components of this work owned by others than the author(s) must \
             be honored. Abstracting with credit is permitted. To copy otherwise, or \
             republish, to post on servers or to redistribute to lists, requires prior \
             specific permission and/or a fee. Request permissions from permissions@acm.org.",
        ),
        "usgov" => (
            false,
            "This paper is authored by an employee(s) of the United States Government and \
             is in the public domain. Non-exclusive copying or redistribution is allowed, \
             provided that the article citation is given and the authors and agency are \
             clearly identified as its source. All others Request permissions from \
             owner/author(s).",
        ),
        "usgovmixed" => (
            false,
            "ACM acknowledges that this contribution was authored or co-authored by an \
             employee, contractor, or affiliate of the United States government. As such, the \
             United States government retains a nonexclusive, royalty-free right to publish \
             or reproduce this article, or to allow others to do so, for government purposes \
             only. Request permissions from owner/author(s).",
        ),
        _ => (
            false,
            "Permission to make digital or hard copies of part or all of this work for \
             personal or classroom use is granted without fee provided that copies are not \
             made or distributed for profit or commercial advantage and that copies bear \
             this notice and the full citation on the first page. Copyrights for third-party \
             components of this work must be honored. For all other uses, contact the \
             owner/author(s).",
        ),
    })
}

/// `\@copyrightowner` of a copyright mode (`None`: `\@printcopyright` is false).
fn copyright_owner(mode: &str) -> Option<&'static str> {
    Some(match mode {
        "none" | "usgov" => return None,
        "acmcopyright" => "ACM.",
        "acmlicensed" | "licensedusgovmixed" | "licensedcagovmixed" | "licensedothergov" => {
            "Copyright held by the owner/author(s). Publication rights licensed to ACM."
        }
        "cagov" => "Copyright Crown in Right of Canada.",
        _ => "Copyright held by the owner/author(s).",
    })
}

/// LaTeX's `\andify`: `A and B`, `A, B, and C`.
fn andify(items: Vec<Vec<Node>>) -> Vec<Node> {
    let n = items.len();
    let mut out = Vec::new();
    for (i, it) in items.into_iter().enumerate() {
        if i > 0 {
            if n == 2 {
                out.extend([Node::Space, Node::Text("and".into()), Node::Space]);
            } else if i == n - 1 {
                out.extend([
                    Node::Text(",".into()),
                    Node::Space,
                    Node::Text("and".into()),
                    Node::Space,
                ]);
            } else {
                out.extend([Node::Text(",".into()), Node::Space]);
            }
        }
        out.extend(it);
    }
    out
}

/// `\\` as a space (`\@mkbibcitation`'s `\def\\{\unskip{} \ignorespaces}`).
fn flat(v: &[Node]) -> Vec<Node> {
    v.iter()
        .map(|n| match n {
            Node::LineBreak { .. } => Node::Space,
            Node::Group(g) => Node::Group(flat(g)),
            n => n.clone(),
        })
        .collect()
}

fn group(decls: &[FontDecl], body: Vec<Node>) -> Node {
    let mut g: Vec<Node> = decls.iter().map(|d| Node::Font(*d)).collect();
    g.extend(body);
    Node::Group(g)
}

fn text(s: &str) -> Vec<Node> {
    super::titles::words(s)
}

/// Appends `.` unless the text ends with punctuation (`\@addpunct.`).
fn add_punct(v: &mut Vec<Node>) {
    while matches!(v.last(), Some(Node::Space)) {
        v.pop();
    }
    let last = crate::tree::plain_text(v);
    if !last.trim_end().ends_with(['.', '?', '!']) {
        v.push(Node::Text(".".into()));
    }
}

impl Engine<'_> {
    /// The acmart journal format in effect (`manuscript`, `acmsmall`, `acmlarge`,
    /// `acmtog`), `None` for the conference formats and the other classes.
    pub(crate) fn acm_journal(&self) -> Option<&'static str> {
        if self.doc.settings.class_style.module != Some("acmart") {
            return None;
        }
        self.doc
            .class
            .options
            .iter()
            .find_map(|o| match o.as_str() {
                "manuscript" => Some("manuscript"),
                "acmsmall" => Some("acmsmall"),
                "acmlarge" => Some("acmlarge"),
                "acmtog" => Some("acmtog"),
                _ => None,
            })
    }

    fn acm_has(&self, o: &str) -> bool {
        self.doc.class.options.iter().any(|x| x == o)
    }

    /// `\bigskipamount` and `\medskipamount` (`.7` and `.35\baselineskip` of
    /// `\normalsize`, amsart's).
    fn acm_skips(&self) -> (Scaled, Scaled) {
        let bs = self.class_size_of(Size::Normal).1;
        (bs.xn_over_d(45875, 65536), bs.xn_over_d(22938, 65536))
    }

    fn class_size_of(&self, s: Size) -> (Scaled, Scaled) {
        crate::class::sized(self.doc.class.size, s, &self.doc.settings.size_overrides)
    }

    /// The top matter box of a journal format (`\mktitle@bx`: `\@mktitle@i`, then
    /// `\@mkauthors@i`, `\@mkteasers`), set by `\@printtopmatter` as a line of its own
    /// (in two columns, `acmtog`, as the `\twocolumn` top box).
    pub(crate) fn acm_journal_title(&mut self, t: &TitleData) {
        let fmt = self.acm_journal().unwrap_or("acmsmall");
        let tog = fmt == "acmtog";
        let (big, med) = self.acm_skips();
        let w = self.line_width();
        let c = super::Ctx::new(super::CtxKind::VBox, w, Scaled::ZERO);
        self.ctx.push(c);
        self.push_state();
        self.parbox_restore();
        self.st_mut()
            .lengths
            .insert("parindent".into(), Glue::fixed(Scaled::ZERO));
        // keep: the title: `\parbox[t]{\textwidth}{\raggedright\@titlefont\noindent title}`
        // (\LARGE\sffamily\bfseries; acmtog \Huge\sffamily), then `\par\bigskip`
        self.push_state();
        self.font_decl(FontDecl::Size(if tog { Size::Huge2 } else { Size::Large3 }));
        self.font_decl(FontDecl::Family(Family::Sans));
        if !tog {
            self.font_decl(FontDecl::Series(Series::Bold));
        }
        self.node(&Node::Par(ParDecl::RaggedRight));
        self.noindent();
        if let Some(title) = &t.title {
            self.nodes(title);
        }
        if let Some(sub) = &t.acm.subtitle {
            // keep: `\par\noindent{\@subtitlefont ..}`: \normalsize\mdseries (acmtog \LARGE)
            self.par_end();
            self.noindent();
            self.push_state();
            self.font_decl(FontDecl::Size(if tog {
                Size::Large3
            } else {
                Size::Normal
            }));
            self.font_decl(FontDecl::Series(Series::Medium));
            self.nodes(sub);
            self.par_end();
            self.pop_state();
        }
        self.par_end();
        self.pop_state();
        // keep: `\par\bigskip` and `\@mkauthors@i`'s `\par\medskip`; the authors follow the
        // `\unvbox` of the title box, which leaves `\prevdepth` ignored: no interline
        // glue above the first author line
        self.vskip(Glue::fixed(big));
        self.vskip(Glue::fixed(med));
        if let Some(c) = self.ctx.last_mut() {
            c.v.prev_depth = None;
        }
        if self.acm_has("anonymous") {
            let mut l = vec![Node::Font(FontDecl::Family(Family::Sans))];
            l.extend(crate::tree::uppercase_nodes(&text("Anonymous Author(s)")));
            self.acm_line(fmt, l, Vec::new());
        } else {
            self.acm_author_lines(t, fmt);
        }
        // keep: the closing `\medskip` in `\@authorfont`: amsart's `\large` and `\Large`
        // set `\medskipamount` to .35 of their `\baselineskip` (`\@adjustvertspacing`;
        // `\LARGE` keeps it)
        let author_size = Self::acm_author_size(fmt);
        let author_med = if author_size == Size::Large3 {
            med
        } else {
            self.class_size_of(author_size).1.xn_over_d(22938, 65536)
        };
        self.vskip(Glue::fixed(author_med));
        if let Some(teaser) = &t.under_authors {
            // keep: \@mkteasers: \par\bigskip, the figure, \medskip
            self.vskip(Glue::fixed(big));
            self.push_state();
            self.font_decl(FontDecl::Normal);
            self.font_decl(FontDecl::Size(Size::Normal));
            let list = self.vlist_of(teaser, w, false);
            self.pop_state();
            let mut b = vbox_nat(list);
            b.width = w;
            let bs = self.baselineskip();
            self.append_node(b.into_vlist(), bs);
            self.vskip(Glue::fixed(med));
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
        let mut b = vbox_nat(list);
        b.width = w;
        // keep: `\noindent\box\mktitle@bx\par`: a line of the main list
        let bs = self.baselineskip();
        self.append_node(b.into_vlist(), bs);
    }

    /// `\@typeset@author@line`s: the authors given before an `\affiliation` share a
    /// line, their names in capitals in `\@authorfont` joined by `and`, then `, ` and
    /// the affiliations in `\@affiliationfont` (journals: the institutions and the
    /// country; the email, department, street, city, state and postcode are not
    /// printed), joined by `and`.
    fn acm_author_lines(&mut self, t: &TitleData, fmt: &str) {
        let mut names: Vec<Vec<Node>> = Vec::new();
        let mut affils: Vec<Vec<Node>> = Vec::new();
        let mut flush = false;
        let mut note = 0usize;
        for a in &t.acm.addresses {
            match a {
                AcmAddr::Author(n) => {
                    if flush && !names.is_empty() {
                        let (n, a) = (std::mem::take(&mut names), std::mem::take(&mut affils));
                        self.acm_line(fmt, andify(n), a);
                    }
                    flush = false;
                    names.push(crate::tree::uppercase_nodes(n));
                }
                AcmAddr::NoteMark(m) => {
                    let k = if let Some(k) = m {
                        *k
                    } else {
                        note += 1;
                        note
                    };
                    if let Some(last) = names.last_mut() {
                        last.push(Node::FootnoteMark(crate::build::fnsymbol(k)));
                    }
                }
                AcmAddr::Affiliation(parts) => {
                    flush = true;
                    if parts.is_empty() {
                        continue;
                    }
                    let mut v: Vec<Node> = Vec::new();
                    for (k, p) in parts {
                        match k.as_str() {
                            "institution" => {
                                if !v.is_empty() {
                                    v.push(Node::Tie);
                                }
                                v.extend(p.iter().cloned());
                            }
                            "country" => {
                                v.extend([Node::Text(",".into()), Node::Space]);
                                v.extend(p.iter().cloned());
                            }
                            _ => {}
                        }
                    }
                    affils.push(v);
                }
                AcmAddr::Email(_) => {}
            }
        }
        if !names.is_empty() {
            self.acm_line(fmt, andify(names), affils);
        }
    }

    /// One author line: `\par\noindent` names `, {affiliations}\par`, the paragraph in
    /// `\@authorfont` (its `\baselineskip`).
    /// `\@authorfont`'s size: `\large` (acmsmall), `\LARGE` (acmtog), `\Large`.
    fn acm_author_size(fmt: &str) -> Size {
        match fmt {
            "acmsmall" => Size::Large1,
            "acmtog" => Size::Large3,
            _ => Size::Large2,
        }
    }

    fn acm_line(&mut self, fmt: &str, names: Vec<Node>, affils: Vec<Vec<Node>>) {
        let name_size = Self::acm_author_size(fmt);
        // keep: `\@affiliationfont`: \small\normalfont (acmsmall), \large (acmtog: the sans
        // serif of the names), \normalsize\normalfont
        let affil = match fmt {
            "acmsmall" => (Size::Small, true),
            "acmtog" => (Size::Large1, false),
            _ => (Size::Normal, true),
        };
        self.push_state();
        self.font_decl(FontDecl::Size(name_size));
        self.font_decl(FontDecl::Family(Family::Sans));
        self.node(&Node::Par(ParDecl::Justified));
        self.noindent();
        self.nodes(&names);
        if !affils.is_empty() {
            self.nodes(&[Node::Text(",".into()), Node::Space]);
            let mut decls = vec![FontDecl::Size(affil.0)];
            if affil.1 {
                decls.extend([
                    FontDecl::Family(Family::Roman),
                    FontDecl::Series(Series::Medium),
                    FontDecl::Shape(Shape::Upright),
                ]);
            }
            self.nodes(&[group(&decls, andify(affils))]);
        }
        self.par_end();
        self.pop_state();
    }

    /// The first page's notes of a journal format (`\maketitle`): the author notes
    /// (marked `*`, `†`, ..), then the authors' addresses and the copyright block as
    /// manyfoot's classes after the footnotes.
    pub(crate) fn acm_journal_notes(&mut self, t: &TitleData) {
        for (i, n) in t.acm.author_notes.iter().enumerate() {
            self.footnote_insert(&crate::build::fnsymbol(i + 1), n, false, None);
        }
        let anonymous = self.acm_has("anonymous");
        if !anonymous {
            let mut a = match &t.acm.authors_addresses {
                Some(a) => a.clone(),
                None => self.acm_addresses(t),
            };
            if !a.is_empty() {
                add_punct(&mut a);
                self.footnote_insert("", &a, false, None);
            }
        }
        if let Some(c) = self.acm_copyright(t) {
            self.footnote_insert("", &c, false, None);
        }
    }

    /// `\@mkauthorsaddresses`: *Authors' addresses:* then each author with its email
    /// and affiliation parts joined by `, `, the authors by `; `.
    fn acm_addresses(&self, t: &TitleData) -> Vec<Node> {
        let addrs = &t.acm.addresses;
        let authors = addrs
            .iter()
            .filter(|a| matches!(a, AcmAddr::Author(_)))
            .count();
        if authors == 0 {
            return Vec::new();
        }
        let mut groups = 0;
        let mut inside = false;
        for a in addrs {
            match a {
                AcmAddr::Author(_) if !inside => {
                    groups += 1;
                    inside = true;
                }
                AcmAddr::Affiliation(_) => inside = false,
                _ => {}
            }
        }
        let mut out = text(&format!(
            "{} {}",
            if authors > 1 {
                "Authors\u{2019}"
            } else {
                "Author\u{2019}s"
            },
            if groups > 1 { "addresses:" } else { "address:" }
        ));
        out.push(Node::Space);
        let comma = |out: &mut Vec<Node>| out.extend([Node::Text(",".into()), Node::Space]);
        let mut first = true;
        for a in addrs {
            match a {
                AcmAddr::Author(n) => {
                    if !first {
                        out.extend([Node::Text(";".into()), Node::Space]);
                    }
                    first = false;
                    out.extend(flat(n));
                }
                AcmAddr::Email(e) => {
                    comma(&mut out);
                    out.push(Node::Url(e.clone()));
                }
                AcmAddr::Affiliation(parts) => {
                    let mut inst = 0;
                    for (k, p) in parts {
                        match k.as_str() {
                            "position" => {}
                            "institution" => {
                                if inst > 0 {
                                    out.extend(text(" and "));
                                } else {
                                    comma(&mut out);
                                }
                                inst += 1;
                                out.extend(p.iter().cloned());
                            }
                            _ => {
                                comma(&mut out);
                                out.extend(p.iter().cloned());
                            }
                        }
                    }
                }
                AcmAddr::NoteMark(_) => {}
            }
        }
        out
    }

    /// The month and year of the issue: `\acmMonth`, `\acmYear` (default: the date).
    fn acm_date(&self, t: &TitleData) -> (u32, String) {
        let (y, m, _) = self.doc.settings.today;
        let month = t
            .acm
            .month
            .as_deref()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(m);
        let year = t.acm_year.clone().unwrap_or_else(|| y.to_string());
        (month, year)
    }

    /// The journal's short name and ISSN (`\acmJournal`).
    fn acm_journal_names(t: &TitleData) -> (String, String) {
        t.acm
            .journal
            .as_deref()
            .and_then(|j| JOURNALS.iter().find(|(c, _, _)| *c == j))
            .map_or_else(
                || (String::new(), "XXXX-XXXX".into()),
                |(_, s, i)| ((*s).to_string(), (*i).to_string()),
            )
    }

    /// `\footnotetextcopyrightpermission`'s text: the permission, the conference line
    /// (conference data, not `manuscript`), the copyright line and the journal's
    /// (`ACM ISSN/year/month-ARTn` and the DOI), the conference's (ISBN, DOI) or
    /// *Manuscript submitted to ACM*. `None` when the document redefined the command
    /// to drop it or with `nonacm`.
    fn acm_copyright(&self, t: &TitleData) -> Option<Vec<Node>> {
        if self.acm_has("nonacm") {
            return None;
        }
        if let Some(d) = self
            .doc
            .settings
            .names
            .get("footnotetextcopyrightpermission")
        {
            if !d.contains("#1") {
                return None;
            }
        }
        let mode = t.acm.copyright.as_deref().unwrap_or("acmlicensed");
        let manuscript = self.acm_has("manuscript");
        let bibstrip = t.acm.conference.is_none();
        let (month, year) = self.acm_date(t);
        let cyear = t.copyright_year.clone().unwrap_or_else(|| year.clone());
        let br = || Node::LineBreak {
            space: None,
            star: false,
        };
        let mut out = Vec::new();
        if !self.acm_has("authorversion") {
            if let Some((digital, p)) = permission(mode) {
                if digital {
                    out.extend(text(DIGITAL));
                    out.push(Node::Space);
                }
                out.extend(text(p));
                out.push(Node::ParBreak);
            }
        }
        if !manuscript && !bibstrip {
            if let Some([short, _, date, venue]) = &t.acm.conference {
                let mut v = flat(short);
                v.extend([Node::Text(",".into()), Node::Space]);
                v.extend(flat(date));
                v.extend([Node::Text(",".into()), Node::Space]);
                v.extend(flat(venue));
                out.push(group(&[FontDecl::Shape(Shape::Italic)], v));
                out.push(Node::ParBreak);
            }
        }
        if let Some(owner) = copyright_owner(mode) {
            out.extend(text(&format!("\u{a9} {cyear} {owner}")));
            out.push(br());
        } else {
            out.extend(text(&format!("{cyear}.")));
            out.push(Node::Space);
        }
        let doi = t
            .acm
            .doi
            .clone()
            .unwrap_or_else(|| "10.1145/nnnnnnn.nnnnnnn".into());
        if manuscript {
            out.extend(text("Manuscript submitted to ACM"));
            out.push(br());
        } else if !self.acm_has("authorversion") {
            if bibstrip {
                let (_, issn) = Self::acm_journal_names(t);
                let art = t.acm.article.clone().unwrap_or_default();
                out.extend([
                    Node::Text("ACM".into()),
                    Node::Tie,
                    Node::Text(format!("{issn}/{year}/{month}-ART{art}")),
                    br(),
                ]);
                out.push(Node::Url(format!("https://doi.org/{doi}")));
            } else {
                let isbn = t
                    .acm
                    .isbn
                    .clone()
                    .unwrap_or_else(|| "978-x-xxxx-xxxx-x/YY/MM".into());
                if !isbn.is_empty() {
                    out.extend([
                        Node::Text("ACM".into()),
                        Node::Tie,
                        Node::Text("ISBN".into()),
                        Node::Tie,
                        Node::Text(isbn),
                        br(),
                    ]);
                }
                out.push(Node::Url(format!("https://doi.org/{doi}")));
            }
        }
        while matches!(out.last(), Some(Node::LineBreak { .. } | Node::Space)) {
            out.pop();
        }
        // keep: `\parindent\z@\parskip0.1\baselineskip` (of \footnotesize)
        let mut g = vec![
            Node::SetLength {
                name: "parindent".into(),
                value: crate::tree::LengthExpr("0pt".into()),
                add: false,
            },
            Node::SetLength {
                name: "parskip".into(),
                value: crate::tree::LengthExpr(".1\\baselineskip".into()),
                add: false,
            },
        ];
        g.extend(out);
        Some(g)
    }

    /// What `\maketitle` sets after the top matter in a journal format: the abstract in
    /// `\small` (its first paragraph not indented), *CCS Concepts:* and *Additional Key
    /// Words and Phrases:* (`\@specialsection`: `\par\medskip\small\noindent` name `: `),
    /// the *ACM Reference Format* (`\@mkbibcitation`) and `\par\bigskip`.
    pub(crate) fn acm_journal_front(&mut self, t: &TitleData) {
        let (big, med) = self.acm_skips();
        let medskip = Glue::new(med, med, Scaled::ZERO);
        if let Some(a) = &t.abstract_body {
            // keep: `\everypar{\setbox\z@\lastbox\everypar{}}`: the first paragraph (after
            // any blank lines) is not indented
            let start = a
                .iter()
                .position(|n| !matches!(n, Node::ParBreak | Node::Space))
                .unwrap_or(a.len());
            self.push_state();
            self.font_decl(FontDecl::Size(Size::Small));
            self.noindent();
            self.nodes(&a[start..]);
            self.par_end();
            self.pop_state();
        }
        let special = |e: &mut Self, name: &str, body: Vec<Node>| {
            e.par_end();
            e.vskip(medskip);
            e.push_state();
            e.font_decl(FontDecl::Size(Size::Small));
            e.noindent();
            let mut v = text(&format!("{name}:"));
            v.push(Node::Space);
            v.extend(body);
            e.nodes(&v);
            e.par_end();
            e.pop_state();
        };
        if t.acm.print_ccs != Some(false) && !t.acm.concepts.is_empty() {
            special(self, "CCS Concepts", Self::acm_concepts(t));
        }
        if let Some(k) = &t.keywords {
            special(self, "Additional Key Words and Phrases", k.clone());
        }
        let printref = t.acm.print_acmref.unwrap_or(!self.acm_has("nonacm"));
        if printref {
            self.acm_bibcitation(t, medskip);
        }
        // keep: \@printendtopmatter: \par\bigskip
        self.par_end();
        self.vskip(Glue::new(big, big, Scaled::ZERO));
    }

    /// `\@concepts`: each general concept once, `• **General**`, then ` → ` and its
    /// specific concepts (weight ≥ 500 bold, ≥ 300 italic) joined by `; `; the last
    /// specific concept ends with `.`.
    fn acm_concepts(t: &TitleData) -> Vec<Node> {
        let cs = &t.acm.concepts;
        let mut order: Vec<&Vec<Node>> = Vec::new();
        for (_, g, _) in cs {
            if !order
                .iter()
                .any(|o| crate::tree::plain_text(o) == crate::tree::plain_text(g))
            {
                order.push(g);
            }
        }
        let mut left = cs.len();
        let mut out = Vec::new();
        for g in order {
            let key = crate::tree::plain_text(g);
            out.push(Node::Text("\u{2022}".into()));
            out.push(Node::Space);
            out.push(group(&[FontDecl::Series(Series::Bold)], g.clone()));
            let specs: Vec<_> = cs
                .iter()
                .filter(|(_, gg, s)| crate::tree::plain_text(gg) == key && !s.is_empty())
                .collect();
            if specs.is_empty() {
                out.extend([Node::Text(";".into()), Node::Space]);
                continue;
            }
            // keep: `\textrightarrow` is `$\rightarrow$`
            out.extend([
                Node::Space,
                Node::Symbol {
                    font: "cmsy",
                    code: 0x21,
                },
                Node::Space,
            ]);
            for (w, _, s) in specs {
                left -= 1;
                let body = s.clone();
                out.push(if *w > 499 {
                    group(&[FontDecl::Series(Series::Bold)], body)
                } else if *w > 299 {
                    group(&[FontDecl::Shape(Shape::Italic)], body)
                } else {
                    Node::Group(body)
                });
                if left == 0 {
                    out.push(Node::Text(".".into()));
                } else {
                    out.extend([Node::Text(";".into()), Node::Space]);
                }
            }
        }
        while matches!(out.last(), Some(Node::Space)) {
            out.pop();
        }
        out
    }

    /// `\@mkbibcitation`: **ACM Reference Format:**, then the authors, the year, the
    /// title and the journal (`J. ACM 37, 4, Article 111 (August 2018), N pages.`) or
    /// the proceedings (`In *booktitle*. ACM, New York, NY, USA, N pages.`), and the
    /// DOI.
    fn acm_bibcitation(&mut self, t: &TitleData, medskip: Glue) {
        self.par_end();
        self.vskip(medskip);
        self.push_state();
        self.font_decl(FontDecl::Size(Size::Small));
        self.noindent();
        self.nodes(&[group(
            &[FontDecl::Series(Series::Bold)],
            text("ACM Reference Format:"),
        )]);
        self.par_end();
        self.vpush(LNode::Penalty(10_000));
        self.noindent();
        let (month, year) = self.acm_date(t);
        let mut p = if self.acm_has("anonymous") {
            text("Anonymous Author(s)")
        } else {
            andify(t.authors.iter().map(|a| flat(a)).collect())
        };
        p.extend([Node::Text(".".into()), Node::Space]);
        p.extend(text(&format!("{year}.")));
        p.push(Node::Space);
        p.extend(flat(t.title.as_deref().unwrap_or(&[])));
        match &t.acm.subtitle {
            Some(s) => {
                p.extend([Node::Text(":".into()), Node::Space]);
                p.extend(flat(s));
                p.push(Node::Text(".".into()));
            }
            None => p.push(Node::Text(".".into())),
        }
        p.push(Node::Space);
        let pages = || {
            vec![
                Node::Ref {
                    kind: crate::tree::RefKind::PageRef,
                    keys: vec!["LastPage".into()],
                    text: None,
                },
                Node::Tie,
                Node::Text("pages.".into()),
            ]
        };
        let article = t.acm.article.clone().unwrap_or_default();
        match &t.acm.conference {
            None => {
                let (short, _) = Self::acm_journal_names(t);
                p.push(group(&[FontDecl::Shape(Shape::Italic)], text(&short)));
                p.push(Node::Space);
                let vol = t.acm.volume.clone().unwrap_or_else(|| "1".into());
                let num = t.acm.number.clone().unwrap_or_else(|| "1".into());
                p.extend(text(&format!("{vol}, {num}")));
                if article.is_empty() {
                    p.push(Node::Space);
                } else {
                    p.extend([
                        Node::Text(",".into()),
                        Node::Space,
                        Node::Text("Article".into()),
                        Node::Tie,
                        Node::Text(article),
                        Node::Space,
                    ]);
                }
                let m = [
                    "January",
                    "February",
                    "March",
                    "April",
                    "May",
                    "June",
                    "July",
                    "August",
                    "September",
                    "October",
                    "November",
                    "December",
                ]
                .get(usize::try_from(month).unwrap_or(1).saturating_sub(1))
                .copied()
                .unwrap_or("");
                p.push(Node::Text(format!("({m}")));
                p.push(Node::Tie);
                p.push(Node::Text(format!("{year}),")));
                p.push(Node::Space);
                p.extend(pages());
            }
            Some([short, name, _, _]) => {
                let book = t.acm.booktitle.clone().unwrap_or_else(|| {
                    let mut b = text("Proceedings of ");
                    b.extend(flat(name));
                    if crate::tree::plain_text(name) != crate::tree::plain_text(short) {
                        b.push(Node::Space);
                        b.push(Node::Text("(".into()));
                        b.extend(flat(short));
                        b.push(Node::Text(")".into()));
                    }
                    b
                });
                p.extend(text("In "));
                let mut it = book;
                it.push(Node::Text(".".into()));
                p.push(group(&[FontDecl::Shape(Shape::Italic)], it));
                p.push(Node::Space);
                p.extend(text("ACM, New York, NY, USA"));
                if !article.is_empty() {
                    p.extend([
                        Node::Text(",".into()),
                        Node::Space,
                        Node::Text("Article".into()),
                        Node::Tie,
                        Node::Text(article),
                    ]);
                }
                p.extend([Node::Text(",".into()), Node::Space]);
                p.extend(pages());
            }
        }
        let doi = t
            .acm
            .doi
            .clone()
            .unwrap_or_else(|| "10.1145/nnnnnnn.nnnnnnn".into());
        if !doi.is_empty() {
            p.push(Node::Space);
            p.push(Node::Url(format!("https://doi.org/{doi}")));
        }
        self.nodes(&p);
        self.par_end();
        self.pop_state();
    }
}
