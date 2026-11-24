//! The theme files folio ships for beamer (SPEC §5.10.5, ADR-0014) and the inner-theme
//! choices.
//!
//! Presentation, colour, font and outer themes are text in beamer's own theme language
//! (`themes/*.sty`: `\use..theme`, `\setbeamercolor`, `\setbeamerfont`,
//! `\defbeamertemplate` with `beamercolorbox` templates and `\insert..` commands),
//! read off beamer's theme files and kept in the subset folio builds natively. The
//! package splicer puts the file of `\usetheme{name}` (and the other `\use..theme`
//! commands) in front of the command, as it splices a local package; a local
//! `beamertheme<name>.sty` next to the document wins. Inner themes choose among the
//! item, block, title page and contents shapes the typesetter draws ([`ItemStyle`],
//! [`BlockStyle`], [`TocStyle`]).

/// The item marks of an inner theme.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ItemStyle {
    /// `enumerate`: the number and a full stop.
    #[default]
    Default,
    /// `\blacktriangleright` (the default `itemize` mark).
    Triangle,
    /// A filled circle (`circles`).
    Circle,
    /// A shaded ball (`rounded`).
    Ball,
    /// A small square (`rectangles`).
    Square,
    /// A text bullet (`[text]`).
    Dot,
}

/// The block style of an inner theme.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BlockStyle {
    /// Title and body as coloured rectangles (or plain text without background colours).
    #[default]
    Default,
    /// Rounded corners, optionally with a shadow.
    Rounded {
        /// `shadow=true`.
        shadow: bool,
    },
}

/// The `\tableofcontents` entry style.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TocStyle {
    /// Section titles, subsections indented below.
    #[default]
    Default,
    /// The section number in a circle.
    Circle,
    /// The section number in a ball, subsections with small balls.
    Ball,
    /// The section number in a square.
    Square,
    /// `sections numbered`: `1 Title`.
    Numbered,
}

/// The theme files, by `<kind>-<name>` (`theme-Warsaw`, `color-whale`, `outer-split`).
const FILES: &[(&str, &str)] = &[
    (
        "color-albatross",
        include_str!("themes/color-albatross.sty"),
    ),
    ("color-beaver", include_str!("themes/color-beaver.sty")),
    ("color-beetle", include_str!("themes/color-beetle.sty")),
    ("color-crane", include_str!("themes/color-crane.sty")),
    ("color-default", include_str!("themes/color-default.sty")),
    ("color-dolphin", include_str!("themes/color-dolphin.sty")),
    ("color-dove", include_str!("themes/color-dove.sty")),
    ("color-fly", include_str!("themes/color-fly.sty")),
    ("color-lily", include_str!("themes/color-lily.sty")),
    ("color-monarca", include_str!("themes/color-monarca.sty")),
    ("color-orchid", include_str!("themes/color-orchid.sty")),
    ("color-rose", include_str!("themes/color-rose.sty")),
    ("color-seagull", include_str!("themes/color-seagull.sty")),
    ("color-seahorse", include_str!("themes/color-seahorse.sty")),
    (
        "color-sidebartab",
        include_str!("themes/color-sidebartab.sty"),
    ),
    ("color-spruce", include_str!("themes/color-spruce.sty")),
    (
        "color-structure",
        include_str!("themes/color-structure.sty"),
    ),
    ("color-whale", include_str!("themes/color-whale.sty")),
    (
        "color-wolverine",
        include_str!("themes/color-wolverine.sty"),
    ),
    ("font-default", include_str!("themes/font-default.sty")),
    (
        "font-professionalfonts",
        include_str!("themes/font-professionalfonts.sty"),
    ),
    ("font-serif", include_str!("themes/font-serif.sty")),
    (
        "font-structurebold",
        include_str!("themes/font-structurebold.sty"),
    ),
    (
        "font-structureitalicserif",
        include_str!("themes/font-structureitalicserif.sty"),
    ),
    (
        "font-structuresmallcapsserif",
        include_str!("themes/font-structuresmallcapsserif.sty"),
    ),
    ("outer-default", include_str!("themes/outer-default.sty")),
    (
        "outer-infolines",
        include_str!("themes/outer-infolines.sty"),
    ),
    (
        "outer-miniframes",
        include_str!("themes/outer-miniframes.sty"),
    ),
    ("outer-shadow", include_str!("themes/outer-shadow.sty")),
    ("outer-sidebar", include_str!("themes/outer-sidebar.sty")),
    (
        "outer-smoothbars",
        include_str!("themes/outer-smoothbars.sty"),
    ),
    (
        "outer-smoothtree",
        include_str!("themes/outer-smoothtree.sty"),
    ),
    ("outer-split", include_str!("themes/outer-split.sty")),
    ("outer-tree", include_str!("themes/outer-tree.sty")),
    ("theme-AnnArbor", include_str!("themes/theme-AnnArbor.sty")),
    ("theme-Antibes", include_str!("themes/theme-Antibes.sty")),
    ("theme-Bergen", include_str!("themes/theme-Bergen.sty")),
    ("theme-Berkeley", include_str!("themes/theme-Berkeley.sty")),
    ("theme-Berlin", include_str!("themes/theme-Berlin.sty")),
    ("theme-Boadilla", include_str!("themes/theme-Boadilla.sty")),
    (
        "theme-CambridgeUS",
        include_str!("themes/theme-CambridgeUS.sty"),
    ),
    (
        "theme-Copenhagen",
        include_str!("themes/theme-Copenhagen.sty"),
    ),
    (
        "theme-Darmstadt",
        include_str!("themes/theme-Darmstadt.sty"),
    ),
    ("theme-Dresden", include_str!("themes/theme-Dresden.sty")),
    (
        "theme-EastLansing",
        include_str!("themes/theme-EastLansing.sty"),
    ),
    (
        "theme-Frankfurt",
        include_str!("themes/theme-Frankfurt.sty"),
    ),
    (
        "theme-Goettingen",
        include_str!("themes/theme-Goettingen.sty"),
    ),
    ("theme-Hannover", include_str!("themes/theme-Hannover.sty")),
    ("theme-Ilmenau", include_str!("themes/theme-Ilmenau.sty")),
    (
        "theme-JuanLesPins",
        include_str!("themes/theme-JuanLesPins.sty"),
    ),
    ("theme-Luebeck", include_str!("themes/theme-Luebeck.sty")),
    ("theme-Madrid", include_str!("themes/theme-Madrid.sty")),
    ("theme-Malmoe", include_str!("themes/theme-Malmoe.sty")),
    ("theme-Marburg", include_str!("themes/theme-Marburg.sty")),
    (
        "theme-Montpellier",
        include_str!("themes/theme-Montpellier.sty"),
    ),
    ("theme-PaloAlto", include_str!("themes/theme-PaloAlto.sty")),
    (
        "theme-Pittsburgh",
        include_str!("themes/theme-Pittsburgh.sty"),
    ),
    (
        "theme-Rochester",
        include_str!("themes/theme-Rochester.sty"),
    ),
    (
        "theme-Singapore",
        include_str!("themes/theme-Singapore.sty"),
    ),
    ("theme-Szeged", include_str!("themes/theme-Szeged.sty")),
    ("theme-Warsaw", include_str!("themes/theme-Warsaw.sty")),
    ("theme-default", include_str!("themes/theme-default.sty")),
    (
        "theme-metropolis",
        include_str!("themes/theme-metropolis.sty"),
    ),
    ("theme-focus", include_str!("themes/theme-focus.sty")),
    ("theme-trigon", include_str!("themes/theme-trigon.sty")),
];

/// The kind prefix of a `\use..theme` command (`usetheme` → `theme`).
pub fn kind_of(cmd: &str) -> Option<&'static str> {
    Some(match cmd {
        "usetheme" => "theme",
        "usecolortheme" => "color",
        "usefonttheme" => "font",
        "useoutertheme" => "outer",
        "useinnertheme" => "inner",
        _ => return None,
    })
}

/// The local file name beamer would load for `\<cmd>{name}`
/// (`beamercolorthememytheme.sty`).
pub fn file_name(cmd: &str, name: &str) -> Option<String> {
    let k = kind_of(cmd)?;
    let k = if k == "theme" { "" } else { k };
    Some(format!("beamer{k}theme{name}.sty"))
}

/// The theme file folio ships for `\<cmd>{name}`.
pub fn shipped(cmd: &str, name: &str) -> Option<&'static str> {
    let key = format!("{}-{name}", kind_of(cmd)?);
    FILES.iter().find(|(k, _)| *k == key).map(|(_, t)| *t)
}

/// `true` if `\<cmd>{name}` names a theme folio has (shipped, or an inner theme).
pub fn is_known(cmd: &str, name: &str) -> bool {
    shipped(cmd, name).is_some()
        || (cmd == "useinnertheme"
            && matches!(
                name,
                "default" | "circles" | "rectangles" | "rounded" | "inmargin"
            ))
}

/// The `\\use..theme` commands the package splicer replaces by theme files (inner
/// themes are native choices).
pub const SPLICED: &[&str] = &[
    "\\usetheme",
    "\\usecolortheme",
    "\\usefonttheme",
    "\\useoutertheme",
];

/// The text spliced after `\documentclass{beamer}`: the default theme.
pub const BASE: &str = "\\usetheme{default}";

/// Beamer colours the layout-time inserts (contents, navigation) use.
pub const LAYOUT_COLORS: &[&str] = &[
    "normal text",
    "structure",
    "section in toc",
    "section in toc shaded",
    "subsection in toc",
    "subsection in toc shaded",
    "section in head/foot",
    "subsection in head/foot",
    "section in sidebar",
    "section in sidebar shaded",
    "subsection in sidebar",
    "subsection in sidebar shaded",
    "mini frame",
    "item projected",
    "subitem projected",
    "frametitle",
    "logo",
    "sidebar",
    "sidebar left",
    "sidebar right",
    "title in sidebar",
    "author in sidebar",
];

/// Beamer fonts the layout-time inserts use.
pub const LAYOUT_FONTS: &[&str] = &[
    "section in toc",
    "subsection in toc",
    "section in head/foot",
    "subsection in head/foot",
    "section in sidebar",
    "subsection in sidebar",
    "headline",
    "footline",
    "item projected",
    "frametitle",
    "title in sidebar",
    "author in sidebar",
    "sidebar",
    "sidebar left",
    "sidebar right",
];

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    // SPEC §5.10.5: focus makes a page for every section and subsection, trigon one per
    // section and a title frame
    #[test]
    fn s5_10_5_contributed_themes_add_section_pages() {
        let doc = |theme: &str, extra: &str| {
            format!(
                "\\documentclass{{beamer}}\\usetheme{{{theme}}}\\title{{T}}\\begin{{document}}{extra}\
                 \\section{{A}}\\subsection{{a}}\\begin{{frame}}{{F}}x\\end{{frame}}\
                 \\section{{B}}\\begin{{frame}}{{G}}y\\end{{frame}}\\end{{document}}"
            )
        };
        let c = crate::testing::compile(&doc("focus", ""));
        if let Some(n) = c.pages() {
            assert_eq!(n, 5, "{:?}", c.codes());
        }
        let c = crate::testing::compile(&doc("trigon", "\\titleframe"));
        if let Some(n) = c.pages() {
            assert_eq!(n, 5, "{:?}", c.codes());
        }
    }

    // SPEC §5.10.4: the vertical navigation lists every section and every subsection
    // (short titles with their line breaks), `\section<article>` is left out of the
    // presentation, `\ExampleInline` prints `Example:` before its text
    #[test]
    fn s5_10_4_sidebar_navigation_and_mode_sections() {
        let c = crate::testing::compile(
            "\\documentclass{beamer}\\useoutertheme{sidebar}\\begin{document}\
             \\section{One}\\subsection[Alpha\\protect\\\\ part]{Alpha}\\begin{frame}x\\end{frame}\
             \\section{Two}\\subsection{Beta}\\begin{frame}y \\ExampleInline{zed}\\end{frame}\
             \\section<article>{Gone}\\section<presentation>*{Kept}\\begin{frame}w\\end{frame}\
             \\end{document}",
        );
        let Some(r) = c.resolved() else {
            return;
        };
        let mut first = String::new();
        glyphs(&r.laid.pages[0].content.list, &mut first);
        for w in ["One", "Alpha", "part", "Two", "Beta", "Kept"] {
            assert!(first.contains(w), "{w} in {first}");
        }
        assert!(!first.contains("Gone"), "{first}");
        let mut second = String::new();
        glyphs(&r.laid.pages[1].content.list, &mut second);
        assert!(second.contains("Example:zed"), "{second}");
    }

    fn glyphs(list: &[folio_layout::Node], s: &mut String) {
        for n in list {
            match n {
                folio_layout::Node::Glyph(g) => {
                    s.push(char::from(u8::try_from(g.ch).unwrap_or(b'?')));
                }
                folio_layout::Node::HList(b) | folio_layout::Node::VList(b) => glyphs(&b.list, s),
                _ => {}
            }
        }
    }

    #[test]
    fn s5_10_5_theme_files() {
        assert!(shipped("usetheme", "Warsaw").is_some());
        assert!(shipped("usecolortheme", "whale").is_some());
        assert!(shipped("useoutertheme", "infolines").is_some());
        assert!(shipped("usetheme", "nope").is_none());
        assert!(is_known("useinnertheme", "rounded"));
        assert_eq!(
            file_name("usecolortheme", "mytheme").as_deref(),
            Some("beamercolorthememytheme.sty")
        );
        assert_eq!(
            file_name("usetheme", "JD").as_deref(),
            Some("beamerthemeJD.sty")
        );
        assert!(shipped("usetheme", "focus").is_some());
        assert!(shipped("usetheme", "trigon").is_some());
        // keep: every file is in the theme language's subset: no TeX conditionals or pgf
        for (k, t) in FILES {
            for bad in ["\\ifnum", "\\pgf", "\\expandafter", "\\csname"] {
                assert!(!t.contains(bad), "{k} uses {bad}");
            }
        }
    }
}
