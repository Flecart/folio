# Writing a folio package (the package-author guide)

A LaTeX package in folio is one Rust file in `crates/folio-doc/src/packages/`, written
against a small facade, `packages/api.rs`. You do not need to read the builder
(`build.rs`) or the typesetter to add one. Decisions: ADR-0008 (the registry) and
ADR-0016 (this API). The normative behaviour is SPEC §5.8.

## Start

```sh
cargo xtask new-package dirtytalk
```

This writes everything a package needs and prints the next steps:

| what | where |
|---|---|
| the module: `//!` header, `MODULE`, `SIGNATURES`, an example handler, a spec test | `crates/folio-doc/src/packages/dirtytalk.rs` |
| its `mod` line and `MODULES` entry | `crates/folio-doc/src/packages/mod.rs` |
| the manifest row (identity: name, `.sig`, requirements) | `crates/folio-syntax/src/manifest.rs` |
| the signature file, generated from `SIGNATURES` | `crates/folio-syntax/signatures/dirtytalk.sig` |
| a golden document and its test line | `crates/folio-doc/tests/golden/pkg_dirtytalk.tex`, `tests/golden.rs` |

You then edit only the module file (and the golden document). If the manifest already
lists the package (it has a `.sig` but no module), its row is kept and the module
starts from the `.sig` text.

The loop:

```sh
FOLIO_REGEN_SIGS=1 cargo test -p folio-doc --lib s5_8_module_signatures  # after editing SIGNATURES
cargo test -p folio-doc --lib dirtytalk                                  # the module's spec tests
INSTA_UPDATE=always cargo test -p folio-doc --test golden pkg_dirtytalk  # then review the snapshots
cargo xtask package-check dirtytalk        # golden document: folio vs pdflatex (needs TeX Live)
```

Finish with a line in `spec/SPEC.md` §5.8 (what folio models of the package) and
`cargo xtask codemap`.

## A complete example

`dirtytalk`'s `\say{text}` quotes its argument, with single quotes when nested; its
options set the quotes. All of it:

```rust
//! dirtytalk (SPEC §5.8): `\say{text}` quotes its argument, in double quotes, and in
//! single quotes inside another `\say`; the `left`, `right`, `leftsub` and `rightsub`
//! options replace them. The package-author guide's example (`docs/PACKAGES.md`).

use super::api::prelude::*;

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["dirtytalk"],
    load: Some(load),
    commands: &[(&["say"], say)],
    signatures: SIGNATURES,
    ..Module::EMPTY
};

/// `signatures/dirtytalk.sig`, generated from here (ADR-0016).
const SIGNATURES: &str = r"\say  m @targ=all
";

/// The quotes (outer left/right, inner left/right) and the nesting depth.
#[derive(Default)]
struct Quotes {
    marks: Option<[String; 4]>,
    depth: u32,
}

/// The package's quotes: TeX's quote ligatures.
const DEFAULT: [&str; 4] = ["``", "''", "`", "'"];

/// `\usepackage[left=..,right=..,leftsub=..,rightsub=..]{dirtytalk}`.
fn load(b: &mut Builder<'_>, l: &Load<'_>) {
    let opt = |k: &str, d: &str| {
        l.value(k)
            .filter(|v| !v.is_empty())
            .unwrap_or(d)
            .to_string()
    };
    state::<Quotes>(b).marks = Some([
        opt("left", DEFAULT[0]),
        opt("right", DEFAULT[1]),
        opt("leftsub", DEFAULT[2]),
        opt("rightsub", DEFAULT[3]),
    ]);
}

/// `\say{text}`.
fn say(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let s = state::<Quotes>(b);
    let marks = s
        .marks
        .clone()
        .unwrap_or_else(|| DEFAULT.map(str::to_string));
    let (open, close) = if s.depth == 0 {
        (&marks[0], &marks[1])
    } else {
        (&marks[2], &marks[3])
    };
    s.depth += 1;
    let body = call.content(b, 0);
    state::<Quotes>(b).depth -= 1;
    text(b, out, open);
    out.extend(body);
    text(b, out, close);
    true
}

#[cfg(test)]
mod tests {
    use crate::testing::{compile, compile_body};

    /// SPEC §5.8: double quotes outside, single quotes inside a nested `\say`.
    #[test]
    fn s5_8_dirtytalk_nests() {
        let c = compile_body("dirtytalk", r"\say{a \say{b} c}");
        assert!(c.codes().is_empty(), "{:?}", c.codes());
        assert_eq!(c.plain(), "``a `b' c''");
    }

    /// SPEC §5.8: the options set the quotes.
    #[test]
    fn s5_8_dirtytalk_options() {
        let c = compile(
            "\\documentclass{article}\\usepackage[left=<<,right=>>]{dirtytalk}\
             \\begin{document}\\say{x}\\end{document}",
        );
        assert_eq!(c.plain(), "<<x>>");
    }
}
```

This is `packages/dirtytalk.rs` as it is (with its golden document `pkg_dirtytalk.tex`, 4 places in all); a larger module on the same
surface is `packages/natbib.rs`/`cleveref.rs` (moved out of the kernel).

## The API in one page

`use super::api::prelude::*;` brings in everything below, plus `Builder`, `Node`,
`FontDecl`, `Series`, `Shape`, `LengthExpr`, `RefKind`, `BoxKind`, `Item`, `ListKind`,
`ArgShape`, `Span` and `codes`. Every item has rustdoc (`cargo doc -p folio-doc
--document-private-items --open`, module `packages::api`).

**Declaring** (`Module`, `packages/mod.rs`): `packages` (the manifest names it
implements), `load` (the `\usepackage` hook), `commands` and `environments` (name
tables → handlers), `preludes`, `signatures`; `..Module::EMPTY` for the rest. A handler
is `fn(&mut Builder, &Call, &mut Vec<Node>) -> bool`: push output to `out`, return
`true`; `false` passes the command on to the next module that claims it, then to the
kernel. Environments get an `EnvCall`.

**Arguments**, by signature position (`s o m` → 0, 1, 2), on `Call` and `EnvCall`:

| call | gives |
|---|---|
| `call.star(i)` | a set `*` (or `t<c>`) flag |
| `call.given(i)` | the argument was written (optional ones) |
| `call.text(b, i)` / `text_or(b, i, "d")` | plain text, trimmed (`None`: absent) |
| `call.source(b, i)` | its LaTeX source (keys, code) |
| `call.content(b, i)` | typeset content (`Vec<Node>`), converted now |
| `call.length(b, i)` | a `LengthExpr` (`2cm`, `.5\textwidth`), evaluated at typesetting (`dims.rs`) |
| `call.number(b, i)` | an integer |
| `call.keys(b, i)` | a comma list (`\cite{a,b}`) |
| `call.keyval(b, i)` | `key=value` pairs (`keyval.rs`) |
| `call.color(b, i)` | an xcolor colour, warning once if it cannot be evaluated |
| `call.last_required()`, `call.args()`, `call.arg(i)`, `call.span()`, `call.name` | the raw view |
| `env.body(b)` | an environment's body, converted |

**Options** (`load`): `l.has("opt")`, `l.value("key")` (`Some("")` for a bare key),
`l.options`, `l.first` (first load).

**Output**: push `Node`s. Constructors: `words("a b")`, `text(b, out, "s")` (as the
kernel adds characters), `styled(decl, body)` (`{\bfseries ..}`), `text_font(decl,
body)` (`\textbf{..}`, with the italic correction), `group(body)`, `hspace(len, star)`,
`vspace(len, star)`, `kern(len)`, `footnote(b, body)`, `reference(kind, keys, text)`,
`cite(b, call)`, `label(b, key, span)`, `list(b, kind, |b| items)`. Lower everything to
these and the other existing `Node`s (`tree.rs`); a new tree node is a core change.

**Numbering**: `new_counter(b, name, within)`, `refstep(b, counter, name)` (returns the
anchor to output as `Node::Anchor`; the next `label` binds to it), `the(b, counter)`.

**Diagnostics**: `warn_unsupported(b, "pkg:feature", span, msg)` (W0301, once per key:
for what the module leaves out), `warn(b, codes::X, span, msg)` (any registered code;
a new code is a line in `folio-diag/src/codes.rs`).

**State**: `state::<T>(b)` is this document's `T` (any `Default + 'static` type),
created on first use. Keep it in your module; nothing central changes.

**Whole-document scans**: `find_commands(b, &["acro"])` lists every use of those
commands (after expansion), for a package that needs a definition made later in the
document (LaTeX's second run); `call_of(b, id, cmd)` gives a hit the `Call` accessors.
It walks the whole AST, so call it once and keep the result in `state`.

**TeX instead of Rust**: put the package's plain macros in `preludes`, a list of
(package, TeX source):

```rust
preludes: &[("mypkg", r"\newcommand*{\mypkgfont}[1]{#1}
\newcommand{\mypkgextra}[1]{#1}")],
```

Each is spliced after the package's `\usepackage` (once, in every splice mode, and
for the packages it `requires` too) as if it were the package file, so
`\newcommand`, `\newenvironment`, `\DeclareOption` + `\ProcessOptions`, `\newif`,
`@` in names all work (the class-author subset, SPEC §5.8), and documents can
redefine what it defines. Commands defined there need no `SIGNATURES` line and no
handler; they must not also be in the module's `commands` (the expander replaces
them before the builder sees them). Prefer a prelude for anything a macro
expresses (`packages/algorithmic/` builds algpseudocode's keywords this way over
native primitives); write a handler when the output needs numbering, state, lookups
or a layout the macros cannot give.

**Signatures**: `SIGNATURES` is the package's `.sig` text: one line per command
(`\a \b  s o m @targ=all`) or environment (`{env}  o m`), xparse argument letters and
flags (`folio-syntax/src/sigtable.rs` lists them). Every command a handler claims
needs a signature, or the parser does not know its arguments; a test
(`s5_8_module_commands_have_signatures`) checks this, and another
(`s5_8_module_signatures_are_generated`) that the `.sig` file is current.

## Tests

`crate::testing` compiles a snippet as the CLI does (the splice with your `preludes`,
expansion, build; layout on demand) without the file system:

```rust
let c = crate::testing::compile_body("dirtytalk", r"\say{a \say{b} c}");
assert!(c.codes().is_empty());                  // diagnostics
assert_eq!(c.plain(), "``a `b' c''");           // the tree's text
assert!(c.tree().contains("Text"));             // the tree dump (golden format)
if let Some(t) = c.text() { assert!(t.contains("a"), "{t}"); }  // the laid-out text
```

`compile(src)` takes a whole document (for options). `text()`/`lines()`/`pages()` are
`None` (a skip) without the TeX fonts, and a failure under `FOLIO_REQUIRE_TEXLIVE=1`.
Test names start with `s5_8_` (spec coverage). The golden document is the regression
guard; `cargo xtask package-check <name>` compares it with pdflatex (pages and word
similarity, as `cargo xtask conform` measures).

## What goes in a package, what in core

A package module owns its commands, environments, options, state, macros and
signatures, and lowers them to existing tree nodes. Core (`build.rs`, `tree.rs`, the
typesetter, `folio-layout`) changes when:

- the output needs a **layout the existing nodes cannot express**: a new `Node` with
  its typesetter arm (`typeset.rs` in a module directory, mounted with `#[path]` in
  `typeset/mod.rs`, ADR-0008), never a new layout-IR variant (ADR-0006);
- the package changes **kernel behaviour** (sectioning, floats, page building, the
  `tabular` arm): extend the kernel, or add a hook there, in its zone;
- the facade lacks something two modules need: add a thin, documented item to
  `api.rs` (it must not allocate or look up more than the call it wraps).

Rules that still hold: kernel names are not claimed by modules (a test checks), handlers
return `false` for what they do not handle, unsupported parts warn with
`warn_unsupported`, and private papers never become test documents.

## Speed

Dispatch is a hash lookup per command name, then a plain `fn` call; the facade adds
nothing (its items are inlined wrappers). `state` is a scan of a short vector of type
ids. A prelude is parsed once per document, like a package file. `find_commands` walks
the AST: once per document, not per call.
