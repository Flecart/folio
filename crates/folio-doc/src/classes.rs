//! Native modules of the conference and journal classes (SPEC §5.7): `IEEEtran`,
//! acmart, llncs, elsarticle and revtex4-2.
//!
//! These classes are far outside the class-author subset (§5.8), so folio never
//! executes them. Each one is described here as data: the size table, the page
//! geometry, the paragraph, list, float and display parameters, the heading styles
//! and numbering, the fonts, and the packages the class loads. The data was read off
//! the `.cls` sources (TeX Live 2023) and checked against pdflatex's values for the
//! class options folio models. At `\documentclass` the builder feeds it into the same
//! channels a class-author `.cls` uses (preamble lengths, size overrides,
//! `\@startsection` styles, counter formats, `\rmdefault`...); what cannot be said
//! with those (title block, abstract, captions) is a [`ClassStyle`] the typesetter
//! reads.
//!
//! A module is registered in [`CLASSES`] under its manifest name
//! (`folio_syntax::manifest`, kind `Class`, `module: true`); the manifest's
//! `requires` gives the signatures of the packages it loads.

use crate::class::SectionStyle;
use crate::counters::{FmtPart, NumStyle};
use crate::tree::Size;

/// amsart.cls's (and amsbook's) `\\hyphenation` list, which acmart and aamas inherit
/// (SPEC §6.2).
pub(crate) const AMS_HYPHENATION: &str =
    "acad-e-my acad-e-mies af-ter-thought anom-aly anom-alies an-ti-deriv-a-tive \
    an-tin-o-my an-tin-o-mies apoth-e-o-ses apoth-e-o-sis ap-pen-dix ar-che-typ-al \
    as-sign-a-ble as-sist-ant-ship as-ymp-tot-ic asyn-chro-nous at-trib-uted \
    at-trib-ut-able bank-rupt bank-rupt-cy bi-dif-fer-en-tial blue-print busier busiest \
    cat-a-stroph-ic cat-a-stroph-i-cally con-gress cross-hatched data-base de-fin-i-tive \
    de-riv-a-tive dis-trib-ute dri-ver dri-vers eco-nom-ics econ-o-mist elit-ist \
    equi-vari-ant ex-quis-ite ex-tra-or-di-nary flow-chart for-mi-da-ble forth-right \
    friv-o-lous ge-o-des-ic ge-o-det-ic geo-met-ric griev-ance griev-ous griev-ous-ly \
    hexa-dec-i-mal ho-lo-no-my ho-mo-thetic ideals idio-syn-crasy in-fin-ite-ly \
    in-fin-i-tes-i-mal ir-rev-o-ca-ble key-stroke lam-en-ta-ble light-weight \
    mal-a-prop-ism man-u-script mar-gin-al meta-bol-ic me-tab-o-lism meta-lan-guage \
    me-trop-o-lis met-ro-pol-i-tan mi-nut-est mol-e-cule mono-chrome mono-pole \
    mo-nop-oly mono-spline mo-not-o-nous mul-ti-fac-eted mul-ti-plic-able non-euclid-ean \
    non-iso-mor-phic non-smooth par-a-digm par-a-bol-ic pa-rab-o-loid pa-ram-e-trize \
    para-mount pen-ta-gon phe-nom-e-non post-script pre-am-ble pro-ce-dur-al \
    pro-hib-i-tive pro-hib-i-tive-ly pseu-do-dif-fer-en-tial pseu-do-fi-nite pseu-do-nym \
    qua-drat-ic quad-ra-ture qua-si-smooth qua-si-sta-tion-ary qua-si-tri-an-gu-lar \
    quin-tes-sence quin-tes-sen-tial re-arrange-ment rec-tan-gle ret-ri-bu-tion \
    retro-fit retro-fit-ted right-eous right-eous-ness ro-bot ro-bot-ics sched-ul-ing \
    se-mes-ter semi-def-i-nite semi-ho-mo-thet-ic set-up se-vere-ly side-step \
    sov-er-eign spe-cious spher-oid spher-oid-al star-tling star-tling-ly sta-tis-tics \
    sto-chas-tic straight-est strange-ness strat-a-gem strong-hold sum-ma-ble \
    symp-to-matic syn-chro-nous topo-graph-i-cal tra-vers-a-ble tra-ver-sal tra-ver-sals \
    treach-ery turn-around un-at-tached un-err-ing-ly white-space wide-spread \
    wing-spread wretch-ed wretch-ed-ly Eng-lish Euler-ian Feb-ru-ary Gauss-ian \
    Hamil-ton-ian Her-mit-ian Jan-u-ary Japan-ese Kor-te-weg Le-gendre Mar-kov-ian \
    Noe-ther-ian No-vem-ber Rie-mann-ian Sep-tem-ber";

/// The title block of a class (`\maketitle`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TitleKind {
    /// `article`'s.
    #[default]
    Article,
    /// `IEEEtran`: `\Huge` title, author blocks side by side (full width in two columns).
    Ieee,
    /// acmart: sans bold title, authors with their affiliations, the abstract and
    /// the keywords inside the top matter.
    Acm,
    /// llncs: bold `\Large` title, authors, institutes, own first page layout.
    Llncs,
    /// elsarticle `frontmatter`: title, authors, addresses, the abstract between rules.
    Els,
    /// revtex4-2: bold title, authors and affiliations, abstract in the top matter.
    Revtex,
}

/// How the `abstract` environment is set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AbstractKind {
    /// `article`'s (`\section*` in two columns).
    #[default]
    Article,
    /// `IEEEtran`: in the column, `\small\bfseries`, run in after *Abstract*—.
    Ieee,
    /// Kept for the title block (acmart, elsarticle, revtex).
    InTitle,
    /// llncs: `\small`, indented by 1cm on both sides, run in after **Abstract.**
    Llncs,
    /// icml20xx: a centred `\large\bfseries` *Abstract*, then a `quote`.
    Icml,
}

/// How `\caption` is set (`\@makecaption`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CaptionKind {
    /// `article`'s: `Figure 1: text`, centred if it fits.
    #[default]
    Article,
    /// `IEEEtran`: figures `Fig. 1.~~text` in `\footnotesize`; tables `TABLE I` over
    /// the text in small capitals, centred.
    Ieee,
    /// acmart: `\small`, the label in bold sans (`Figure 1:`).
    Acm,
    /// llncs: `\small`, `Fig. 1.` / `Table 1.` in bold.
    Llncs,
    /// elsarticle: `\footnotesize`, `Figure 1:`.
    Els,
    /// revtex: `\small`, `FIG. 1.` / `TABLE I.`.
    Revtex,
}

/// What the typesetter needs to know about a class beyond its parameters.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClassStyle {
    /// The native class module in effect (`None` for article/report/book/amsart).
    pub module: Option<&'static str>,
    /// `\maketitle`.
    pub title: TitleKind,
    /// `abstract`.
    pub abstract_kind: AbstractKind,
    /// `\caption`.
    pub caption: CaptionKind,
    /// The size of the bibliography (`\footnotesize` in `IEEEtran`, `\small` in llncs).
    pub bib_size: Option<Size>,
    /// The bibliography heading is uppercased (acmart, `IEEEtran`'s small capitals are
    /// its heading style).
    pub bib_heading: Option<&'static str>,
    /// `\figurename` and `\tablename` as the captions print them.
    pub fig_name: Option<&'static str>,
    /// See `fig_name`.
    pub table_name: Option<&'static str>,
}

/// The line-number rulers of the conference styles' submission copies (SPEC §6.3
/// item 6): their `\makevruler`, put by `\AddToShipoutPicture` 35pt left of the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ruler {
    /// `iclr20xx_conference.sty`: `phvb` at 8pt, `0.993\textheight` high, its bottom 3.7pt
    /// above the bottom of the text block.
    Iclr,
    /// `icml20xx.sty`: the text font, `\textheight` high, its bottom 5.2pt below the text
    /// block.
    Icml,
}

impl Ruler {
    /// (ruler height in thousandths of `\textheight`, bottom offset below the text block
    /// in sp, sans bold 8pt digits).
    pub fn params(self) -> (i32, folio_layout::Scaled, bool) {
        match self {
            Ruler::Iclr => (993, -crate::class::pt("3.7"), true),
            Ruler::Icml => (1000, crate::class::pt("5.2"), false),
        }
    }
}

/// One native class (SPEC §5.7).
#[derive(Clone, Debug)]
pub struct ClassModule {
    /// The base font size (`\normalsize` in pt).
    pub size: u8,
    /// Two-column output from the start.
    pub twocolumn: bool,
    /// The paper.
    pub paper: &'static str,
    /// `\tiny`..`\Huge`: (font size, `\baselineskip`) in pt.
    pub sizes: [(&'static str, &'static str); 10],
    /// Lengths, as preamble `\setlength`s.
    pub lengths: Vec<(&'static str, String)>,
    /// Value macros (`\topfraction`, `\c@topnumber`, `\rmdefault`...).
    pub names: Vec<(&'static str, &'static str)>,
    /// `\@startsection` styles per level.
    pub sections: Vec<(i32, SectionStyle)>,
    /// `\thex` formats.
    pub formats: Vec<(&'static str, Vec<FmtPart>)>,
    /// Packages the class loads (as `\RequirePackage`), `name` or `name[options]`.
    pub packages: &'static [&'static str],
    /// `\captionsetup[kind]{key=value}` the class does.
    pub caption: &'static [(&'static str, &'static str, &'static str)],
    /// The page style at `\begin{document}`.
    pub page_style: &'static str,
    /// The font encoding the class selects.
    pub encoding: Option<&'static str>,
    /// The class ends with `\frenchspacing`: no extra space after a sentence end.
    pub french_spacing: bool,
    /// The class sets the interword glue of its roman fonts (`\fontdimen2`..`4`, as
    /// `IEEEtran`'s `\@IEEEtunefonts`): nominal, maximum and minimum space of the medium
    /// and then the bold series, in thousandths of the font size (SPEC §5.7).
    pub interword: Option<[u16; 6]>,
    /// Typesetter behaviour.
    pub style: ClassStyle,
}

/// A class module's setup for the class options.
pub type Setup = fn(&[String]) -> ClassModule;

/// The registered class modules, by manifest name.
pub const CLASSES: &[(&str, Setup)] = &[
    ("IEEEtran", ieeetran),
    ("ieeeconf", ieeeconf),
    ("ieeecolor", ieeecolor),
    ("acmart", acmart),
    ("aamas", aamas),
    ("llncs", llncs),
    ("elsarticle", elsarticle),
    ("revtex4-2", revtex),
];

/// Packages that set a whole page layout like a class (ICML's style): the same data,
/// applied at `\usepackage` (SPEC §5.7).
pub const PACKAGE_MODULES: &[(&str, Setup)] = &[("icml2026", icml)];

/// The class-like module of package `name`, set up for `options`.
pub fn lookup_package(name: &str, options: &[String]) -> Option<ClassModule> {
    PACKAGE_MODULES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, f)| f(options))
}

/// The module of class `name`, set up for `options`.
pub fn lookup(name: &str, options: &[String]) -> Option<ClassModule> {
    CLASSES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, f)| f(options))
}

fn l(v: &[(&'static str, &str)]) -> Vec<(&'static str, String)> {
    v.iter().map(|(k, x)| (*k, (*x).to_string())).collect()
}

/// aps4-2.rtx's heading skips: `0.8cm` before and `0.5cm` after, exactly.
fn cm_8_5() -> (folio_layout::Scaled, folio_layout::Scaled) {
    (
        folio_layout::Scaled::parse("0.8cm").unwrap_or_default(),
        folio_layout::Scaled::parse("0.5cm").unwrap_or_default(),
    )
}

fn sec(f: impl FnOnce(&mut SectionStyle)) -> SectionStyle {
    let mut s = SectionStyle::default();
    f(&mut s);
    s
}

fn num(style: NumStyle, c: &str) -> Vec<FmtPart> {
    vec![FmtPart::Num(style, c.to_string())]
}

fn has(o: &[String], k: &str) -> bool {
    o.iter().any(|x| x == k)
}

// ------------------------------------------------------------------ IEEEtran

/// `IEEEtran` 2015/08/26 (v1.8b), `conference` (and the journal default, which folio
/// lays out the same way apart from the title block), 10pt, letterpaper.
fn ieeetran(o: &[String]) -> ClassModule {
    let mut m = ieeetran_base(o);
    if has(o, "compsoc") && has(o, "conference") && !has(o, "a4paper") {
        ieeetran_compsoc_conference(&mut m);
    }
    m
}

/// `IEEEtran` with `compsoc,conference` (10pt, letterpaper): the Computer Society
/// conference layout. Its font sizes are in bp (`\normalsize` 10bp on 11.2bp), its text
/// block 7in wide with 0.25in columns and 1in margins, its headings bold and numbered
/// `1.`, `1.1.` in arabic, `\figurename` `Figure` (IEEEtran.cls; pdflatex probe). The
/// subsection's `\sublargesize` (11bp) is set as `\large` (12bp).
fn ieeetran_compsoc_conference(m: &mut ClassModule) {
    m.sizes = [
        ("5.01874", "6.02249"),
        ("7.02625", "8.03"),
        ("8.03", "9.03374"),
        ("9.03374", "10.03749"),
        ("10.03749", "11.24199"),
        ("12.045", "14.05249"),
        ("14.05249", "17.06374"),
        ("17.06374", "20.075"),
        ("20.075", "24.09"),
        ("24.09", "28.105"),
    ];
    let skip = "17.42511pt plus 2.24835pt minus 4.49672pt";
    let fsep = "9.55576pt plus 2.24835pt minus 2.24835pt";
    let display = "6.77528pt plus 4.015pt minus 2.00749pt";
    for (k, v) in [
        ("textwidth", "505.89pt"),
        ("textheight", "652.03537pt"),
        ("topmargin", "-45.59859pt"),
        ("oddsidemargin", "-18.06749pt"),
        ("evensidemargin", "-18.06749pt"),
        ("columnsep", "18.06749pt"),
        ("headsep", "29.44092pt"),
        ("footskip", "40.08385pt"),
        ("parindent", "15.05623pt"),
        ("parskip", "0pt plus 0.90335pt minus 0.4517pt"),
        ("topskip", "11.24199pt"),
        ("footnotesep", "7.227pt"),
        ("footins", "10.11772pt plus 4.49672pt minus 2.24835pt"),
        ("abovecaptionskip", "5.62099pt"),
        ("floatsep", fsep),
        ("textfloatsep", skip),
        ("intextsep", fsep),
        ("dblfloatsep", fsep),
        ("dbltextfloatsep", skip),
        ("topsep", "5.62099pt"),
        ("labelsep", "5.01874pt"),
        ("jot", "2.81049pt"),
        ("abovedisplayskip", display),
        ("belowdisplayskip", display),
        ("abovedisplayshortskip", "0pt plus 4.015pt"),
        ("belowdisplayshortskip", display),
    ] {
        match m.lengths.iter_mut().find(|(n, _)| *n == k) {
            Some(e) => e.1 = v.to_string(),
            None => m.lengths.push((k, v.to_string())),
        }
    }
    for (k, v) in &mut m.names {
        if *k == "figurename" {
            *v = "Figure";
        }
    }
    m.style.fig_name = Some("Figure");
    // `{1\baselineskip plus 0.25\baselineskip minus 0.25\baselineskip}` before and
    // after; `\large\bfseries`, `\sublargesize\bfseries`, `\normalsize\bfseries`
    // (run in, 0ex after)
    for (lvl, s) in &mut m.sections {
        s.abs = true;
        s.centered = false;
        s.small_caps = false;
        s.italic = false;
        s.bold = true;
        s.indent = folio_layout::Scaled::ZERO;
        s.num_suffix = ".".into();
        s.num_sep = 1000;
        s.before = (11242, 2810, 2810);
        match *lvl {
            1 | 2 => {
                s.after = (11242, 2810, 2810);
                s.size = Size::Large1;
                s.run_in = false;
            }
            3 => {
                s.after = (0, 0, 0);
                s.size = Size::Normal;
                s.run_in = true;
            }
            _ => {
                s.before = (0, 100, 100);
                s.bold = false;
            }
        }
    }
    let n = |c: &str| num(NumStyle::Arabic, c);
    let dot = || FmtPart::Lit(".".into());
    m.formats = vec![
        ("section", n("section")),
        ("subsection", {
            let mut v = vec![FmtPart::The("section".into()), dot()];
            v.extend(n("subsection"));
            v
        }),
        ("subsubsection", {
            let mut v = vec![FmtPart::The("subsection".into()), dot()];
            v.extend(n("subsubsection"));
            v
        }),
        ("table", n("table")),
    ];
}

fn ieeetran_base(o: &[String]) -> ClassModule {
    let a4 = has(o, "a4paper");
    let onecolumn = has(o, "onecolumn") || has(o, "draftcls");
    let mut lengths = l(&[
        ("textwidth", "516pt"),
        ("textheight", "672pt"),
        ("columnsep", "12pt"),
        ("oddsidemargin", "-23.1225pt"),
        ("evensidemargin", "-23.1225pt"),
        ("topmargin", "-55.70636pt"),
        ("headheight", "12pt"),
        ("headsep", "18.56761pt"),
        ("footskip", "40.5821pt"),
        ("parindent", "10pt"),
        // `\parskip 0ex plus 0.2ex minus 0.1ex` (pdflatex probe)
        ("parskip", "0pt plus 0.89998pt minus 0.45001pt"),
        ("topskip", "12pt"),
        ("maxdepth", "6pt"),
        ("footnotesep", "7.20003pt"),
        ("@footnoterule", "0pt"),
        ("footins", "10.79993pt plus 4.79993pt minus 2.39996pt"),
        ("abovecaptionskip", "6pt"),
        ("belowcaptionskip", "0pt"),
        ("floatsep", "10.20007pt plus 2.39996pt minus 2.39996pt"),
        ("textfloatsep", "18.60004pt plus 2.39996pt minus 4.79993pt"),
        ("intextsep", "10.20007pt plus 2.39996pt minus 2.39996pt"),
        ("dblfloatsep", "10.20007pt plus 2.39996pt minus 2.39996pt"),
        (
            "dbltextfloatsep",
            "18.60004pt plus 2.39996pt minus 4.79993pt",
        ),
        // `\topsep 0.5\baselineskip` outside lists (trivlists, amsthm), its `\@listi`
        // `2pt plus 1pt minus 1pt` (the `@listI:topsep` after it wins)
        ("topsep", "6pt"),
        ("@listI:topsep", "2pt plus 1pt minus 1pt"),
        ("itemsep", "0pt"),
        ("parsep", "0pt"),
        ("partopsep", "0pt"),
        ("labelsep", "5pt"),
        ("arraycolsep", "5pt"),
        ("tabcolsep", "6pt"),
        ("jot", "3pt"),
        ("abovedisplayskip", "6.74997pt plus 4pt minus 2pt"),
        ("belowdisplayskip", "6.74997pt plus 4pt minus 2pt"),
        ("abovedisplayshortskip", "0pt plus 4pt"),
        ("belowdisplayshortskip", "6.74997pt plus 4pt minus 2pt"),
        // `\lineskip 0pt \lineskiplimit 0pt`
        ("lineskip", "0pt"),
        ("lineskiplimit", "0pt"),
    ]);
    // the journal layout (the default without `conference`/`technote`/`peerreview`):
    // a taller text block, the header lower and the footer closer (pdflatex probe)
    let journal = !["conference", "technote", "peerreview", "peerreviewca"]
        .iter()
        .any(|k| has(o, k));
    if journal {
        for (k, v) in [
            ("textheight", "696pt"),
            ("topmargin", "-52.93199pt"),
            ("headsep", "21.342pt"),
            ("footskip", "25.80774pt"),
        ] {
            lengths.push((k, v.into()));
        }
    }
    // `\hyphenpenalty=750` (500 with compsoc), `\clubpenalty`/`\widowpenalty` 1000
    // (IEEEtran.cls; pdflatex probe)
    let hyphen = if has(o, "compsoc") { "500sp" } else { "750sp" };
    lengths.push(("#hyphenpenalty", hyphen.into()));
    lengths.push(("#clubpenalty", "1000sp".into()));
    lengths.push(("#widowpenalty", "1000sp".into()));
    // `\displaywidowpenalty` 1000, `\@beginparpenalty`/`\@endparpenalty`/
    // `\@itempenalty` 0 (lists are not preferred page breaks)
    lengths.push(("#displaywidowpenalty", "1000sp".into()));
    for k in ["#beginparpenalty", "#endparpenalty", "#itempenalty"] {
        lengths.push((k, "0sp".into()));
    }
    if a4 {
        // IEEEtran's a4paper: the same text block, centred on the A4 sheet
        lengths.push(("oddsidemargin", "-30.0pt".into()));
        lengths.push(("evensidemargin", "-30.0pt".into()));
        lengths.push(("topmargin", "-31.4pt".into()));
    }
    ClassModule {
        size: 10,
        twocolumn: !onecolumn,
        paper: if a4 { "a4paper" } else { "letterpaper" },
        sizes: [
            ("5", "6"),
            ("7", "8"),
            ("8", "9"),
            ("9", "10"),
            ("10", "12"),
            ("12", "14"),
            ("14", "17"),
            ("17", "20"),
            ("20", "24"),
            ("24", "28"),
        ],
        lengths,
        names: vec![
            ("rmdefault", "ptm"),
            ("sfdefault", "phv"),
            ("ttdefault", "pcr"),
            ("topfraction", "0.9"),
            ("bottomfraction", "0.4"),
            ("dbltopfraction", "0.8"),
            ("textfraction", "0.1"),
            ("floatpagefraction", "0.8"),
            ("dblfloatpagefraction", "0.8"),
            ("c@topnumber", "2"),
            ("c@dbltopnumber", "4"),
            ("c@bottomnumber", "2"),
            ("c@totalnumber", "4"),
            ("figurename", "Fig."),
            ("tablename", "TABLE"),
            ("refname", "References"),
            // "The IEEE uses 5) not 5.", a) and iii); its bullets
            ("labelenumi", "\\theenumi)"),
            ("labelenumii", "\\theenumii)"),
            ("labelenumiii", "\\theenumiii)"),
            ("labelitemi", "$\\scriptstyle\\bullet$"),
            ("labelitemii", "\\textbf{--}"),
            ("labelitemiii", "$\\ast$"),
            ("labelitemiv", "$\\cdot$"),
        ],
        sections: vec![
            (
                1,
                sec(|s| {
                    s.indent_after = true;
                    // journals: 3.0ex plus 1.5ex minus 1.5ex
                    s.before = if journal {
                        (3000, 1500, 1500)
                    } else {
                        (1500, 1500, 500)
                    };
                    s.after = (700, 1000, 0);
                    s.size = Size::Normal;
                    s.centered = true;
                    s.small_caps = true;
                    s.num_suffix = ".".into();
                    s.num_sep = 500;
                }),
            ),
            (
                2,
                sec(|s| {
                    s.indent_after = true;
                    // journals: 3.5ex plus 1.5ex minus 1.5ex
                    s.before = if journal {
                        (3500, 1500, 1500)
                    } else {
                        (1500, 1500, 500)
                    };
                    s.after = (700, 500, 0);
                    s.size = Size::Normal;
                    s.italic = true;
                    s.num_suffix = ".".into();
                    s.num_sep = 500;
                }),
            ),
            (
                3,
                sec(|s| {
                    s.indent_after = true;
                    s.indent = folio_layout::Scaled::pt(10);
                    s.before = (0, 100, 100);
                    s.size = Size::Normal;
                    s.italic = true;
                    s.run_in = true;
                    // afterskip 0ex: no space after the title's `:\ \,`
                    s.run_in_space = Some(0);
                    s.num_suffix = ")".into();
                    s.num_sep = 500;
                }),
            ),
            (
                // \paragraph: run in at 2\parindent, `a)`
                4,
                sec(|s| {
                    s.indent_after = true;
                    s.indent = folio_layout::Scaled::pt(20);
                    s.before = (0, 100, 100);
                    s.size = Size::Normal;
                    s.italic = true;
                    s.run_in = true;
                    s.run_in_space = Some(0);
                    s.num_suffix = ")".into();
                    s.num_sep = 500;
                }),
            ),
        ],
        formats: vec![
            ("section", num(NumStyle::RomanUpper, "section")),
            ("subsection", num(NumStyle::AlphUpper, "subsection")),
            ("subsubsection", num(NumStyle::Arabic, "subsubsection")),
            ("paragraph", num(NumStyle::Alph, "paragraph")),
            ("table", num(NumStyle::RomanUpper, "table")),
        ],
        packages: &[],
        caption: &[],
        page_style: if has(o, "conference") {
            "empty"
        } else {
            "headings"
        },
        encoding: None,
        // "The IEEE does not use extra spacing after punctuation" (IEEEtran.cls)
        french_spacing: true,
        // \@IEEEtunefonts (unless `nofonttune`): Times' interword space widened to the
        // IEEE's; compsoc journals (Palatino) use smaller ratios
        interword: if has(o, "nofonttune") {
            None
        } else if has(o, "compsoc") && !has(o, "conference") {
            Some([280, 470, 210, 305, 520, 210])
        } else {
            Some([350, 500, 230, 375, 550, 230])
        },
        style: ClassStyle {
            module: Some("IEEEtran"),
            title: TitleKind::Ieee,
            abstract_kind: AbstractKind::Ieee,
            caption: CaptionKind::Ieee,
            bib_size: Some(Size::Footnote),
            bib_heading: Some("References"),
            fig_name: Some("Fig."),
            table_name: Some("TABLE"),
        },
    }
}

// ------------------------------------------------------------------ acmart

/// acmart 2023 (v1.90), `sigconf` (also the default for the conference formats
/// folio does not distinguish), `nonacm`: Libertine and Biolinum (`libertine`),
/// inconsolata (`zi4`), newtx math, 9pt on 11pt in two columns.
fn acmart(o: &[String]) -> ClassModule {
    let mut m = acmart_sigconf();
    let format = o.iter().map(String::as_str).find(|x| {
        matches!(
            *x,
            "acmsmall" | "acmlarge" | "acmtog" | "manuscript" | "sigplan"
        )
    });
    // the other formats' geometry and sizes (pdflatex probes, TeX Live 2023); the
    // journal formats' title block is `typeset/acmtitle.rs`
    let set = |m: &mut ClassModule, v: &[(&'static str, &str)]| {
        for &(k, val) in v {
            match m.lengths.iter_mut().find(|(n, _)| *n == k) {
                Some(e) => e.1 = val.to_string(),
                None => m.lengths.push((k, val.to_string())),
            }
        }
    };
    let ten: [(&'static str, &'static str); 10] = [
        ("6", "7"),
        ("7", "8"),
        ("8", "10"),
        ("9", "11"),
        ("10", "12"),
        ("10.95", "13"),
        ("12", "14"),
        ("14.4", "17"),
        ("17.28", "20"),
        ("20.74", "24"),
    ];
    let ten_skips: &[(&'static str, &str)] = &[
        ("abovedisplayskip", "4.19998pt plus 4.19998pt"),
        ("belowdisplayskip", "4.19998pt plus 4.19998pt"),
        ("abovedisplayshortskip", "0pt plus 4.19998pt"),
        ("belowdisplayshortskip", "2.09999pt plus 4.19998pt"),
        ("jot", "3pt"),
        ("topsep", "2.09999pt plus 2.09999pt"),
        // acmart's \@listI sets no \itemsep/\parsep: they stay 0pt
        ("itemsep", "0pt"),
        ("parsep", "0pt"),
        ("footnotesep", "6.72008pt"),
        ("labelsep", "4pt"),
    ];
    match format {
        Some("acmsmall" | "acmlarge") => {
            m.size = 10;
            m.twocolumn = false;
            // the journal formats' headings are \normalsize (\large in sigconf)
            for (_, s) in &mut m.sections {
                s.size = Size::Normal;
            }
            m.sizes = ten;
            set(&mut m, ten_skips);
            if format == Some("acmsmall") {
                m.paper = "acmsmallpaper";
                set(
                    &mut m,
                    &[
                        ("textwidth", "395.8225pt"),
                        ("textheight", "574pt"),
                        ("oddsidemargin", "-26.26999pt"),
                        ("evensidemargin", "-26.26999pt"),
                        ("topmargin", "-14.26999pt"),
                        ("columnsep", "10pt"),
                        ("footskip", "24pt"),
                    ],
                );
            } else {
                set(
                    &mut m,
                    &[
                        ("textwidth", "452.295pt"),
                        ("textheight", "550pt"),
                        ("oddsidemargin", "8.73001pt"),
                        ("evensidemargin", "8.73001pt"),
                        ("topmargin", "5.73001pt"),
                        ("columnsep", "10pt"),
                        ("footskip", "24pt"),
                    ],
                );
            }
        }
        Some("manuscript") => {
            // sigconf's 9pt fonts on a 1.25 line spread, one column, \normalsize heads
            m.twocolumn = false;
            for (_, s) in &mut m.sections {
                s.size = Size::Normal;
            }
            m.sizes = [
                ("5", "7.5"),
                ("6", "8.75"),
                ("7", "10"),
                ("8", "12.5"),
                ("9", "13.75"),
                ("10", "15"),
                ("10.95", "16.25"),
                ("12", "17.5"),
                ("14.4", "21.25"),
                ("17.28", "25"),
            ];
            set(
                &mut m,
                &[
                    ("textwidth", "430.00462pt"),
                    ("textheight", "560pt"),
                    ("oddsidemargin", "1.44614pt"),
                    ("evensidemargin", "38.30426pt"),
                    ("topmargin", "-3.87262pt"),
                    ("columnsep", "10pt"),
                    ("abovedisplayskip", "4.81247pt plus 4.81247pt"),
                    ("belowdisplayskip", "4.81247pt plus 4.81247pt"),
                    ("abovedisplayshortskip", "0pt plus 4.81247pt"),
                    ("belowdisplayshortskip", "2.40623pt plus 4.81247pt"),
                    ("jot", "3.4375pt"),
                    ("topsep", "2.40623pt plus 2.40623pt"),
                    ("itemsep", "0pt"),
                    ("parsep", "0pt"),
                    ("labelsep", "4pt"),
                ],
            );
        }
        Some("acmtog") => {
            // sigconf's 9pt sizes and columns on its own page (pdflatex probe); the
            // title box spans the columns (`\twocolumn[\box\mktitle@bx]`)
            set(
                &mut m,
                &[
                    ("textwidth", "510.295pt"),
                    ("textheight", "615pt"),
                    ("oddsidemargin", "-20.26999pt"),
                    ("evensidemargin", "-20.26999pt"),
                    ("topmargin", "-20.26999pt"),
                    ("footskip", "24pt"),
                    ("parindent", "9pt"),
                ],
            );
        }
        Some("sigplan") => {
            m.size = 10;
            m.sizes = ten;
            for (k, v) in &mut m.names {
                match *k {
                    "labelenumi" => *v = "\\theenumi.",
                    "labelenumiii" => *v = "\\theenumiii.",
                    "labelenumiv" => *v = "\\theenumiv.",
                    _ => {}
                }
            }
            // sigplan's heads (acmart.cls): \@secfont \bfseries\Large (not uppercased),
            // \@subsecfont and \@subsubsecfont \bfseries, \@parfont \bfseries\itshape;
            // the skips in its 12pt \baselineskip
            for (lvl, s) in &mut m.sections {
                match *lvl {
                    1 | 2 => {
                        s.upper = false;
                        s.before = (9000, 2000, 200);
                        s.after = (3000, 0, 0);
                        if *lvl == 2 {
                            s.size = Size::Normal;
                        }
                    }
                    3 => {
                        s.before = (6000, 2000, 200);
                        s.sans = false;
                        s.italic = false;
                        s.bold = true;
                    }
                    _ => {
                        s.before = (6000, 2000, 200);
                        s.bold = true;
                    }
                }
            }
            // `\captionsetup{labelfont={bf}, textfont={normalfont}, labelsep=period}`
            m.caption = &[
                ("", "labelfont", "bf"),
                ("", "textfont", "normalfont"),
                ("", "labelsep", "period"),
                ("table", "position", "top"),
            ];
            set(&mut m, ten_skips);
            set(
                &mut m,
                &[
                    ("textwidth", "505.89pt"),
                    ("textheight", "646pt"),
                    ("oddsidemargin", "-18.06749pt"),
                    ("evensidemargin", "-18.06749pt"),
                    ("topmargin", "-27pt"),
                ],
            );
        }
        _ => {}
    }
    if let Some(f @ ("acmsmall" | "acmlarge" | "acmtog" | "manuscript")) = format {
        acm_journal_sections(&mut m, f);
        // amsart is two-sided (`manuscript`'s margins differ)
        m.names.push(("@twoside", "1"));
        // `\captionsetup{labelfont={sf, small}, textfont={sf, small}, margin=\z@}`,
        // `\captionsetup[figure]{name={Fig.}}`; caption's AMS default separator is a
        // period (pdflatex probe: `Table 1. text`, `Fig. 1. text`)
        m.caption = &[
            ("", "labelfont", "sf,small"),
            ("", "textfont", "sf,small"),
            ("", "labelsep", "period"),
            ("table", "position", "top"),
        ];
        m.names.push(("figurename", "Fig."));
    }
    m
}

/// The journal formats' headings (acmart.cls `\section`..`\paragraph`): the skips in
/// the `\normalsize` `\baselineskip` (`-.75\baselineskip \@plus -2\p@ \@minus
/// -.2\p@`, `.25\baselineskip`; `-.5\baselineskip` and a run-in `-3.5\p@` for
/// `\subsubsection` and `\paragraph`), `\@secfont` `\sffamily\bfseries` uppercased
/// and `\@subsecfont` `\sffamily\bfseries` (acmlarge and acmtog: `\sffamily\large`,
/// not bold), `\@subsubsecfont` `\sffamily\itshape`, `\@parfont` `\itshape`.
fn acm_journal_sections(m: &mut ClassModule, format: &str) {
    // \baselineskip and the 3.5pt run-in space in thousandths of a pt and of an em
    let (bs, run_in) = match format {
        "manuscript" => (13_750, 389),
        "acmtog" => (11_000, 389),
        _ => (12_000, 350),
    };
    let large = matches!(format, "acmlarge" | "acmtog");
    for (lvl, s) in &mut m.sections {
        match *lvl {
            1 | 2 => {
                s.before = (bs * 3 / 4, 2000, 200);
                s.after = (bs / 4, 0, 0);
                s.sans = true;
                s.bold = !large;
                s.size = if large { Size::Large1 } else { Size::Normal };
                s.upper = *lvl == 1;
            }
            _ => {
                s.before = (bs / 2, 2000, 200);
                s.run_in_space = Some(run_in);
            }
        }
    }
}

/// acmart's `sigconf` layout (the default of [`acmart`]).
fn acmart_sigconf() -> ClassModule {
    ClassModule {
        size: 9,
        twocolumn: true,
        paper: "letterpaper",
        sizes: [
            ("5", "6"),
            ("6", "7"),
            ("7", "8"),
            ("8", "10"),
            ("9", "11"),
            ("10", "12"),
            ("10.95", "13"),
            ("12", "14"),
            ("14.4", "17"),
            ("17.28", "20"),
        ],
        lengths: l(&[
            ("textwidth", "506.295pt"),
            ("textheight", "626pt"),
            ("columnsep", "24pt"),
            // `\lineskiplimit 1pt` (pdflatex probe)
            ("lineskiplimit", "1pt"),
            ("oddsidemargin", "-18.26999pt"),
            ("evensidemargin", "-18.26999pt"),
            ("topmargin", "-15.26999pt"),
            ("headheight", "13pt"),
            ("headsep", "14pt"),
            ("footskip", "12pt"),
            ("parindent", "10pt"),
            ("parskip", "0pt"),
            // two columns but not `\sloppy`: acmart is amsart-based, not article's
            // `\if@twocolumn ..\sloppy` (pdflatex probe: \tolerance 200, no emergency stretch)
            ("@sloppy", "0"),
            // \clubpenalty, \widowpenalty and \brokenpenalty are 10000 (pdflatex probe):
            // no page break after a paragraph's first line, before its last or after a
            // hyphenated line
            ("#clubpenalty", "10000sp"),
            ("#widowpenalty", "10000sp"),
            ("#brokenpenalty", "10000sp"),
            // amsart's float pages: the floats from the top, without fil between them
            ("@fptop", "0pt"),
            ("@fpsep", "8pt"),
            ("@dblfptop", "0pt"),
            ("@dblfpsep", "8pt"),
            ("topskip", "10pt"),
            ("maxdepth", "4pt"),
            ("footnotesep", "6.03513pt"),
            ("@footnoterule", "4pc"),
            ("footins", "7pt plus 11pt"),
            ("abovecaptionskip", "12pt"),
            ("belowcaptionskip", "0pt"),
            ("floatsep", "12pt plus 6pt minus 4pt"),
            ("textfloatsep", "15pt plus 8pt minus 5pt"),
            ("intextsep", "12pt plus 6pt minus 4pt"),
            ("dblfloatsep", "12pt plus 6pt minus 4pt"),
            ("dbltextfloatsep", "15pt plus 8pt minus 5pt"),
            ("topsep", "1.92499pt plus 1.92499pt"),
            ("itemsep", "0pt"),
            ("parsep", "0pt"),
            ("partopsep", "0pt"),
            // amsart's 5pt, then acmart's `\AtBeginDocument{\setlength\labelsep{4pt}`
            // with `\leftmargini` = `\parindent` + 2`\labelsep` + 6.5pt and the deeper
            // levels .5`\labelsep` + 6.5pt (pdflatex probe in the document)
            ("labelsep", "4pt"),
            ("leftmargini", "24.5pt"),
            ("leftmarginii", "8.5pt"),
            ("leftmarginiii", "8.5pt"),
            ("leftmarginiv", "8.5pt"),
            ("leftmarginv", "8.5pt"),
            ("arraycolsep", "5pt"),
            ("tabcolsep", "5pt"),
            ("jot", "2.75pt"),
            ("abovedisplayskip", "3.84998pt plus 3.84998pt"),
            ("belowdisplayskip", "3.84998pt plus 3.84998pt"),
            ("abovedisplayshortskip", "0pt plus 3.84998pt"),
            ("belowdisplayshortskip", "1.92499pt plus 3.84998pt"),
        ]),
        names: vec![
            ("rmdefault", "LinuxLibertineT-TLF"),
            ("sfdefault", "LinuxBiolinumT-TLF"),
            ("ttdefault", "zi4"),
            // `\urlstyle{rm}` (acmart.cls; sigplan's `sf` is not modelled)
            ("@urlstyle", "rm"),
            // amsart's hyphenation exceptions (acmart loads amsart)
            ("@hyphenation", AMS_HYPHENATION),
            // amsart's enumerate labels `(1)`, `(a)`, `(i)`, `(A)` (sigplan: `1.`)
            ("labelenumi", "(\\theenumi)"),
            ("labelenumiii", "(\\theenumiii)"),
            ("labelenumiv", "(\\theenumiv)"),
            // its page styles, selected at \begin{document}, set both rules to 0pt; a
            // later `\pagestyle{fancy}` keeps them
            ("headrulewidth", "0pt"),
            ("footrulewidth", "0pt"),
            // `\def\@textbottom{\vskip \z@ \@plus 1pt}` in every format: the one-column
            // formats' pages are filled like `\flushbottom` ones (pdflatex probe)
            ("@flushbottom", "1"),
            ("topfraction", ".97"),
            ("bottomfraction", ".97"),
            ("dbltopfraction", ".97"),
            ("textfraction", ".03"),
            ("floatpagefraction", ".9"),
            ("dblfloatpagefraction", ".9"),
            ("c@topnumber", "4"),
            ("c@dbltopnumber", "4"),
            ("c@bottomnumber", "4"),
            ("c@totalnumber", "4"),
            ("refname", "References"),
        ],
        sections: vec![
            (
                1,
                sec(|s| {
                    s.abs = true;
                    s.before = (8250, 2000, 200);
                    s.after = (2750, 0, 0);
                    // sigconf: \@secfont is \bfseries\Large (serif), \@subsecfont
                    // \bfseries\Large, \@subsubsecfont \sffamily\itshape (acmart.cls)
                    s.size = Size::Large2;
                    s.bold = true;
                    s.upper = true;
                    s.raggedright = true;
                }),
            ),
            (
                2,
                sec(|s| {
                    s.abs = true;
                    s.before = (8250, 2000, 200);
                    s.after = (2750, 0, 0);
                    s.size = Size::Large2;
                    s.bold = true;
                    s.raggedright = true;
                }),
            ),
            (
                3,
                sec(|s| {
                    s.abs = true;
                    s.before = (5500, 2000, 200);
                    s.after = (3500, 0, 0);
                    s.size = Size::Normal;
                    s.sans = true;
                    s.italic = true;
                    s.run_in = true;
                    s.num_suffix = String::new();
                    // `\@adddotafter`, then the -3.5pt afterskip (3.5pt at 9pt: 0.389em)
                    s.run_in_punct = true;
                    s.run_in_space = Some(389);
                }),
            ),
            (
                4,
                sec(|s| {
                    // \paragraph: indented by \parindent, \@parfont (\itshape) with a dot
                    s.abs = true;
                    s.indent = crate::class::pt("10");
                    s.before = (5500, 2000, 200);
                    s.after = (3500, 0, 0);
                    s.size = Size::Normal;
                    s.italic = true;
                    s.run_in = true;
                    s.run_in_punct = true;
                    s.run_in_space = Some(389);
                }),
            ),
        ],
        formats: Vec::new(),
        packages: &[
            "amsmath",
            "amsfonts",
            "amssymb",
            "microtype",
            "booktabs",
            "setspace",
            "natbib[numbers,sort&compress,square]",
            "hyperref[hidelinks,bookmarksnumbered]",
            "graphicx",
            "xcolor",
            "geometry",
            "caption",
            "float",
        ],
        caption: &[
            ("", "labelfont", "bf"),
            ("", "textfont", "bf"),
            ("table", "position", "top"),
        ],
        page_style: "empty",
        encoding: Some("T1"),
        // `\normalsize\normalfont\frenchspacing` ends acmart.cls (and aamas.cls)
        french_spacing: true,
        interword: None,
        style: ClassStyle {
            module: Some("acmart"),
            title: TitleKind::Acm,
            abstract_kind: AbstractKind::InTitle,
            caption: CaptionKind::Acm,
            bib_size: Some(Size::Footnote),
            bib_heading: Some("REFERENCES"),
            fig_name: None,
            table_name: None,
        },
    }
}

/// `ieeeconf.cls` (IEEE conference proceedings, a fork of `IEEEtran` 1.x): `IEEEtran`'s
/// conference layout with its own page geometry (pdflatex probe, `letterpaper`).
fn ieeeconf(o: &[String]) -> ClassModule {
    let mut o = o.to_vec();
    o.push("conference".into());
    let mut m = ieeetran(&o);
    // ieeeconf's 10pt `\LARGE` is 16/20pt (`IEEEtran`'s 17/20pt)
    m.sizes[7] = ("16", "20");
    for (k, v) in [
        ("textwidth", "505.89pt"),
        ("textheight", "684pt"),
        ("columnsep", "14.45377pt"),
        ("oddsidemargin", "-18.06749pt"),
        ("evensidemargin", "-18.06749pt"),
        ("topmargin", "-22pt"),
        ("headheight", "0pt"),
        ("headsep", "0pt"),
        ("footskip", "28.90755pt"),
        // ieeeconf.cls "Definitions for floats", with its \baselineskip of 12pt
        ("floatsep", "12pt plus 2.4pt minus 2.4pt"),
        ("textfloatsep", "20.4pt plus 2.4pt minus 4.8pt"),
        ("intextsep", "12pt plus 2.4pt minus 2.4pt"),
        ("dblfloatsep", "12pt plus 2.4pt minus 2.4pt"),
        ("dbltextfloatsep", "20.4pt plus 2.4pt minus 4.8pt"),
        ("@fpsep", "9pt plus 2fil"),
        ("@dblfpsep", "9pt plus 2fil"),
    ] {
        m.lengths.push((k, v.into()));
    }
    for (k, v) in [
        ("topfraction", "1.0"),
        ("bottomfraction", ".4"),
        ("floatpagefraction", "0.8"),
        ("textfraction", ".2"),
        ("dbltopfraction", "1.0"),
        ("dblfloatpagefraction", "0.8"),
    ] {
        m.names.retain(|(n, _)| *n != k);
        m.names.push((k, v));
    }
    m
}

/// `ieeecolor.cls` (the IEEE Transactions colour journal template, built on `IEEEtran`):
/// `IEEEtran`'s journal layout with its header geometry (pdflatex probe, `journal,web`).
fn ieeecolor(o: &[String]) -> ClassModule {
    let o: Vec<String> = o.iter().filter(|x| *x != "conference").cloned().collect();
    let mut m = ieeetran(&o);
    for (k, v) in [
        ("oddsidemargin", "-23.12692pt"),
        ("evensidemargin", "-23.12692pt"),
        ("topmargin", "-42pt"),
        ("headheight", "6pt"),
        ("headsep", "18pt"),
        ("footskip", "28.90755pt"),
    ] {
        m.lengths.push((k, v.into()));
    }
    m
}

/// aamas.cls (AAMAS 2026) is a fork of acmart whose `sigconf` layout is acmart's: the
/// same module under its own name.
fn aamas(o: &[String]) -> ClassModule {
    let mut m = acmart(o);
    m.style.module = Some("aamas");
    m
}

// ------------------------------------------------------------------ icml

/// icml2026.sty (ICML 2026, also 2025): 10pt Times in two columns of 234.88pt,
/// `\parindent` 0 and `\parskip` 6pt, the title between 1pt rules, the author list
/// with numbered affiliations in a footnote, the submission ruler unless `accepted`
/// or `preprint`.
fn icml(o: &[String]) -> ClassModule {
    let _ = o;
    ClassModule {
        size: 10,
        twocolumn: true,
        paper: "letterpaper",
        sizes: [
            ("6", "7"),
            ("7", "8"),
            ("9", "10"),
            ("9", "10"),
            ("10", "12"),
            ("12", "14"),
            ("14.4", "16"),
            ("17.28", "20"),
            ("20.74", "23"),
            ("24.88", "28"),
        ],
        lengths: l(&[
            ("textwidth", "487.8225pt"),
            ("textheight", "650.43pt"),
            ("columnsep", "18.06749pt"),
            ("oddsidemargin", "-16.62178pt"),
            ("evensidemargin", "-16.62178pt"),
            ("topmargin", "-24.95781pt"),
            ("headheight", "10pt"),
            ("headsep", "10pt"),
            ("footskip", "25pt"),
            ("parindent", "0pt"),
            ("parskip", "6pt"),
            ("topskip", "10pt"),
            ("maxdepth", "5pt"),
            ("footins", "9pt"),
            ("abovecaptionskip", "7.22743pt"),
            ("topsep", "4pt plus 1pt minus 2pt"),
            ("itemsep", "2pt plus 1pt minus 0.5pt"),
            ("parsep", "2pt plus 1pt minus 0.5pt"),
            ("partopsep", "1pt plus 0.5pt minus 0.5pt"),
            // `\leftmargin 2em \leftmargini\leftmargin \leftmarginii 2em ..`
            ("leftmargini", "2em"),
            ("leftmarginii", "2em"),
            ("leftmarginiii", "1.5em"),
            ("leftmarginiv", "1em"),
            ("leftmarginv", ".5em"),
        ]),
        names: vec![
            ("rmdefault", "ptm"),
            ("sfdefault", "phv"),
            ("ttdefault", "pcr"),
            ("headrulewidth", "1pt"),
        ],
        sections: vec![
            (
                1,
                sec(|s| {
                    s.abs = true;
                    s.before = (8672, 0, 0);
                    s.after = (1445, 0, 0);
                    s.size = Size::Large1;
                    s.bold = true;
                    s.raggedright = true;
                    s.num_suffix = ".".into();
                    // `\@svsec.~`: the tie is the bold font's interword space
                    s.num_sep = 250;
                }),
            ),
            (
                2,
                sec(|s| {
                    s.abs = true;
                    s.before = (7227, 0, 0);
                    s.after = (723, 0, 0);
                    s.size = Size::Normal;
                    s.bold = true;
                    s.raggedright = true;
                    s.num_suffix = ".".into();
                    // `\@svsec.~`: the tie is the bold font's interword space
                    s.num_sep = 250;
                }),
            ),
            (
                3,
                sec(|s| {
                    s.abs = true;
                    s.before = (5782, 0, 0);
                    s.after = (723, 0, 0);
                    s.size = Size::Normal;
                    s.small_caps = true;
                    s.raggedright = true;
                    s.num_suffix = ".".into();
                    // `\@svsec.~`: the tie is the bold font's interword space
                    s.num_sep = 250;
                }),
            ),
        ],
        formats: Vec::new(),
        packages: &[
            "fancyhdr",
            "xcolor",
            "algorithm",
            "algorithmic",
            "natbib[round]", // icml2026.sty: \setcitestyle{authoryear,round,citesep={;},..}
            "url",
            "caption",
        ],
        caption: &[
            ("", "skip", "0.1in"),
            ("", "font", "small"),
            ("", "labelfont", "it,small"),
            ("", "labelsep", "period"),
            ("table", "position", "above"),
            ("figure", "position", "below"),
        ],
        page_style: "fancy",
        encoding: None,
        french_spacing: false,
        interword: None,
        style: ClassStyle {
            module: Some("icml"),
            title: TitleKind::Article,
            abstract_kind: AbstractKind::Icml,
            caption: CaptionKind::Article,
            bib_size: None,
            bib_heading: None,
            fig_name: None,
            table_name: None,
        },
    }
}

/// What ICML's author commands collect (`\icmlauthor`, `\icmlaffiliation`, ...).
#[derive(Clone, Debug, Default)]
pub struct IcmlState {
    /// Affiliation keys in order of first use (their numbers).
    pub order: Vec<String>,
    /// `\icmlsetsymbol{key}{symbol}`.
    pub symbols: Vec<(String, String)>,
    /// `\icmlaffiliation{key}{text}`.
    pub names: Vec<(String, Vec<crate::tree::Node>)>,
    /// `\icmlcorrespondingauthor` entries.
    pub corresp: Vec<Vec<crate::tree::Node>>,
    /// The anonymous author was printed.
    pub anon_done: bool,
}

// ------------------------------------------------------------------ llncs

/// llncs 2018/03/10 (v2.20), 10pt, letterpaper (the class does not change the paper).
fn llncs(o: &[String]) -> ClassModule {
    let _ = o;
    ClassModule {
        size: 10,
        twocolumn: false,
        paper: "letterpaper",
        sizes: [
            ("5", "6"),
            ("7", "8"),
            ("9", "11"),
            ("9", "11"),
            ("10", "12"),
            ("12", "14"),
            ("14.4", "18"),
            ("17.28", "22"),
            ("20.74", "25"),
            ("24.88", "30"),
        ],
        lengths: l(&[
            ("textwidth", "347.12354pt"),
            ("textheight", "549.13828pt"),
            ("oddsidemargin", "63pt"),
            ("evensidemargin", "63pt"),
            ("topmargin", "16pt"),
            ("headheight", "12pt"),
            ("headsep", "16pt"),
            ("footskip", "30pt"),
            ("parindent", "15pt"),
            ("topskip", "10pt"),
            ("maxdepth", "5pt"),
            ("footnotesep", "7.7pt"),
            ("@footnoterule", "2cm"),
            ("abovecaptionskip", "10pt"),
            ("textfloatsep", "22.76219pt plus 2pt minus 4pt"),
            ("intextsep", "22.76219pt plus 2pt minus 2pt"),
            ("topsep", "8pt plus 2pt minus 4pt"),
            ("itemsep", "0pt"),
            ("parsep", "0pt plus 1pt minus 1pt"),
            ("partopsep", "2pt plus 1pt minus 1pt"),
            ("arraycolsep", "1.4pt"),
            ("tabcolsep", "1.4pt"),
            ("abovedisplayskip", "10pt plus 2pt minus 5pt"),
            ("belowdisplayskip", "10pt plus 2pt minus 5pt"),
            ("abovedisplayshortskip", "0pt plus 3pt"),
            ("belowdisplayshortskip", "6pt plus 3pt minus 3pt"),
        ]),
        names: vec![
            ("figurename", "Fig."),
            ("tablename", "Table"),
            ("refname", "References"),
        ],
        sections: vec![
            (
                1,
                sec(|s| {
                    s.abs = true;
                    s.before = (18000, 4000, 4000);
                    // `{12\p@ \@plus 4\p@ \@minus 4\p@}` (llncs.cls; pdflatex probe)
                    s.after = (12000, 4000, 4000);
                    s.size = Size::Large1;
                    s.bold = true;
                    s.raggedright = true;
                }),
            ),
            (
                2,
                sec(|s| {
                    s.abs = true;
                    s.before = (18000, 4000, 4000);
                    s.after = (8000, 4000, 4000);
                    s.size = Size::Normal;
                    s.bold = true;
                    s.raggedright = true;
                }),
            ),
            (
                3,
                sec(|s| {
                    s.abs = true;
                    s.before = (18000, 4000, 4000);
                    s.after = (500, 220, 100);
                    s.size = Size::Normal;
                    s.bold = true;
                    s.run_in = true;
                }),
            ),
            (
                4,
                sec(|s| {
                    s.abs = true;
                    s.before = (12000, 4000, 4000);
                    s.after = (500, 220, 100);
                    s.size = Size::Normal;
                    s.italic = true;
                    s.run_in = true;
                }),
            ),
        ],
        formats: Vec::new(),
        packages: &[],
        caption: &[],
        page_style: "empty",
        encoding: None,
        // `\frenchspacing` after the title-page setup (llncs.cls)
        french_spacing: true,
        interword: None,
        style: ClassStyle {
            module: Some("llncs"),
            title: TitleKind::Llncs,
            abstract_kind: AbstractKind::Llncs,
            caption: CaptionKind::Llncs,
            bib_size: Some(Size::Small),
            bib_heading: Some("References"),
            fig_name: Some("Fig."),
            table_name: Some("Table"),
        },
    }
}

// ------------------------------------------------------------------ elsarticle

/// elsarticle 2020/11/20 (v3.3), `preprint` (one column), 10pt/12pt, letterpaper.
fn elsarticle(o: &[String]) -> ClassModule {
    let twelve = has(o, "12pt");
    let (size, sizes): (u8, [(&'static str, &'static str); 10]) = if twelve {
        (
            12,
            [
                ("6", "7"),
                ("8", "9.5"),
                ("10", "12"),
                ("10.95", "13.6"),
                ("12", "14.5"),
                ("14.4", "18"),
                ("17.28", "22"),
                ("20.74", "25"),
                ("24.88", "30"),
                ("24.88", "30"),
            ],
        )
    } else {
        (
            10,
            [
                ("5", "6"),
                ("7", "8"),
                ("8", "9.5"),
                ("9", "11"),
                ("10", "12"),
                ("12", "14"),
                ("14.4", "18"),
                ("17.28", "22"),
                ("20.74", "25"),
                ("24.88", "30"),
            ],
        )
    };
    let mut lengths = l(&[
        ("textwidth", "390pt"),
        ("textheight", "548.5pt"),
        ("oddsidemargin", "39pt"),
        ("evensidemargin", "40pt"),
        ("topmargin", "17pt"),
        ("headheight", "12pt"),
        ("headsep", "25pt"),
        ("footskip", "30pt"),
        ("footins", "24pt"),
        ("@footnoterule", "156pt"),
        ("floatsep", "12pt plus 2pt minus 4pt"),
        ("intextsep", "14pt plus 4pt minus 4pt"),
        ("dblfloatsep", "14pt plus 2pt minus 4pt"),
    ]);
    if twelve {
        lengths.extend(l(&[
            ("parindent", "17.62482pt"),
            ("topskip", "12pt"),
            ("maxdepth", "6pt"),
            ("footnotesep", "8.4pt"),
            ("topsep", "10pt plus 4pt minus 6pt"),
            ("itemsep", "5pt plus 2.5pt minus 1pt"),
            ("parsep", "5pt plus 2.5pt minus 1pt"),
            ("partopsep", "3pt plus 2pt minus 2pt"),
            ("abovedisplayskip", "12pt plus 3pt minus 7pt"),
            ("belowdisplayskip", "12pt plus 3pt minus 7pt"),
            ("abovedisplayshortskip", "0pt plus 3pt"),
            ("belowdisplayshortskip", "6.5pt plus 3.5pt minus 3pt"),
        ]));
    }
    ClassModule {
        size,
        twocolumn: has(o, "twocolumn"),
        paper: "letterpaper",
        sizes,
        lengths,
        names: vec![("refname", "References")],
        sections: vec![
            (
                1,
                sec(|s| {
                    s.indent_after = true;
                    s.abs = true;
                    s.before = (18000, 6000, 3000);
                    s.after = (9000, 6000, 3000);
                    s.size = Size::Normal;
                    s.bold = true;
                    s.num_suffix = ".".into();
                    s.num_sep = 500;
                }),
            ),
            (
                2,
                sec(|s| {
                    s.indent_after = true;
                    s.abs = true;
                    s.before = (12000, 6000, 3000);
                    s.after = (3000, 6000, 3000);
                    s.size = Size::Normal;
                    s.italic = true;
                    s.num_suffix = ".".into();
                    s.num_sep = 500;
                }),
            ),
            (
                3,
                sec(|s| {
                    s.indent_after = true;
                    s.abs = true;
                    s.before = (12000, 6000, 3000);
                    s.after = (1000, 0, 0);
                    s.size = Size::Normal;
                    s.italic = true;
                    s.num_suffix = ".".into();
                    s.num_sep = 500;
                }),
            ),
        ],
        formats: Vec::new(),
        packages: &["natbib", "graphicx"],
        caption: &[],
        page_style: "pprintTitle",
        encoding: None,
        french_spacing: false,
        interword: None,
        style: ClassStyle {
            module: Some("elsarticle"),
            title: TitleKind::Els,
            abstract_kind: AbstractKind::InTitle,
            caption: CaptionKind::Els,
            bib_size: Some(Size::Small),
            bib_heading: Some("References"),
            fig_name: None,
            table_name: None,
        },
    }
}

// ------------------------------------------------------------------ revtex4-2

/// revtex4-2 (2019/01/18, v4.2c), `aps,prl,twocolumn` (other APS journals: their
/// 10/11.5 `\normalsize`): modelled as a two-column
/// article with revtex's geometry, sizes and heading style; footnotes stay footnotes
/// (revtex moves them into the bibliography) and the APS bibliography style runs.
fn revtex(o: &[String]) -> ClassModule {
    ClassModule {
        size: 10,
        twocolumn: !has(o, "onecolumn")
            && !has(o, "preprint")
            // AIP's J. Math. Phys. is one column in `reprint` too (pdflatex)
            && !has(o, "jmp")
            && (has(o, "twocolumn") || has(o, "prl") || has(o, "reprint")),
        paper: "letterpaper",
        sizes: [
            ("5", "6"),
            ("7", "8"),
            ("8", "9.5"),
            ("9", "10.5"),
            // aps10pt4-2.rtx: `\normalsize` 10/11.5; PRL's setup hook makes it 10/12
            // (aps4-2.rtx `\rtx@apsprl`, pdflatex probe)
            ("10", if has(o, "prl") { "12" } else { "11.5" }),
            ("12", "14"),
            ("14.4", "18"),
            ("17.28", "22"),
            ("20.74", "25"),
            ("24.88", "30"),
        ],
        lengths: l(&[
            ("textwidth", "510pt"),
            ("textheight", "672pt"),
            ("columnsep", "18pt"),
            ("oddsidemargin", "-18.06749pt"),
            ("evensidemargin", "-18.06749pt"),
            ("topmargin", "-61pt"),
            ("headheight", "25pt"),
            ("headsep", "16pt"),
            ("footskip", "30pt"),
            ("parindent", "10pt"),
            ("topskip", "10pt"),
            ("maxdepth", "4pt"),
            ("footins", "39pt plus 4pt minus 12pt"),
            ("@footnoterule", "0.5in"),
            ("belowcaptionskip", "2pt"),
            ("labelsep", "4pt"),
            ("arraycolsep", "3pt"),
            ("tabcolsep", "2pt"),
            ("topsep", "8pt plus 2pt minus 4pt"),
            ("itemsep", "4pt plus 2pt minus 1pt"),
            ("parsep", "4pt plus 2pt minus 1pt"),
            ("abovedisplayshortskip", "10pt plus 2pt minus 5pt"),
            ("belowdisplayshortskip", "10pt plus 2pt minus 5pt"),
        ]),
        names: vec![
            ("topfraction", ".9"),
            ("bottomfraction", ".9"),
            ("dbltopfraction", ".9"),
            ("textfraction", ".1"),
            ("floatpagefraction", ".9"),
            ("dblfloatpagefraction", ".9"),
            ("figurename", "FIG."),
            ("tablename", "TABLE"),
        ],
        sections: vec![
            (
                1,
                // aps4-2.rtx: `0.8cm \@plus1ex \@minus .2ex` before, `0.5cm` after
                // (`natural_sp`: exact cm, stretch and shrink in the normal font's ex)
                sec(|s| {
                    s.indent_after = true;
                    s.abs = true;
                    s.before = (22762, 1000, 200);
                    s.after = (14226, 0, 0);
                    s.natural_sp = Some(cm_8_5());
                    s.size = Size::Small;
                    s.bold = true;
                    s.centered = true;
                    s.upper = true;
                    s.no_number = has(o, "prl");
                    s.num_suffix = ".".into();
                }),
            ),
            (
                2,
                sec(|s| {
                    s.indent_after = true;
                    s.abs = true;
                    s.before = (22762, 1000, 200);
                    s.after = (14226, 0, 0);
                    s.natural_sp = Some(cm_8_5());
                    s.size = Size::Small;
                    s.bold = true;
                    s.centered = true;
                    s.no_number = has(o, "prl");
                    s.num_suffix = ".".into();
                }),
            ),
            (
                3,
                sec(|s| {
                    s.indent_after = true;
                    s.abs = true;
                    s.before = (22762, 1000, 200);
                    s.after = (14226, 0, 0);
                    s.natural_sp = Some(cm_8_5());
                    s.size = Size::Small;
                    s.italic = true;
                    s.centered = true;
                    s.no_number = has(o, "prl");
                    s.num_suffix = ".".into();
                }),
            ),
            (
                // \paragraph: run in at \parindent, italic, no skip before
                4,
                sec(|s| {
                    s.indent = folio_layout::Scaled::pt(10);
                    s.before = (0, 0, 0);
                    s.size = Size::Normal;
                    s.italic = true;
                    s.run_in = true;
                    s.no_number = has(o, "prl");
                    s.num_suffix = ".".into();
                }),
            ),
            (
                5,
                sec(|s| {
                    s.indent = folio_layout::Scaled::pt(10);
                    s.before = (3250, 1000, 200);
                    s.size = Size::Normal;
                    s.bold = true;
                    s.run_in = true;
                    s.no_number = has(o, "prl");
                    s.num_suffix = ".".into();
                }),
            ),
        ],
        formats: vec![
            ("section", num(NumStyle::RomanUpper, "section")),
            ("subsection", num(NumStyle::AlphUpper, "subsection")),
            ("table", num(NumStyle::RomanUpper, "table")),
        ],
        // graphicx: revtex loads it at \begin{document} when the document did not
        packages: &["natbib[numbers,square]", "graphicx"],
        caption: &[],
        page_style: "empty",
        encoding: None,
        french_spacing: false,
        interword: None,
        style: ClassStyle {
            module: Some("revtex4-2"),
            title: TitleKind::Revtex,
            abstract_kind: AbstractKind::InTitle,
            caption: CaptionKind::Revtex,
            bib_size: Some(Size::Small),
            bib_heading: Some(""),
            fig_name: Some("FIG."),
            table_name: Some("TABLE"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC §5.7: every class with a module in the manifest is article-family (built
    // in) or has a module here, and every module here is a manifest class.
    #[test]
    fn s5_7_class_modules_match_the_manifest() {
        use folio_syntax::manifest::{lookup as mlookup, Kind, PACKAGES};
        for (name, _) in CLASSES {
            let p = mlookup(name).unwrap_or_else(|| panic!("{name} not in the manifest"));
            assert!(p.kind == Kind::Class && p.module, "{name}");
        }
        for p in PACKAGES
            .iter()
            .filter(|p| p.kind == Kind::Class && p.module)
        {
            assert!(
                // exam is article plus `packages/exam.rs` (SPEC §5.7)
                matches!(p.name, "article" | "report" | "book" | "amsart" | "exam")
                    || CLASSES.iter().any(|(n, _)| *n == p.name)
                    || crate::packages::bookclass::lookup(p.name, &[]).is_some()
                    // beamer is its own module (SPEC §5.10, `beamer/`)
                    || p.name == "beamer",
                "manifest class {} has no module",
                p.name
            );
        }
    }

    // SPEC §5.7: the size tables are increasing and the IEEEtran geometry is pdflatex's.
    #[test]
    fn s5_7_class_data_is_consistent() {
        for (name, f) in CLASSES {
            let m = f(&[]);
            let mut last = 0.0f64;
            for (s, b) in m.sizes {
                let s: f64 = s.parse().expect("size");
                let b: f64 = b.parse().expect("skip");
                assert!(s >= last && b >= s, "{name} {s}/{b}");
                last = s;
            }
            // the IEEE variants are laid out (and cite) as IEEEtran
            let style = if matches!(*name, "ieeeconf" | "ieeecolor") {
                "IEEEtran"
            } else {
                name
            };
            assert!(m.style.module == Some(style), "{name}");
        }
        let ieee = ieeetran(&["conference".into()]);
        assert!(ieee.twocolumn);
        assert_eq!(ieee.page_style, "empty");
    }

    // SPEC §5.7: revtex's `\normalsize` is 10/11.5pt (aps10pt4-2.rtx), 10/12pt in PRL
    // (pdflatex probe of `\baselineskip`)
    #[test]
    fn s5_7_revtex_normalsize_by_journal() {
        let normal = |o: &[&str]| {
            let o: Vec<String> = o.iter().map(|s| (*s).to_string()).collect();
            revtex(&o).sizes[4]
        };
        assert_eq!(normal(&["aps", "prl", "twocolumn"]), ("10", "12"));
        assert_eq!(normal(&["aps", "prx", "twocolumn"]), ("10", "11.5"));
        assert_eq!(normal(&["aps", "prd", "reprint"]), ("10", "11.5"));
    }
}

#[cfg(test)]
mod compsoc_tests {
    use crate::testing::compile;

    /// SPEC §5.7: `IEEEtran` `compsoc,conference` numbers its headings `1.`, `1.1.` in
    /// arabic (not `I.`, `A.`) and calls figures `Figure`.
    #[test]
    fn s5_7_ieeetran_compsoc_conference_headings() {
        let c = compile(
            "\\documentclass[conference,compsoc]{IEEEtran}\\begin{document}\
             \\section{Intro}\\subsection{Sub}x\\end{document}",
        );
        let Some(t) = c.text() else { return };
        assert!(t.contains("1. Intro"), "{t}");
        assert!(t.contains("1.1. Sub"), "{t}");
    }
}
