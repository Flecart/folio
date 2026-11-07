//! Redefinitions of the kernel commands folio implements natively (SPEC §5.8
//! "Redefinitions", ADR-0017).
//!
//! folio implements many LaTeX kernel and class commands in Rust (footnotes, headings,
//! the contents, the bibliography, lists). Classes and styles redefine them. The rule:
//! every redefinition of a name in [`family`]'s table is either
//! (a) **expanded**: the document calls the command and the expander runs the new
//! definition (`\maketitle`, the `abstract` environment, size commands with any body);
//! (b) **read**: a reader here extracts the parameters the definition sets (rule
//! width, mark box, number format, dotted-line indents, label text) into
//! [`crate::tree::KernelRedefs`] or the length and name channels, which the native
//! implementation uses; or
//! (c) **not followed**: the native default stays and one `W0313` names the command
//! and the file that redefined it, so the corpus report ranks what is still ignored.
//!
//! Entry points: [`Builder::note_definition`] and [`Builder::note_let`] (called from
//! `build.rs` for every `Definition`/`Let` node), [`Builder::report_redefinitions`] at
//! the end of the build. The `\@startsection`, size-table and `\@listi` readers are in
//! `build.rs` (`native_table_definition`, `list_def_params`); this file decides their
//! outcome too. Not here: the typesetting that uses what is read (`typeset/inline.rs`
//! footnotes, `typeset/blocks.rs` headings and contents, `typeset/bib.rs` labels).

use super::Builder;
use crate::tree::{FnMark, FnText, LengthExpr};
use folio_diag::{codes, Diagnostic, Span};
use folio_syntax::NodeId;

/// How folio treats a redefinition of a tracked name (SPEC §5.8 "Redefinitions").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Family {
    /// `\footnoterule`: the rule's width (`\hrule width ..`).
    FootnoteRule,
    /// `\@makefnmark`: the mark in the text.
    FnMark,
    /// `\@makefntext`: the mark box and indentation of the note.
    FnText,
    /// `\@seccntformat`: the text and space after a heading number.
    SecCntFormat,
    /// `\l@section`..: a `\@dottedtocline{level}{indent}{numwidth}` line.
    TocLine,
    /// `\@pnumwidth`, `\@tocrmarg`: read by the contents (a length in a macro).
    TocLength,
    /// `\@dotsep`: only the kernel's 4.5mu is implemented.
    TocDotSep,
    /// `\@biblabel`: the text around the label.
    BibLabel,
    /// `\labelitemi`.., `\labelenumi`..: the label text (read when the list is built).
    ItemLabel,
    /// `\thebibliography`: its size and skips before the heading (`typeset/bib.rs`).
    Bibliography,
    /// `\section`.. (`\@startsection` read by `native_table_definition`; another body is
    /// expanded, which works unless it calls LaTeX's sectioning internals).
    Sectioning,
    /// `\tableofcontents`, `\listoffigures`, `\listoftables`: expanded; `\@starttoc` is
    /// native.
    ListOf,
    /// `\@makecaption`: the size and separator of the kernel's shape.
    MakeCaption,
    /// `\fnum@figure`, `\fnum@table`: the label's font.
    FloatLabel,
    /// KOMA-Script's `\sectionformat`..: a number in the margin (`\makebox[0pt][r]`)
    /// and its colour (D-300).
    SectionFormat,
    /// `\@maketitle`: followed when `\maketitle` is redefined too (it is then expanded
    /// and calls it); the native `\maketitle` does not.
    MakeTitleInner,
    /// `\maketitle`: expanded (recorded for [`Family::MakeTitleInner`]).
    Expanded,
    /// The rest: no reader; the native implementation stays (`W0313`).
    Native,
}

/// The family of a command name, `None` if redefinitions of it are not tracked.
pub(crate) fn family(name: &str) -> Option<Family> {
    Some(match name {
        "footnoterule" => Family::FootnoteRule,
        "@makefnmark" => Family::FnMark,
        "@makefntext" => Family::FnText,
        "@seccntformat" => Family::SecCntFormat,
        "l@part" | "l@chapter" | "l@section" | "l@subsection" | "l@subsubsection"
        | "l@paragraph" | "l@subparagraph" | "l@figure" | "l@table" => Family::TocLine,
        "@pnumwidth" | "@tocrmarg" => Family::TocLength,
        "@dotsep" => Family::TocDotSep,
        "@biblabel" => Family::BibLabel,
        "labelitemi" | "labelitemii" | "labelitemiii" | "labelitemiv" | "labelenumi"
        | "labelenumii" | "labelenumiii" | "labelenumiv" => Family::ItemLabel,
        "thebibliography" | "endthebibliography" => Family::Bibliography,
        "part" | "chapter" | "section" | "subsection" | "subsubsection" | "paragraph"
        | "subparagraph" => Family::Sectioning,
        "tableofcontents" | "listoffigures" | "listoftables" => Family::ListOf,
        "@maketitle" => Family::MakeTitleInner,
        "maketitle" => Family::Expanded,
        "@makecaption" => Family::MakeCaption,
        "fnum@figure" | "fnum@table" => Family::FloatLabel,
        "sectionformat" | "subsectionformat" | "subsubsectionformat" | "paragraphformat" => {
            Family::SectionFormat
        }
        "@caption" | "@xfloat" | "@startsection" | "@sect" | "@ssect" | "@xsect"
        | "@dottedtocline" | "@begintheorem" | "@opargbegintheorem" | "@endtheorem"
        | "@makechapterhead" | "@makeschapterhead" | "@oddhead" | "@evenhead" | "@oddfoot"
        | "@evenfoot" | "descriptionlabel" | "@fnsymbol" | "@footnotetext" => Family::Native,
        n if n.starts_with("ps@") && n.len() > 3 => Family::Native,
        _ => return None,
    })
}

/// One tracked redefinition.
#[derive(Clone, Debug)]
pub(crate) struct Redef {
    name: String,
    span: Span,
    /// `Some(followed)`, or `None` for an outcome decided at the end of the build.
    followed: Option<bool>,
}

/// LaTeX's sectioning internals the builder has no meaning for: a sectioning command
/// redefined over them is expanded into material that is lost.
const SECTION_INTERNALS: &[&str] = &["@sect", "@ssect", "secdef", "@startsection", "@xsect"];

impl Builder<'_> {
    /// Records a definition of a tracked name and reads what its family reads
    /// (SPEC §5.8 "Redefinitions"). `body` is the begin code of an environment.
    pub(crate) fn note_definition(&mut self, name: &str, body: &[NodeId], span: Span, env: bool) {
        let Some(fam) = family(name) else {
            return;
        };
        let src = self.src(body);
        let followed = match fam {
            // `\renewenvironment{thebibliography}` is expanded where it is used; the
            // `\def` form is read by `typeset/bib.rs` (size, skips)
            Family::Bibliography => Some(true),
            _ if env => return,
            Family::FootnoteRule => Some(self.read_footnoterule(&src)),
            Family::FnMark => match read_fn_mark(&src) {
                Some(m) => {
                    self.kernel_mut().fn_mark = Some(m);
                    Some(true)
                }
                None => Some(false),
            },
            Family::FnText => match read_fn_text(&src) {
                Some(t) => {
                    self.kernel_mut().fn_text = Some(t);
                    Some(true)
                }
                None => Some(false),
            },
            Family::SecCntFormat => match read_seccntformat(&src) {
                Some(f) => {
                    self.kernel_mut().seccnt = Some(f);
                    Some(true)
                }
                None => Some(false),
            },
            Family::TocLine => match read_dottedtocline(&src) {
                Some(l) => {
                    let entry = name.trim_start_matches("l@").to_string();
                    self.kernel_mut().toc_lines.insert(entry, l);
                    Some(true)
                }
                None => Some(false),
            },
            Family::TocLength => Some(!src.trim().is_empty()),
            Family::TocDotSep => Some(src.trim() == "4.5"),
            Family::BibLabel => match read_biblabel(&src) {
                Some(l) => {
                    self.kernel_mut().biblabel = Some(l);
                    Some(true)
                }
                None => Some(false),
            },
            Family::ItemLabel | Family::Expanded => Some(true),
            Family::MakeCaption => match read_makecaption(&src) {
                Some(c) => {
                    self.kernel_mut().caption = Some(c);
                    Some(true)
                }
                None => Some(false),
            },
            Family::FloatLabel => match read_fnum(&src) {
                Some(f) => {
                    self.kernel_mut().fnum_font = Some(f);
                    Some(true)
                }
                None => Some(false),
            },
            Family::Sectioning | Family::ListOf => {
                let calls = |names: &[&str]| {
                    control_words(&src)
                        .iter()
                        .any(|w| names.contains(&w.as_str()))
                };
                let lost = if fam == Family::Sectioning {
                    // `\@startsection` first is the heading table (`native_table_definition`)
                    !folio_syntax::ast::native_redefinition(self.ast, name, body)
                        && calls(SECTION_INTERNALS)
                } else {
                    false
                };
                Some(!lost)
            }
            Family::MakeTitleInner => None,
            Family::Native => Some(false),
            Family::SectionFormat => Some(self.read_sectionformat(name, body, &src)),
        };
        self.redefs.push(Redef {
            name: name.to_string(),
            span,
            followed,
        });
    }

    /// KOMA-Script's `\sectionformat` (D-300): the class's `\thesection\autodot\enskip`
    /// is native; a number in a zero-width right-aligned box (`\makebox[0pt][r]{..
    /// \thesection\hspace*{10pt}}`, `\llap`) hangs into the margin, with the box's
    /// `\color`. Returns whether it was read.
    fn read_sectionformat(&mut self, name: &str, body: &[NodeId], src: &str) -> bool {
        let lv = match name {
            "sectionformat" => 1,
            "subsectionformat" => 2,
            "subsubsectionformat" => 3,
            _ => 4,
        };
        let s: String = src.chars().filter(|c| !c.is_whitespace()).collect();
        if !(s.contains("\\makebox[0pt][r]") || s.contains("\\llap")) {
            return false;
        }
        let sep = s
            .split("\\hspace*{")
            .nth(1)
            .or_else(|| s.split("\\hspace{").nth(1))
            .and_then(|r| r.split('}').next())
            .unwrap_or("0pt")
            .to_string();
        // the number's colour: the `\color` command in the body
        let mut colour = Vec::new();
        let ast = self.ast;
        for &n in body {
            ast.walk(n, |id| {
                if ast.command_name(id) == Some("color") {
                    colour.push(id);
                }
            });
        }
        let mut number_format = Vec::new();
        if let Some(&c) = colour.first() {
            self.list(&[c], &mut number_format);
        }
        let f = self.settings.heading_formats.entry(lv).or_default();
        f.margin_number = Some(LengthExpr(sep));
        f.number_format = number_format;
        true
    }

    /// A definition of a local copy of a native class or package that folio does not
    /// apply (`\FolioNotFollowed{name}`, `packages/localcopy.rs`): one `W0313`.
    pub(crate) fn note_not_followed(&mut self, name: &str, span: Span) {
        self.redefs.push(Redef {
            name: name.to_string(),
            span,
            followed: Some(false),
        });
    }

    /// `\let\x\y` of a tracked name: `\let\footnoterule\relax` removes the rule,
    /// `\let\@maketitle\relax` is `\maketitle`'s cleanup; any other `\let` of a
    /// tracked name is not followed.
    pub(crate) fn note_let(&mut self, name: &str, target: Option<&str>, span: Span) {
        let Some(fam) = family(name) else {
            return;
        };
        let empty = matches!(target, Some("relax" | "@empty" | "empty"));
        let followed = match fam {
            Family::FootnoteRule if empty => {
                self.push_length("@footnoterule", "0pt");
                true
            }
            Family::Bibliography | Family::ItemLabel | Family::Expanded => true,
            // `\maketitle`'s cleanup (`\let\@maketitle\relax`) after it ran
            Family::MakeTitleInner => empty,
            _ => false,
        };
        self.redefs.push(Redef {
            name: name.to_string(),
            span,
            followed: Some(followed),
        });
    }

    /// The kernel parameters, saved first when this is the first change in an open
    /// group (local definitions end with their group, SPEC §4.3).
    fn kernel_mut(&mut self) -> &mut crate::tree::KernelRedefs {
        let depth = self.format_undo.len();
        if depth > 0 && self.kernel_undo.last().is_none_or(|(d, _)| *d < depth) {
            self.kernel_undo.push((depth, self.settings.kernel.clone()));
        }
        &mut self.settings.kernel
    }

    /// A document-wide length a reader sets; a local redefinition (in a group) changes
    /// nothing outside it, so it is not recorded.
    fn push_length(&mut self, name: &str, value: &str) {
        if !self.format_undo.is_empty() {
            return;
        }
        self.settings
            .lengths
            .push((name.to_string(), LengthExpr(value.to_string()), false));
    }

    /// `\footnoterule`: `\kern-3\p@ \hrule\@width.4\columnwidth \kern2.6\p@` → the rule
    /// width (`@footnoterule`, as class modules set it); an empty body has no rule.
    fn read_footnoterule(&mut self, src: &str) -> bool {
        let src = super::replace_constants(src);
        let compact: String = src.split_whitespace().collect::<Vec<_>>().join(" ");
        if compact.trim().is_empty() {
            self.push_length("@footnoterule", "0pt");
            return true;
        }
        let Some(at) = compact.find("\\hrule") else {
            return false;
        };
        let rest = &compact[at + "\\hrule".len()..];
        let Some(w) = rest.find("width") else {
            return false;
        };
        let rest = rest[w + "width".len()..].trim_start();
        // the dimension ends at the next keyword or primitive (`height`, `\kern`, `}`)
        let end = rest.find(['\\', '}']).map_or(rest.len(), |i| {
            // `.4\columnwidth`: a length register after a factor belongs to it
            let tail = &rest[i..];
            if tail.starts_with('\\') && !tail.starts_with("\\kern") && !tail.starts_with("\\vskip")
            {
                let n = tail[1..]
                    .find(|c: char| !(c.is_ascii_alphabetic() || c == '@'))
                    .map_or(tail.len(), |k| k + 1);
                i + n
            } else {
                i
            }
        });
        let end = rest[..end]
            .find(" height")
            .or_else(|| rest[..end].find(" depth"))
            .unwrap_or(end);
        let w = rest[..end].trim();
        if w.is_empty() {
            return false;
        }
        self.push_length("@footnoterule", w);
        true
    }

    /// The warnings for the redefinitions that are not followed (SPEC §5.8): one
    /// `W0313` per command and file.
    pub(crate) fn report_redefinitions(&mut self) {
        let maketitle = self.redefs.iter().any(|r| r.name == "maketitle");
        let mut seen = std::collections::BTreeSet::new();
        let redefs = std::mem::take(&mut self.redefs);
        // the last redefinition of a name decides (a later style may restore it)
        let mut last: std::collections::BTreeMap<&str, &Redef> = std::collections::BTreeMap::new();
        for r in &redefs {
            last.insert(r.name.as_str(), r);
        }
        for r in &redefs {
            let followed = r.followed.unwrap_or(maketitle);
            let latest = last
                .get(r.name.as_str())
                .is_some_and(|l| std::ptr::eq(*l, r));
            if followed || !latest {
                continue;
            }
            let file = self.file_of(r.span);
            if !seen.insert((r.name.clone(), file.clone())) {
                continue;
            }
            let msg = format!("redefinition of `\\{}` by {file} is not followed", r.name);
            self.sink.emit(
                Diagnostic::new(codes::DOC_REDEF_NOT_FOLLOWED, msg)
                    .with_primary(r.span, "redefined here")
                    .with_note("folio implements this command natively and keeps its own definition (SPEC §5.8 \"Redefinitions\")"),
            );
        }
        self.redefs = redefs;
    }

    /// The package or class whose spliced source contains `span` (the innermost), or
    /// the document.
    fn file_of(&self, span: Span) -> String {
        self.ast
            .stats
            .package_regions
            .iter()
            .filter(|(_, a, b)| *a <= span.start && span.start < *b)
            .min_by_key(|(_, a, b)| b - a)
            .map_or_else(|| "the document".to_string(), |(n, _, _)| format!("`{n}`"))
    }
}

/// The control words of `src`, in order.
fn control_words(src: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = src;
    while let Some(k) = rest.find('\\') {
        let after = &rest[k + 1..];
        let n = after
            .find(|c: char| !(c.is_ascii_alphabetic() || c == '@'))
            .unwrap_or(after.len());
        if n > 0 {
            out.push(after[..n].to_string());
        }
        rest = &after[n.max(1).min(after.len())..];
    }
    out
}

/// A body that defines or tests (`\renewcommand` inside, `\ifx`, `\@ifundefined`):
/// beyond the readers.
fn computed(src: &str) -> bool {
    control_words(src).iter().any(|w| {
        w.starts_with("if")
            || w.starts_with("@if")
            || matches!(
                w.as_str(),
                "def" | "gdef" | "edef" | "renewcommand" | "newcommand" | "let" | "csname"
            )
    })
}

/// `\@makefnmark`: `\hbox{\@textsuperscript{\normalfont\@thefnmark}}` (kernel),
/// `\hbox to\z@{$^{\@thefnmark}$\hss}` (no width), `(\@thefnmark)` (on the line).
pub(crate) fn read_fn_mark(src: &str) -> Option<FnMark> {
    if !src.contains("\\@thefnmark") || computed(src) {
        return None;
    }
    let compact: String = src.chars().filter(|c| !c.is_whitespace()).collect();
    let compact = super::replace_constants(&compact);
    // `\hbox to\z@{..}` prints as `\hbox{..}{to \z@}` (the keyword is an argument)
    let zero_width = compact.contains("hboxto0pt")
        || compact.contains("{to0pt}")
        || compact.contains("hb@xt@0pt")
        || compact.contains("\\rlap")
        || compact.contains("\\llap");
    let superscript =
        compact.contains('^') || compact.contains("textsuperscript") || compact.contains("\\raise");
    let at = compact.find("\\@thefnmark")?;
    let before: String = compact[..at]
        .chars()
        .rev()
        .take_while(|c| matches!(c, '(' | '['))
        .collect();
    let after: String = compact[at + "\\@thefnmark".len()..]
        .chars()
        .take_while(|c| matches!(c, ')' | ']' | '.'))
        .collect();
    Some(FnMark {
        zero_width,
        superscript,
        before: before.chars().rev().collect(),
        after,
    })
}

/// `\@makefntext`: `\parindent 1em\noindent\hb@xt@1.8em{\hss\@makefnmark}#1` (kernel),
/// `\noindent\@makefnmark#1` (natural width), `\makebox[1.2em][l]{..}`.
pub(crate) fn read_fn_text(src: &str) -> Option<FnText> {
    if computed(src) || !src.contains("#1") {
        return None;
    }
    let s = super::replace_constants(src);
    let words = control_words(&s);
    if words.iter().any(|w| w == "hangindent")
        || (words.iter().any(|w| w == "indent") && !words.iter().any(|w| w == "noindent"))
    {
        return None;
    }
    let uses_makefnmark = words.iter().any(|w| w == "@makefnmark");
    if !uses_makefnmark && !words.iter().any(|w| w == "@thefnmark") {
        return None;
    }
    let parindent = s.find("\\parindent").map(|i| {
        let rest = s[i + "\\parindent".len()..].trim_start();
        let rest = rest.strip_prefix('=').unwrap_or(rest).trim_start();
        let end = rest.find(['\\', '{', '}']).unwrap_or(rest.len());
        rest[..end].trim().to_string()
    });
    let compact: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    let printed_hbox = compact.find("\\hbox{").and_then(|i| {
        // `\hbox to w{..}` prints as `\hbox{..}{to w}`
        let r = &compact[i + "\\hbox{".len()..];
        let inner = braced(r)?;
        let w = r[inner.len() + 1..].strip_prefix("{to")?;
        let w = &w[..w.find('}')?];
        let mark = inner
            .find("@thefnmark")
            .or_else(|| inner.find("@makefnmark"))?;
        Some((w.to_string(), inner.find("\\hss").is_some_and(|h| h < mark)))
    });
    let mark_box = if printed_hbox.is_some() {
        printed_hbox
    } else if let Some(i) = compact
        .find("hb@xt@")
        .map(|i| i + 6)
        .or_else(|| compact.find("hboxto").map(|i| i + 6))
    {
        let rest = &compact[i..];
        let end = rest.find('{')?;
        let w = rest[..end].to_string();
        let inner = &rest[end + 1..];
        let hss = inner.find("\\hss");
        let mark = inner
            .find("@thefnmark")
            .or_else(|| inner.find("@makefnmark"))?;
        Some((w, hss.is_some_and(|h| h < mark)))
    } else if let Some(i) = compact.find("\\makebox[") {
        let rest = &compact[i + "\\makebox[".len()..];
        let end = rest.find(']')?;
        let w = rest[..end].to_string();
        let right = rest[end + 1..].starts_with("[r]");
        Some((w, right))
    } else {
        None
    };
    Some(FnText {
        parindent: parindent.filter(|p| !p.is_empty()),
        mark_box,
        uses_makefnmark,
    })
}

/// `\@seccntformat`: `\csname the#1\endcsname\quad` (kernel) → (`""`, 1000);
/// `..\endcsname.\hskip0.5em` → (`.`, 500).
pub(crate) fn read_seccntformat(src: &str) -> Option<(String, i32)> {
    if control_words(src)
        .iter()
        .any(|w| w.starts_with("if") || w.starts_with("@if") || w == "def")
    {
        return None;
    }
    let s: String = src.chars().filter(|c| !c.is_whitespace()).collect();
    let at = s.find("\\endcsname")? + "\\endcsname".len();
    let rest = &s[at..];
    let lit_end = rest.find('\\').unwrap_or(rest.len());
    let suffix = rest[..lit_end].trim_matches(['{', '}']).to_string();
    if suffix.contains(['~', '#', '$']) {
        return None;
    }
    let space = &rest[lit_end..];
    let sep = if space.is_empty() {
        0
    } else if space == "\\quad" {
        1000
    } else if space == "\\qquad" {
        2000
    } else if space == "\\" || space == "\\space" || space == "\\enspace" {
        if space == "\\enspace" {
            500
        } else {
            333
        }
    } else {
        let v = space
            .strip_prefix("\\hskip")
            .or_else(|| {
                space
                    .strip_prefix("\\hspace{")
                    .map(|v| v.trim_end_matches('}'))
            })
            .or_else(|| space.strip_prefix("\\kern"))?;
        let em = v.strip_suffix("em")?;
        let f: f64 = em.parse().ok()?;
        (f * 1000.0).round() as i32
    };
    Some((suffix, sep))
}

/// The text of the braced group that starts at `s` (after its `{`), up to the matching
/// `}`.
fn braced(s: &str) -> Option<&str> {
    let mut depth = 1;
    for (i, c) in s.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&s[..i]);
                }
            }
            _ => {}
        }
    }
    None
}

/// `\@makecaption` of the kernel's shape: `\sbox\@tempboxa{#1: #2}` set centred
/// (`\hb@xt@\hsize{\hfil\box\@tempboxa\hfil}`) when it fits, with a size command
/// before the box or inside it (`\small #1. #2`) → (size, separator).
pub(crate) fn read_makecaption(src: &str) -> Option<(Option<crate::tree::Size>, String)> {
    let flat: String = src.split_whitespace().collect::<Vec<_>>().join(" ");
    let compact: String = src.chars().filter(|c| !c.is_whitespace()).collect();
    if !compact.contains("\\hfil\\box\\@tempboxa\\hfil") {
        return None;
    }
    // `\sbox\@tempboxa{..}` prints as `\sbox{\@tempboxa{..}}{..}`
    let at = [
        "\\sbox\\@tempboxa{",
        "\\sbox{\\@tempboxa{",
        "\\setbox\\@tempboxa\\hbox{",
    ]
    .iter()
    .find_map(|p| flat.find(p).map(|i| i + p.len()))?;
    let inner = braced(&flat[at..])?;
    let (i1, i2) = (inner.find("#1")?, inner.find("#2")?);
    if i2 < i1 {
        return None;
    }
    let sep = inner[i1 + 2..i2].trim().to_string();
    if !matches!(sep.as_str(), ":" | "." | "") || !inner[i2 + 2..].trim().is_empty() {
        return None;
    }
    let mut size = None;
    // size commands before the box and at the start of it; any other command there is
    // a font the reader does not know
    for w in control_words(&flat[..at])
        .iter()
        .chain(control_words(&inner[..i1]).iter())
    {
        if let Some(s) = crate::tree::Size::from_command(w) {
            size = Some(s);
        } else if !(matches!(
            w.as_str(),
            "vskip" | "abovecaptionskip" | "sbox" | "setbox" | "hbox" | "@tempboxa"
        ) || w.starts_with("@caption@skip"))
        {
            return None;
        }
    }
    Some((size, sep))
}

/// `\fnum@figure`: `\figurename~\thefigure` (kernel), in `\textbf{..}`, `\textsc{..}`
/// or `\textit{..}` → the label's font.
pub(crate) fn read_fnum(src: &str) -> Option<Vec<crate::tree::FontDecl>> {
    use crate::tree::{FontDecl, Series, Shape};
    let s: String = src.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut s = s.trim();
    let mut font = Vec::new();
    for (cmd, d) in [
        ("\\textbf{", FontDecl::Series(Series::Bold)),
        ("\\textsc{", FontDecl::Shape(Shape::SmallCaps)),
        ("\\textit{", FontDecl::Shape(Shape::Italic)),
    ] {
        if let Some(r) = s.strip_prefix(cmd) {
            let inner = braced(r)?;
            if inner.len() + 1 != r.len() {
                return None;
            }
            s = inner.trim();
            font.push(d);
        }
    }
    let rest = s
        .strip_prefix("\\figurename")
        .or_else(|| s.strip_prefix("\\tablename"))
        .or_else(|| s.strip_prefix("Figure"))
        .or_else(|| s.strip_prefix("Table"))?;
    let rest = rest.trim_start_matches(['~', ' ']);
    let rest = rest
        .strip_prefix("\\nobreakspace")
        .or_else(|| rest.strip_prefix("\\ "))
        .unwrap_or(rest)
        .trim();
    matches!(rest, "\\thefigure" | "\\thetable").then_some(font)
}

/// `\@dottedtocline{level}{indent}{numwidth}` → (indent, numwidth).
pub(crate) fn read_dottedtocline(src: &str) -> Option<(String, String)> {
    let s = super::replace_constants(src);
    let s = s.trim();
    let rest = s.strip_prefix("\\@dottedtocline")?;
    let mut args = Vec::new();
    let mut r = rest.trim_start();
    while args.len() < 3 {
        let inner = r.strip_prefix('{')?;
        let e = inner.find('}')?;
        args.push(inner[..e].trim().to_string());
        r = inner[e + 1..].trim_start();
    }
    // a fourth and fifth argument (`#1#2`) are the entry's
    let tail: String = r.chars().filter(|c| !c.is_whitespace()).collect();
    if !(tail.is_empty() || tail == "#1#2" || tail == "{#1}{#2}") {
        return None;
    }
    Some((args[1].clone(), args[2].clone()))
}

/// `\@biblabel`: `[#1]` (kernel), `#1.` (llncs) → the text around the label.
pub(crate) fn read_biblabel(src: &str) -> Option<(String, String)> {
    let s = src.trim();
    let at = s.find("#1")?;
    let (a, b) = (&s[..at], &s[at + 2..]);
    let plain = |t: &str| !t.contains(['\\', '{', '}', '#', '$']);
    (plain(a) && plain(b)).then(|| (a.trim().to_string(), b.trim().to_string()))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    // SPEC §5.8 "Redefinitions": the readers of the kernel definitions and the common
    // class variants.
    #[test]
    fn s5_8_redefinition_readers() {
        let m = read_fn_mark(r"\hbox to \z@{$^{\@thefnmark}$\hss}").unwrap();
        assert!(m.zero_width && m.superscript);
        let m = read_fn_mark(r"\hbox{\@textsuperscript{\normalfont\@thefnmark}}").unwrap();
        assert!(!m.zero_width && m.superscript);
        let m = read_fn_mark(r"{\footnotesize (\@thefnmark)}").unwrap();
        assert!(!m.superscript && m.before == "(" && m.after == ")");
        let t = read_fn_text(r"\parindent 1em\noindent\hb@xt@1.8em{\hss\@makefnmark}#1").unwrap();
        assert_eq!(t.parindent.as_deref(), Some("1em"));
        assert_eq!(t.mark_box, Some(("1.8em".into(), true)));
        assert!(t.uses_makefnmark);
        let t = read_fn_text(r"\noindent\@makefnmark#1").unwrap();
        assert_eq!(t.mark_box, None);
        let t = read_fn_text(r"\noindent \makebox[1.2em][l]{\@makefnmark}#1").unwrap();
        assert_eq!(t.mark_box, Some(("1.2em".into(), false)));
        assert!(
            read_fn_text(r"\noindent\hangindent 5\p@\hb@xt@5\p@{\hss\@makefnmark}#1").is_none()
        );
        assert_eq!(
            read_seccntformat(r"\csname the#1\endcsname\quad"),
            Some((String::new(), 1000))
        );
        assert_eq!(
            read_seccntformat(r"\csname the#1\endcsname.\hskip 0.5em"),
            Some((".".into(), 500))
        );
        assert_eq!(
            read_seccntformat(r"\csname the#1\endcsname"),
            Some((String::new(), 0))
        );
        assert_eq!(
            read_dottedtocline(r"\@dottedtocline{2}{1.5em}{2.3em}"),
            Some(("1.5em".into(), "2.3em".into()))
        );
        assert_eq!(read_biblabel("#1."), Some((String::new(), ".".into())));
        assert_eq!(read_biblabel("[#1]"), Some(("[".into(), "]".into())));
        assert!(read_biblabel(r"\hfill[#1]").is_none());
        let c = read_makecaption(
            r"\vskip\abovecaptionskip \sbox\@tempboxa{\small #1. #2} \ifdim \wd\@tempboxa >\hsize \small #1. #2\par \else \global \@minipagefalse \hb@xt@\hsize{\hfil\box\@tempboxa\hfil} \fi \vskip\belowcaptionskip",
        );
        assert_eq!(c, Some((Some(crate::tree::Size::Small), ".".into())));
        let printed = r"\vskip\abovecaptionskip\sbox{\@tempboxa{\small#1. #2}}{\ifdim\wd\@tempboxa>\hsize\small#1. #2\par\else\global\@minipagefalse\hb@xt@\hsize{\hfil\box\@tempboxa\hfil} \fi}\vskip\belowcaptionskip";
        assert_eq!(
            read_makecaption(printed),
            Some((Some(crate::tree::Size::Small), ".".into()))
        );
        let t = read_fn_text(r"\parindent1em\noindent\hbox{\hss$\m@th^{\@thefnmark}$}{to 1.8em}#1")
            .unwrap();
        assert_eq!(t.mark_box, Some(("1.8em".into(), true)));
        assert!(read_makecaption(
            r"\sbox\@tempboxa{\captionfont#1\hskip.5em#2}\hb@xt@\hsize{\box\@tempboxa}"
        )
        .is_none());
        assert_eq!(read_fnum(r"\figurename~\thefigure"), Some(vec![]));
        assert_eq!(
            read_fnum(r"\textbf{\figurename\nobreakspace\thefigure}"),
            Some(vec![crate::tree::FontDecl::Series(
                crate::tree::Series::Bold
            )])
        );
        assert!(read_fnum(r"\textbf{\figurename~\thefigure} --- \sffamily").is_none());
        assert_eq!(family("ps@headings"), Some(Family::Native));
        assert_eq!(family("footnoterule"), Some(Family::FootnoteRule));
        assert_eq!(family("emph"), None);
    }

    // SPEC §5.8 "Redefinitions": a style's redefinitions are read into the native
    // implementation, and the ones that are not followed are named with their file.
    #[test]
    fn s5_8_redefinitions_followed_or_warned() {
        let c = crate::testing::compile(concat!(
            "\\documentclass{article}\n",
            "\\FolioPackage{mystyle}{}\n",
            "\\def\\footnoterule{\\kern-3pt \\hrule width 12pc \\kern 2.6pt}\n",
            "\\def\\@makefnmark{\\hbox to \\z@{$^{\\@thefnmark}$\\hss}}\n",
            "\\def\\@seccntformat#1{\\csname the#1\\endcsname.\\hskip 0.5em}\n",
            "\\def\\l@section{\\@dottedtocline{1}{0em}{1.5em}}\n",
            "\\def\\ps@headings{\\def\\@oddhead{\\hfil\\thepage}}\n",
            "\\FolioEndPackage{mystyle}\n",
            "\\begin{document}\nText.\n\\end{document}\n"
        ));
        let k = &c.doc.settings.kernel;
        assert!(k
            .fn_mark
            .as_ref()
            .is_some_and(|m| m.zero_width && m.superscript));
        assert_eq!(k.seccnt, Some((".".into(), 500)));
        assert_eq!(
            k.toc_lines.get("section"),
            Some(&("0em".into(), "1.5em".into()))
        );
        assert!(c
            .doc
            .settings
            .lengths
            .iter()
            .any(|(n, v, _)| n == "@footnoterule" && v.0 == "12pc"));
        let w: Vec<String> = c
            .diags
            .iter()
            .filter(|d| d.code.id == "W0313")
            .map(|d| d.message.clone())
            .collect();
        assert_eq!(
            w,
            ["redefinition of `\\ps@headings` by `mystyle` is not followed"]
        );
    }

    // SPEC §5.8 "Redefinitions": a class's `\tableofcontents` over `\@starttoc` is
    // expanded; `\@starttoc` lists the entries without a heading of its own.
    #[test]
    fn s5_8_starttoc_in_redefined_tableofcontents() {
        let c = crate::testing::compile(concat!(
            "\\documentclass{article}\n\\FolioPackage{mystyle}{}\n",
            "\\renewcommand\\tableofcontents{\\section*{Inhalt}\\@starttoc{toc}}\n",
            "\\FolioEndPackage{mystyle}\n",
            "\\begin{document}\n\\tableofcontents\n\\section{A}\nText.\n\\end{document}\n"
        ));
        let lists: Vec<&crate::tree::ListCall> = c
            .doc
            .body
            .iter()
            .filter_map(|n| match n {
                crate::tree::Node::ListOf(l) => Some(l),
                _ => None,
            })
            .collect();
        assert_eq!(lists.len(), 1);
        assert!(!lists[0].heading);
        assert!(c.tree().contains("Inhalt"));
        assert!(!c.codes().contains(&"W0313"));
    }

    // SPEC §5.8 "Redefinitions", §4.3: a local redefinition (neurips' `\maketitle`
    // group) ends with its group.
    #[test]
    fn s5_8_local_redefinition_ends_with_group() {
        let c = crate::testing::compile(concat!(
            "\\documentclass{article}\n",
            "\\makeatletter\\begingroup\\def\\@makefnmark{\\hbox to \\z@{$^{\\@thefnmark}$\\hss}}\\endgroup\\makeatother\n",
            "\\begin{document}\nText.\n\\end{document}\n"
        ));
        assert_eq!(c.doc.settings.kernel.fn_mark, None);
    }
}
