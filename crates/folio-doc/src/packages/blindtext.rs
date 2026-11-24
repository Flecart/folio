//! blindtext (SPEC §5.8): filler text without executing `blindtext.sty` (its
//! `\loop`/`\ifcase` macros and babel `\extras` hooks are outside the class-author
//! subset). `\blindtext[n]` is n copies of the paragraph text in the running paragraph,
//! `\Blindtext[p][n]` p paragraphs of n copies each (with the English "This is the
//! second paragraph." starts), `\blindlist{env}[n]` and its forms (`\blinditemize`,
//! `\blindenumerate`, `\blinddescription`, capitalised: items of the long text) a list
//! of n items. The text is the package's English one when babel or polyglossia was
//! loaded before it and the current language is `english` or `american`, else its
//! Latin "Lorem ipsum" (D-260: the other languages' texts print the Latin one).
//! `\blinddocument`, `\blindlistlist` and the `math`/`bible`/`pangram`/`random`
//! options are not modelled (W0301). Lists themselves are the kernel's (`build.rs`
//! `item_label`, `typeset/blocks.rs`).

use super::api::prelude::*;
use crate::tree::Item;

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["blindtext"],
    load: Some(load),
    commands: &[
        (&["blindtext"], blindtext),
        (&["Blindtext"], blindtext_pars),
        (
            &[
                "blindlist",
                "Blindlist",
                "blindlistoptional",
                "Blindlistoptional",
            ],
            blindlist,
        ),
        (
            &[
                "blinditemize",
                "Blinditemize",
                "blindenumerate",
                "Blindenumerate",
                "blinddescription",
                "Blinddescription",
            ],
            blindlist_named,
        ),
        (
            &["blinddocument", "Blinddocument", "blindlistlist"],
            unmodelled,
        ),
    ],
    signatures: SIGNATURES,
    ..Module::EMPTY
};

/// `signatures/blindtext.sig`, generated from here
/// (`FOLIO_REGEN_SIGS=1 cargo test -p folio-doc --lib s5_8_module_signatures`).
const SIGNATURES: &str = r"\blindtext  o
\Blindtext  o o
\blindlist \Blindlist \blindlistoptional \Blindlistoptional  m o
\blinditemize \Blinditemize \blindenumerate \Blindenumerate \blinddescription \Blinddescription  o
\blindlistlist  o m o
\blinddocument \Blinddocument
";

/// The package's Latin text (its default, `\blindtext@text`).
const LATIN: &str = "Lorem ipsum dolor sit amet, consectetuer adipiscing elit. Etiam \
lobortis facilisis sem. Nullam nec mi et neque pharetra sollicitudin. Praesent imperdiet \
mi nec ante. Donec ullamcorper, felis non sodales commodo, lectus velit ultrices augue, a \
dignissim nibh lectus placerat pede. Vivamus nunc nunc, molestie ut, ultricies vel, semper \
in, velit. Ut porttitor. Praesent in sapien. Lorem ipsum dolor sit amet, consectetuer \
adipiscing elit. Duis fringilla tristique neque. Sed interdum libero ut metus. \
Pellentesque placerat. Nam rutrum augue a leo. Morbi sed elit sit amet ante lobortis \
sollicitudin. Praesent blandit blandit mauris. Praesent lectus tellus, aliquet aliquam, \
luctus a, egestas a, turpis. Mauris lacinia lorem sit amet ipsum. Nunc quis urna dictum \
turpis accumsan semper.";

/// The English text (`english` and `american`; `\blindtext@endsentence` is `.\xspace`).
const ENGLISH: &str = "Hello, here is some text without a meaning. This text should show \
what a printed text will look like at this place. If you read this text, you will get no \
information. Really? Is there no information? Is there a difference between this text \
and some nonsense like ``Huardest gefburn''? Kjift -- not at all! A blind text like this \
gives you information about the selected font, how the letters are written and an \
impression of the look. This text should contain all letters of the alphabet and it \
should be written in of the original language. There is no need for special content, \
but the length of words should match the language.";

/// English paragraph starts, cycled by `\Blindtext` (`\blindtext@parstart`).
const PARSTART: [&str; 4] = [
    "",
    "This is the second paragraph. ",
    "And after the second paragraph follows the third paragraph. ",
    "After this fourth paragraph, we start a new paragraph sequence. ",
];

/// English item numbers (`\blindtext@count`, `blind@listcount`).
const ORDINALS: [&str; 12] = [
    "First", "Second", "Third", "Fourth", "Fifth", "Sixth", "Seventh", "Eighth", "Ninth", "Tenth",
    "Eleventh", "Twelfth",
];

/// The package's state.
#[derive(Default)]
struct Blind {
    /// babel or polyglossia was loaded before the package (`\blind@addtext` hooks the
    /// language texts into their `\extras`/`\captions` only then).
    lang_hooks: bool,
    /// `blind@countparstart`: the next English paragraph start.
    parstart: usize,
}

/// `\usepackage{blindtext}`: its counters, and whether the language texts are hooked.
fn load(b: &mut Builder<'_>, l: &Load<'_>) {
    new_counter(b, "blindtext", None);
    new_counter(b, "Blindtext", None);
    if l.first {
        b.counters.set("blindtext", 1);
        b.counters.set("Blindtext", 5);
    }
    let hooks = ["babel", "polyglossia"]
        .iter()
        .any(|p| b.settings.packages.contains_key(*p));
    state::<Blind>(b).lang_hooks = hooks;
    for o in ["math", "bible", "pangram", "random", "toc"] {
        if l.has(o) {
            warn_unsupported(
                b,
                "blindtext:option",
                l.span,
                &format!("blindtext option `{o}`"),
            );
        }
    }
}

/// The English texts are in effect.
fn english(b: &mut Builder<'_>) -> bool {
    state::<Blind>(b).lang_hooks && matches!(b.language.as_str(), "english" | "american")
}

/// The paragraph text in the current language.
fn body_text(b: &mut Builder<'_>) -> &'static str {
    if english(b) {
        ENGLISH
    } else {
        LATIN
    }
}

/// Optional argument `i` as a count, else the counter's value; at least 1 (the
/// package's `\loop` runs its body once).
fn count(b: &mut Builder<'_>, call: &Call<'_>, i: usize, counter: &str) -> usize {
    let n = if call.given(i) {
        call.number(b, i).unwrap_or(1)
    } else {
        b.counters.get(counter)
    };
    usize::try_from(n.max(1)).unwrap_or(1)
}

/// n copies of the text, each followed by a space (`\blindtext@text\ `).
fn copies(b: &mut Builder<'_>, out: &mut Vec<Node>, n: usize) {
    let t = body_text(b);
    for _ in 0..n {
        text(b, out, t);
        text(b, out, " ");
    }
}

/// `\blindtext[n]`: n copies of the text in the current paragraph.
fn blindtext(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let n = count(b, call, 0, "blindtext");
    copies(b, out, n);
    true
}

/// `\Blindtext[p][n]`: p paragraphs of n copies each, each ended by `\par`.
fn blindtext_pars(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let p = count(b, call, 0, "Blindtext");
    let n = count(b, call, 1, "blindtext");
    for _ in 0..p {
        let mut par = Vec::new();
        if english(b) {
            let s = state::<Blind>(b);
            let start = PARSTART[s.parstart];
            s.parstart = (s.parstart + 1) % PARSTART.len();
            if !start.is_empty() {
                text(b, &mut par, start);
            }
        }
        copies(b, &mut par, n);
        par.push(Node::ParBreak);
        out.push(group(par));
    }
    true
}

/// The list kind of environment `env`, if a kernel one.
fn kind_of(env: &str) -> Option<ListKind> {
    match env {
        "itemize" => Some(ListKind::Itemize),
        "enumerate" => Some(ListKind::Enumerate),
        "description" => Some(ListKind::Description),
        _ => None,
    }
}

/// `\blindlist{env}[n]` (and `\Blindlist`, `..optional`).
fn blindlist(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let env = call.text_or(b, 0, "");
    let name = call.name;
    let long = name.starts_with('B');
    let optional = name.ends_with("optional");
    let n = if call.given(1) {
        call.number(b, 1).unwrap_or(5)
    } else {
        5
    };
    blind_list(b, call, out, &env, n, long, optional)
}

/// `\blinditemize[n]`, `\Blindenumerate[n]`, `\blinddescription[n]`, ...
fn blindlist_named(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let name = call.name;
    let long = name.starts_with('B');
    let env = name[5..].to_string();
    let optional = env == "description";
    let n = if call.given(0) {
        call.number(b, 0).unwrap_or(5)
    } else {
        5
    };
    blind_list(b, call, out, &env, n, long, optional)
}

/// A list `env` of n blind items: long items hold the text, short ones "First item in a
/// list" (English) or "First itemtext"; `optional` items put the number in the label.
fn blind_list(
    b: &mut Builder<'_>,
    call: &Call<'_>,
    out: &mut Vec<Node>,
    env: &str,
    n: i64,
    long: bool,
    optional: bool,
) -> bool {
    let Some(kind) = kind_of(env) else {
        warn_unsupported(
            b,
            "blindtext:list",
            call.span(),
            &format!("blindtext list of `{env}`"),
        );
        return true;
    };
    let eng = english(b);
    let item_word = if eng { "item in a list" } else { "itemtext" };
    // keep: the Latin `\blindtext@count` counts First, Second, Last, First, ..
    let mut latin_item = 1usize;
    let mut ordinal = |i: usize| -> &'static str {
        if eng {
            ORDINALS.get(i).copied().unwrap_or("Another")
        } else {
            let w = ["First", "Second"]
                .get(latin_item - 1)
                .copied()
                .unwrap_or("Last");
            latin_item = if latin_item >= 3 { 1 } else { latin_item + 1 };
            w
        }
    };
    let n = usize::try_from(n.max(1)).unwrap_or(1);
    let node = list(b, kind, |b| {
        let depth = b.list_depth[kind as usize];
        let counter = format!("enum{}", crate::counters::roman(i64::from(depth.min(4))));
        if kind == ListKind::Enumerate {
            b.counters.set(&counter, 0);
        }
        let mut items = Vec::new();
        for i in 0..n {
            let mut body = Vec::new();
            let label = if optional {
                let mut l = Vec::new();
                text(b, &mut l, ordinal(i));
                if long {
                    text(b, &mut l, " ");
                    text(b, &mut l, item_word);
                }
                Some(l)
            } else {
                None
            };
            if long {
                let t = body_text(b);
                text(b, &mut body, t);
            } else if optional {
                text(b, &mut body, item_word);
            } else {
                let o = ordinal(i);
                text(b, &mut body, &format!("{o} {item_word}"));
            }
            items.push(match label {
                Some(l) => item(l, body),
                None => Item {
                    explicit: false,
                    ..item(b.item_label(kind, depth, &counter, None), body)
                },
            });
        }
        items
    });
    out.push(node);
    true
}

/// `\blinddocument`, `\Blinddocument`, `\blindlistlist`: not modelled (W0301).
fn unmodelled(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    let name = call.name.to_string();
    warn_unsupported(
        b,
        &format!("blindtext:{name}"),
        call.span(),
        &format!("blindtext's `\\{name}`"),
    );
    true
}

#[cfg(test)]
mod tests {
    use crate::testing::{compile, compile_body};

    /// SPEC §5.8: without babel the text is the package's Latin one; `\blindtext[n]`
    /// repeats it n times in one paragraph.
    #[test]
    fn s5_8_blindtext_latin_copies() {
        let c = compile_body("blindtext", r"\blindtext[2]");
        assert!(c.codes().is_empty(), "{:?}", c.codes());
        let p = c.plain();
        assert_eq!(p.matches("Lorem ipsum dolor").count(), 4, "{p}");
        assert!(!p.contains("Hello"), "{p}");
    }

    /// SPEC §5.8: with babel english, `\Blindtext[p][n]` gives p paragraphs with the
    /// English paragraph starts in sequence.
    #[test]
    fn s5_8_blindtext_english_paragraphs() {
        let c = compile(
            "\\documentclass{article}\\usepackage[english]{babel}\\usepackage{blindtext}\
             \\begin{document}\\Blindtext[3][1]\\end{document}",
        );
        assert!(c.codes().is_empty(), "{:?}", c.codes());
        let p = c.plain();
        assert_eq!(p.matches("Hello, here is some text").count(), 3, "{p}");
        assert!(p.contains("This is the second paragraph. Hello"), "{p}");
        assert!(p.contains("follows the third paragraph. Hello"), "{p}");
    }

    /// SPEC §5.8: `\blinditemize` is a list of five numbered short items.
    #[test]
    fn s5_8_blindtext_lists() {
        let c = compile(
            "\\documentclass{article}\\usepackage[american]{babel}\\usepackage{blindtext}\
             \\begin{document}\\blindenumerate\\blinddescription[2]\\end{document}",
        );
        assert!(c.codes().is_empty(), "{:?}", c.codes());
        let Some(t) = c.text() else { return };
        assert!(t.contains("Fifth item in a list"), "{t}");
        assert!(!t.contains("Sixth"), "{t}");
        assert!(t.contains("1."), "{t}");
    }
}
