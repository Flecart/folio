//! R9 (docs/MAINTAINABILITY.md): the command names that the math builder dispatches on
//! must agree with the folio-syntax signature files. The parser decides how many
//! arguments a command takes, from its `.sig` entry; the builder then reads them with
//! `marg(c, n)`. If the two disagree, arguments are silently dropped or misparsed (an
//! unknown command is greedy, SPEC §3.3).
//!
//! [`ARITY`] lists every name matched in `Builder::command` and `Builder::composite`
//! with the number of mandatory arguments the arm reads. The first test parses those
//! two `match name` blocks out of `build.rs`, so a new arm without a table entry (or a
//! stale entry) fails; the second checks the table against the signatures.

use folio_syntax::signature::ArgKind;
use folio_syntax::sigtable::EntryKind;
use folio_syntax::SignatureTable;
use std::collections::BTreeSet;

/// `(name, mandatory arguments read by the arm)`.
#[rustfmt::skip]
const ARITY: &[(&str, usize)] = &[
    // ---- Builder::command ----
    ("ldots", 0), ("dots", 0), ("dotsc", 0), ("dotso", 0), ("hdots", 0),
    ("mathellipsis", 0), ("cdots", 0), ("dotsb", 0), ("dotsm", 0), ("dotsi", 0),
    // [o] {num} {den}
    ("cfrac", 2),
    ("nicefrac", 2), ("and", 0),
    ("frac", 2), ("dfrac", 2), ("tfrac", 2), ("binom", 2), ("dbinom", 2), ("tbinom", 2),
    ("genfrac", 6),
    ("substack", 1),
    ("sqrt", 1), ("sqrtsign", 1),
    ("displaystyle", 0), ("textstyle", 0), ("scriptstyle", 0), ("scriptscriptstyle", 0),
    ("mathchoice", 4),
    ("mathrm", 1), ("mathbf", 1), ("mathit", 1), ("mathsf", 1), ("mathtt", 1),
    ("mathcal", 1), ("mathnormal", 1), ("mathbb", 1), ("mathfrak", 1), ("mathscr", 1),
    ("Bbb", 1), ("frak", 1), ("bold", 1), ("mathbbm", 1),
    ("rm", 0), ("bf", 0), ("it", 0), ("sf", 0), ("tt", 0), ("cal", 0), ("mit", 0),
    ("ensuremath", 1),
    ("boldsymbol", 1), ("bm", 1), ("pmb", 1),
    ("strut", 0),
    ("operatorname", 1), ("operatornamewithlimits", 1),
    ("mathop", 1), ("mathbin", 1), ("mathrel", 1), ("mathopen", 1), ("mathclose", 1),
    ("mathpunct", 1), ("mathord", 1), ("mathinner", 1),
    ("limits", 0), ("nolimits", 0), ("displaylimits", 0),
    ("overline", 1), ("underline", 1), ("widehat", 1), ("widetilde", 1),
    ("overrightarrow", 1), ("overleftarrow", 1), ("overleftrightarrow", 1),
    ("underrightarrow", 1), ("underleftarrow", 1), ("underleftrightarrow", 1),
    ("xrightarrow", 1), ("xleftarrow", 1), ("xleftrightarrow", 1), ("xRightarrow", 1),
    ("xLeftarrow", 1), ("xLeftrightarrow", 1), ("xmapsto", 1),
    // {pre} {post} {op}
    ("sideset", 3),
    ("dddot", 1), ("ddddot", 1),
    ("overbrace", 1), ("underbrace", 1),
    ("overset", 2), ("underset", 2), ("stackrel", 2),
    ("big", 1), ("Big", 1), ("bigg", 1), ("Bigg", 1), ("bigl", 1), ("Bigl", 1),
    ("biggl", 1), ("Biggl", 1), ("bigr", 1), ("Bigr", 1), ("biggr", 1), ("Biggr", 1),
    ("bigm", 1), ("Bigm", 1), ("biggm", 1), ("Biggm", 1),
    (",", 0), ("thinspace", 0), (":", 0), (">", 0), ("medspace", 0), (";", 0),
    ("thickspace", 0), ("!", 0), ("negthinspace", 0), ("negmedspace", 0),
    ("negthickspace", 0), ("quad", 0), ("qquad", 0), ("enspace", 0), ("enskip", 0),
    (" ", 0), ("space", 0), ("nobreakspace", 0),
    ("/", 0), ("@", 0), ("-", 0), ("relax", 0), ("protect", 0), ("nolinebreak", 0),
    ("m@th", 0), ("allowdisplaybreaks", 0), ("displaybreak", 0), ("boldmath", 0),
    ("unboldmath", 0), ("normalfont", 0),
    ("nobreak", 0), ("allowbreak", 0), ("nonscript", 0),
    // the dimension or glue is scanned from the following items, as TeX does
    ("kern", 0), ("hskip", 0), ("mkern", 0), ("mskip", 0),
    ("hspace", 1), ("mspace", 1), ("vspace", 1),
    ("hfill", 0), ("hfil", 0), ("hss", 0),
    ("phantom", 1), ("hphantom", 1), ("vphantom", 1),
    ("smash", 1),
    ("mathllap", 1), ("mathrlap", 1), ("mathclap", 1), ("clap", 1), ("llap", 1),
    ("rlap", 1),
    ("boxed", 1),
    ("text", 1), ("textnormal", 1), ("textrm", 1), ("textbf", 1), ("textit", 1),
    ("textsf", 1), ("texttt", 1), ("textsl", 1), ("textsc", 1), ("textup", 1),
    ("textmd", 1), ("emph", 1), ("intertext", 1),
    ("mbox", 1), ("hbox", 1), ("makebox", 1), ("fbox", 1), ("framebox", 1),
    ("xymatrix", 1), ("vcenter", 1),
    // xy-pic declarations in a formula (no output)
    ("uppercurveobject", 1), ("lowercurveobject", 1), ("twocellhead", 1), ("twocelltail", 1),
    ("entrymodifiers", 1), ("SelectTips", 2), ("UseAllTwocells", 0), ("UseTwocells", 0),
    ("raisebox", 2), ("parbox", 2), ("rule", 2), ("resizebox", 3), ("scalebox", 2),
    ("rotatebox", 2), ("colorbox", 2), ("fcolorbox", 3),
    ("tag", 1), ("notag", 0), ("nonumber", 0), ("label", 1), ("qedhere", 0),
    ("xspace", 0), ("noalign", 1),
    ("pmod", 1), ("pod", 1), ("mod", 1),
];

/// Names handled by `composite` (all take no arguments); parsed, not listed.
fn composite_names() -> BTreeSet<String> {
    arm_names("fn composite(")
}

/// String literals in the top-level arm patterns of the first `match name {` after
/// `fn_sig` in build.rs (arms at 12 spaces of indentation; nested matches are deeper).
fn arm_names(fn_sig: &str) -> BTreeSet<String> {
    let src = include_str!("../build.rs");
    let start = src.find(fn_sig).expect("dispatch function exists");
    let body = &src[start..];
    let m = body
        .find("        match name {\n")
        .expect("`match name` in dispatch");
    let mut names = BTreeSet::new();
    for line in body[m..].lines().skip(1) {
        if line.starts_with("        }") {
            break; // end of the match
        }
        // Pattern lines: `"a" | "b" => ...` or a continuation `| "c"`. Arm bodies and
        // nested matches are indented deeper.
        let Some(rest) = line.strip_prefix("            ") else {
            continue;
        };
        if !(rest.starts_with('"') || rest.starts_with("| \"")) {
            continue;
        }
        let pat = rest.split("=>").next().unwrap_or(rest);
        let pat = pat.split(" if ").next().unwrap_or(pat);
        for (k, lit) in pat.split('"').enumerate() {
            if k % 2 == 1 {
                names.insert(lit.to_owned());
            }
        }
    }
    names
}

#[test]
fn table_matches_the_dispatch() {
    let table: BTreeSet<String> = ARITY.iter().map(|(n, _)| (*n).to_owned()).collect();
    assert_eq!(table.len(), ARITY.len(), "duplicate names in ARITY");
    let dispatch = arm_names("    fn command(\n");
    assert!(dispatch.len() > 100, "parsed only {} names", dispatch.len());
    let missing: Vec<_> = dispatch.difference(&table).collect();
    let stale: Vec<_> = table.difference(&dispatch).collect();
    assert!(
        missing.is_empty() && stale.is_empty(),
        "Builder::command arms vs ARITY: missing {missing:?}, stale {stale:?}"
    );
    assert!(composite_names().len() > 30);
}

/// Names the builder handles that come from packages without a `.sig` file. They
/// parse as unknown commands (greedy, SPEC §3.3), which suits a one-argument command.
const NO_SIG_FILE: &[(&str, &str)] = &[("mathscr", "mathrsfs / euscript")];

/// The packages whose math commands the builder implements.
fn math_signatures() -> SignatureTable {
    let mut t = SignatureTable::kernel();
    for p in [
        "amsmath",
        "amssymb",
        "amsfonts",
        "mathtools",
        "bbm",
        "graphicx",
        "xcolor",
        "bm",
        "amsthm",
        "revtex4-2",
        "xspace",
        "nicefrac",
        "xy",
    ] {
        assert!(t.load_package(p), "{p}.sig loads");
    }
    t
}

/// Mandatory arguments in a signature (`m` and required delimited `r`).
fn mandatory(sig: &folio_syntax::Signature) -> usize {
    sig.args
        .iter()
        .filter(|a| {
            matches!(
                a.kind,
                ArgKind::Mandatory | ArgKind::Delimited { required: true, .. }
            )
        })
        .count()
}

// SPEC §3.2, §6.5: every name the math builder handles has a signature with the
// argument count the builder reads.
#[test]
fn s6_5_dispatch_names_have_matching_signatures() {
    let t = math_signatures();
    let mut problems = Vec::new();
    let composite = composite_names();
    let all = ARITY
        .iter()
        .map(|&(n, a)| (n.to_owned(), a))
        .chain(composite.into_iter().map(|n| (n, 0)))
        .collect::<std::collections::BTreeMap<_, _>>();
    for (name, arity) in all {
        if NO_SIG_FILE.iter().any(|(n, _)| *n == name) {
            assert!(
                t.command(&name).is_none(),
                "\\{name} has a signature now: drop it from NO_SIG_FILE"
            );
            continue;
        }
        match t.command(&name) {
            Some(e) => {
                let got = match e.kind {
                    EntryKind::Command => mandatory(&e.sig),
                    _ => 0,
                };
                if got != arity {
                    problems.push(format!("\\{name}: .sig has {got}, builder reads {arity}"));
                }
            }
            None => problems.push(format!("\\{name}: no signature (builder reads {arity})")),
        }
    }
    assert!(
        problems.is_empty(),
        "{} mismatches:\n{}",
        problems.len(),
        problems.join("\n")
    );
}
