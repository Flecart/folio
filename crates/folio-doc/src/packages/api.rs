//! The package-author API (SPEC §5.8, ADR-0016): the narrow, documented surface a
//! package module needs, so that a package can be written knowing only this file and
//! `docs/PACKAGES.md`. A module starts with `use super::api::prelude::*;`.
//!
//! It is a facade over the builder, not a second core: every item is a thin, inlined
//! wrapper over what `build.rs` already does (no allocation or lookup beyond the
//! wrapped call). What it offers:
//!
//! - **arguments** of a [`Call`] or [`EnvCall`], by signature position (`s o m` →
//!   0, 1, 2): [`Call::star`], [`Call::given`], [`Call::text`], [`Call::content`],
//!   [`Call::length`], [`Call::number`], [`Call::keys`], [`Call::keyval`],
//!   [`Call::color`], and [`EnvCall::body`] for an environment's body;
//! - **package options** at `\usepackage`: [`Load::has`], [`Load::value`];
//! - **output**: plain constructors of existing tree nodes ([`words`], [`text`],
//!   [`styled`], [`text_font`], [`group`], [`hspace`], [`vspace`], [`kern`],
//!   [`footnote`], [`reference`], [`cite`], [`label`], [`list`]);
//! - **numbering**: [`new_counter`], [`refstep`], [`the`];
//! - **diagnostics**: [`warn_unsupported`] (W0301 once per key), [`warn`];
//! - **typed per-package state** without editing a central struct: [`state`];
//! - **whole-document scans** for packages that need a definition before its use (as
//!   LaTeX's second run would give): [`find_commands`].
//!
//! The declaration side is [`Module`] itself: `preludes` (TeX source spliced after the
//! package's `\usepackage`, for the commands that are plain macros) and `signatures`
//! (the package's signature file, generated from the module). The builder (`b`) stays
//! reachable for what the facade does not cover; reaching into it is the escape hatch,
//! and a sign the facade should grow (ADR-0016).

// The facade is the whole surface a module may use; not every item has a user yet.
#![allow(dead_code)]

use crate::build::Builder;
use crate::tree::{Item, LengthExpr, ListKind, ListOpts, Node, RefKind};
use folio_diag::{Code, Diagnostic, Span};
use folio_syntax::ast::{Arg, ArgShape, ArgValue, Command};
use folio_syntax::{NodeId, NodeKind};
use std::any::{Any, TypeId};

use super::{Call, EnvCall, Load};

/// Everything a package module imports: `use super::api::prelude::*;` (or
/// `use crate::packages::api::prelude::*;` from a module directory's `build.rs`).
#[allow(unused_imports)] // the whole surface, whether or not today's modules use each item
pub(crate) mod prelude {
    pub(crate) use super::super::{ignore, Call, CmdFn, EnvCall, EnvFn, Load, LoadFn, Module};
    pub(crate) use super::{
        call_of, capitalize, cite, find_commands, footnote, group, hspace, item, kern, label, list,
        mbox, new_counter, plain, reference, refstep, state, styled, text, text_font, the, vspace,
        warn, warn_unsupported, words,
    };
    pub(crate) use crate::build::Builder;
    pub(crate) use crate::tree::{
        BoxKind, FontDecl, Item, LengthExpr, ListKind, Node, RefKind, Series, Shape,
    };
    pub(crate) use folio_diag::{codes, Span};
    pub(crate) use folio_syntax::ast::{Arg, ArgShape, ArgValue};
}

// ------------------------------------------------------------------- arguments

/// Argument `i` of `args`, by signature position.
#[inline]
fn nth(args: &[Arg], i: usize) -> Option<&Arg> {
    args.get(i)
}

/// `true` if the argument is a present `*` (or `t<c>` token) flag.
#[inline]
fn is_star(a: Option<&Arg>) -> bool {
    matches!(a.map(|a| &a.value), Some(ArgValue::Bool(true)))
}

/// `true` if the argument was written (an optional argument that is not
/// [`ArgValue::Absent`], a flag that is set).
#[inline]
fn is_given(a: Option<&Arg>) -> bool {
    match a.map(|a| &a.value) {
        None | Some(ArgValue::Absent | ArgValue::Bool(false)) => false,
        Some(_) => true,
    }
}

/// The methods shared by [`Call`] and [`EnvCall`], over their argument list.
macro_rules! arg_methods {
    () => {
        /// Argument `i`, numbered as the signature declares them (`s o m`: the star is
        /// 0, the optional argument 1, the mandatory one 2).
        #[inline]
        pub(crate) fn arg(&self, i: usize) -> Option<&Arg> {
            nth(self.args(), i)
        }

        /// `true` if argument `i` is a present `*` flag (`s`) or token flag (`t<c>`).
        #[inline]
        pub(crate) fn star(&self, i: usize) -> bool {
            is_star(self.arg(i))
        }

        /// `true` if argument `i` was written: an optional argument that is present, a
        /// flag that is set, any mandatory argument.
        #[inline]
        pub(crate) fn given(&self, i: usize) -> bool {
            is_given(self.arg(i))
        }

        /// Argument `i` as plain text (its characters, or its source when it holds
        /// commands), trimmed; `None` when it is absent or a flag.
        #[inline]
        pub(crate) fn text(&self, b: &Builder<'_>, i: usize) -> Option<String> {
            b.arg_text(self.arg(i))
        }

        /// [`Self::text`], or `default` when the argument is absent or empty.
        pub(crate) fn text_or(&self, b: &Builder<'_>, i: usize, default: &str) -> String {
            self.text(b, i)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| default.to_string())
        }

        /// Argument `i` as its LaTeX source, trimmed (for keys and code that must keep
        /// their commands); `None` when absent.
        #[inline]
        pub(crate) fn source(&self, b: &Builder<'_>, i: usize) -> Option<String> {
            b.arg_src(self.arg(i))
        }

        /// Argument `i` converted to document content (typeset material); empty when
        /// absent.
        #[inline]
        pub(crate) fn content(&self, b: &mut Builder<'_>, i: usize) -> Vec<Node> {
            b.conv_arg(self.arg(i))
        }

        /// Argument `i` as a length expression (`2cm`, `0.5\textwidth`, calc
        /// expressions), evaluated at typesetting time by `dims.rs` (SPEC §4.5); `None`
        /// when absent or empty.
        pub(crate) fn length(&self, b: &Builder<'_>, i: usize) -> Option<LengthExpr> {
            self.source(b, i).filter(|s| !s.is_empty()).map(LengthExpr)
        }

        /// Argument `i` as an integer (`\value{c}`, `\the\c` and arithmetic included,
        /// as `\setcounter` reads them); `None` when absent or not a number.
        pub(crate) fn number(&self, b: &Builder<'_>, i: usize) -> Option<i64> {
            let t = self.text(b, i)?;
            t.trim().parse().ok().or_else(|| b.eval_int(&t))
        }

        /// Argument `i` as a comma-separated list of keys (`\cite{a, b}`), each trimmed
        /// (as the kernel's `\cite` and `\ref` split them; an empty item stays).
        pub(crate) fn keys(&self, b: &Builder<'_>, i: usize) -> Vec<String> {
            self.text(b, i).map_or_else(Vec::new, |t| {
                t.split(',').map(|k| k.trim().to_string()).collect()
            })
        }

        /// Argument `i` as `key=value` pairs (`keyval.rs` rules; a key without `=` has
        /// an empty value).
        pub(crate) fn keyval(&self, b: &Builder<'_>, i: usize) -> Vec<(String, String)> {
            self.source(b, i)
                .map_or_else(Vec::new, |s| crate::keyval::pairs(&s))
        }

        /// Argument `i` as an xcolor colour expression (`red!50!black`), evaluated now
        /// against the document's colours (SPEC §5.9); a colour that cannot be evaluated
        /// warns once (W0301) and gives `None`.
        pub(crate) fn color(&self, b: &mut Builder<'_>, i: usize) -> Option<folio_layout::Color> {
            let spec = self.text(b, i).filter(|s| !s.trim().is_empty())?;
            if !b.settings.colors.loaded {
                b.settings.colors.load_options(&[]);
            }
            match b.settings.colors.eval(&spec) {
                Ok(c) => Some(c),
                Err(e) => {
                    let span = self.span();
                    b.warn_once(&format!("color:{spec}"), span, format!("{e}; ignored"));
                    None
                }
            }
        }

        /// The position of the last mandatory (`{..}`) argument.
        pub(crate) fn last_required(&self) -> Option<usize> {
            self.args()
                .iter()
                .rposition(|a| matches!(a.shape, ArgShape::Brace))
        }
    };
}

impl Call<'_> {
    /// The arguments, in signature order.
    #[inline]
    pub(crate) fn args(&self) -> &[Arg] {
        &self.cmd.args
    }

    /// The command's source span (for diagnostics).
    #[inline]
    pub(crate) fn span(&self) -> Span {
        self.span
    }

    arg_methods!();
}

impl EnvCall<'_> {
    /// The arguments after `\begin{name}`, in signature order.
    #[inline]
    pub(crate) fn args(&self) -> &[Arg] {
        &self.env.args
    }

    /// The span of `\begin{name}` (for diagnostics).
    #[inline]
    pub(crate) fn span(&self) -> Span {
        self.env.begin_span
    }

    /// The environment's body converted to document content.
    pub(crate) fn body(&self, b: &mut Builder<'_>) -> Vec<Node> {
        let mut out = Vec::new();
        b.list(&self.env.body, &mut out);
        out
    }

    /// The uses of the commands `names` directly in the body (not inside groups or
    /// arguments), in order, as [`call_of`] takes them: for an environment that is a
    /// list of definitions (`\begin{acronym}\acro..\end{acronym}`) rather than text.
    pub(crate) fn commands<'a>(
        &self,
        b: &Builder<'a>,
        names: &[&str],
    ) -> Vec<(NodeId, &'a Command)> {
        let ast = b.ast;
        self.env
            .body
            .iter()
            .filter_map(|&id| match ast.kind(id) {
                NodeKind::Command(c) if names.contains(&ast.str(c.name)) => Some((id, &**c)),
                _ => None,
            })
            .collect()
    }

    arg_methods!();
}

impl Load<'_> {
    /// `true` if the package was loaded with option `opt` (`\usepackage[opt]{..}`).
    pub(crate) fn has(&self, opt: &str) -> bool {
        self.options.iter().any(|o| o == opt)
    }

    /// The value of option `key=value`; `Some("")` for a bare `key`.
    pub(crate) fn value(&self, key: &str) -> Option<&str> {
        self.options.iter().find_map(|o| match o.split_once('=') {
            Some((k, v)) if k.trim() == key => Some(v.trim()),
            None if o.trim() == key => Some(""),
            _ => None,
        })
    }
}

// ---------------------------------------------------------------------- output

/// The nodes of a run of plain words (spaces between them become inter-word glue).
#[inline]
pub(crate) fn words(s: &str) -> Vec<Node> {
    crate::build::words_nodes(s)
}

/// Appends text to `out` as the kernel does for document characters (merged into the
/// previous text node; babel shorthands applied).
#[inline]
pub(crate) fn text(b: &mut Builder<'_>, out: &mut Vec<Node>, s: &str) {
    b.push_text(out, s);
}

/// `body` in a group under a font declaration (`{\bfseries ..}`).
pub(crate) fn styled(decl: crate::tree::FontDecl, body: Vec<Node>) -> Node {
    let mut g = Vec::with_capacity(body.len() + 1);
    g.push(Node::Font(decl));
    g.extend(body);
    Node::Group(g)
}

/// `body` as the kernel's `\textbf`/`\textit`/`\emph`/... set it: [`styled`] plus the
/// italic correction after italic and slanted text.
pub(crate) fn text_font(decl: crate::tree::FontDecl, body: Vec<Node>) -> Node {
    use crate::tree::{FontDecl, Shape};
    let ic = matches!(
        decl,
        FontDecl::Shape(Shape::Italic | Shape::Slanted) | FontDecl::Emph
    );
    let Node::Group(mut g) = styled(decl, body) else {
        unreachable!()
    };
    if ic {
        g.push(Node::ItalicCorr);
    }
    Node::Group(g)
}

/// A group (`{..}`: font and paragraph declarations inside stay inside).
#[inline]
pub(crate) fn group(body: Vec<Node>) -> Node {
    Node::Group(body)
}

/// `\hspace{len}` (`star`: `\hspace*`, kept at a line start).
#[inline]
pub(crate) fn hspace(len: &str, star: bool) -> Node {
    Node::HSpace {
        len: LengthExpr(len.to_string()),
        star,
    }
}

/// `\vspace{len}` (`star`: `\vspace*`, kept at a page top).
#[inline]
pub(crate) fn vspace(len: &str, star: bool) -> Node {
    Node::VSpace {
        len: LengthExpr(len.to_string()),
        star,
    }
}

/// `\kern len`: an unbreakable horizontal space.
#[inline]
pub(crate) fn kern(len: &str) -> Node {
    Node::Kern(LengthExpr(len.to_string()))
}

/// `\footnote{..}` with `body`, numbered as the kernel numbers it (`footnote`, or
/// `mpfootnote` inside a minipage).
#[inline]
pub(crate) fn footnote(b: &mut Builder<'_>, body: Vec<Node>) -> Node {
    b.footnote_node(None, body)
}

/// A cross-reference (`\ref`, `\pageref`, `\cref`, ... by `kind`) to `keys`, resolved
/// by the §7 fixpoint. `text`: the link text of `\hyperref[key]{text}`.
#[inline]
pub(crate) fn reference(kind: RefKind, keys: Vec<String>, text: Option<Vec<Node>>) -> Node {
    Node::Ref { kind, keys, text }
}

/// The citation node of a `\cite`-like command (`call`: its braced arguments are
/// key lists, its bracketed ones the pre- and post-notes), typeset by the
/// bibliography style (SPEC §7.1). The node keeps the command name; the citation
/// styles key on it (`citet` textual, `citep` parenthetical, ...).
pub(crate) fn cite(b: &mut Builder<'_>, call: &Call<'_>) -> Node {
    b.cite_node(call.name, call.cmd)
}

/// `\label{key}`: binds `key` to the current label target (the last
/// [`refstep`]ped counter; in a float, to its caption, SPEC §5.5 and D-004).
#[inline]
pub(crate) fn label(b: &mut Builder<'_>, key: &str, span: Span) -> Node {
    b.label_node(key, span)
}

/// One `\item[label] body` of a [`list`] (an explicit label; `Item`'s other fields at
/// their defaults, so a module keeps compiling when the tree's `Item` grows).
pub(crate) fn item(label: Vec<Node>, body: Vec<Node>) -> Item {
    Item {
        label,
        explicit: true,
        body,
        indent: None,
    }
}

/// A list of `kind` (description, itemize, enumerate) holding the items `items`
/// builds; nesting depth is tracked as for the kernel's lists, so the items' own
/// lists nest correctly.
pub(crate) fn list(
    b: &mut Builder<'_>,
    kind: ListKind,
    items: impl FnOnce(&mut Builder<'_>) -> Vec<Item>,
) -> Node {
    let ki = kind as usize;
    b.list_depth[ki] += 1;
    b.list_depth[3] += 1;
    let depth = (b.list_depth[ki], b.list_depth[3]);
    let items = items(b);
    b.list_depth[ki] -= 1;
    b.list_depth[3] -= 1;
    Node::List {
        kind,
        depth,
        items,
        opts: Box::new(ListOpts::default()),
    }
}

// ------------------------------------------------------------------- numbering

/// `\newcounter{name}[within]`: a counter, reset when `within` steps. A no-op if it
/// exists.
pub(crate) fn new_counter(b: &mut Builder<'_>, name: &str, within: Option<&str>) {
    if !b.counters.exists(name) {
        b.counters.new_counter(name, within);
    }
}

/// `\refstepcounter{counter}`: steps it and makes it the target of the next
/// [`label`]; `name` is what `\cref` calls it. Returns the anchor to put in the
/// output (`Node::Anchor`) where the target is.
#[inline]
pub(crate) fn refstep(b: &mut Builder<'_>, counter: &str, name: &str) -> String {
    b.refstep(counter, name.to_string())
}

/// `\thecounter`: the counter's formatted value.
#[inline]
pub(crate) fn the(b: &Builder<'_>, counter: &str) -> String {
    b.counters.the(counter)
}

// ----------------------------------------------------------------- diagnostics

/// W0301 ("not supported by the document stage"), once per `key` per document: for a
/// feature of the package that folio leaves out (`"todonotes"`, `"acronym:withpage"`).
#[inline]
pub(crate) fn warn_unsupported(b: &mut Builder<'_>, key: &str, span: Span, msg: &str) {
    b.warn_once(key, span, msg.to_string());
}

/// A diagnostic with a registered code (`folio_diag::codes`), at `span`.
pub(crate) fn warn(b: &mut Builder<'_>, code: Code, span: Span, msg: impl Into<String>) {
    b.sink
        .emit(Diagnostic::new(code, msg.into()).with_primary(span, "here"));
}

// ----------------------------------------------------------------------- state

/// Typed per-package state, keyed by its type: a module declares
/// `#[derive(Default)] struct MyState { .. }` and reaches it as
/// `state::<MyState>(b)`, created on first use. Nothing central is edited.
///
/// The store is a short vector scanned by `TypeId` (one 128-bit compare per stateful
/// package in the document), cheaper than a hash map at this size.
pub(crate) fn state<'b, T: Default + 'static>(b: &'b mut Builder<'_>) -> &'b mut T {
    b.pkg.ext.get_mut::<T>()
}

/// The store behind [`state`] (one field of `packages::State`).
#[derive(Default)]
pub(crate) struct Ext(Vec<(TypeId, Box<dyn Any>)>);

impl Ext {
    /// The `T` of this document, created on first use.
    pub(crate) fn get_mut<T: Default + 'static>(&mut self) -> &mut T {
        let id = TypeId::of::<T>();
        let i = if let Some(i) = self.0.iter().position(|(t, _)| *t == id) {
            i
        } else {
            self.0.push((id, Box::new(T::default())));
            self.0.len() - 1
        };
        self.0[i]
            .1
            .downcast_mut::<T>()
            .expect("state is keyed by its own TypeId")
    }
}

impl std::fmt::Debug for Ext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Ext({} states)", self.0.len())
    }
}

// ----------------------------------------------------------------------- scans

/// Every use of the commands `names` in the whole document, in source order, after
/// expansion: for a package whose commands need a definition made later in the
/// document (`\acro` after the first `\ac`), which LaTeX gets from its second run.
/// It walks the whole AST, so call it once (keep the result in [`state`]).
pub(crate) fn find_commands<'a>(b: &Builder<'a>, names: &[&str]) -> Vec<(NodeId, &'a Command)> {
    let ast = b.ast;
    let mut out = Vec::new();
    for i in 0..ast.len() {
        let id = NodeId(u32::try_from(i).unwrap_or(u32::MAX));
        if let NodeKind::Command(c) = ast.kind(id) {
            if names.contains(&ast.str(c.name)) {
                out.push((id, &**c));
            }
        }
    }
    out
}

/// The arguments of a [`find_commands`] hit as a [`Call`], so the same accessors apply.
/// It borrows the document's AST, not the builder, so the builder stays free for the
/// accessors that convert (`call.content(b, i)`).
pub(crate) fn call_of<'a>(b: &Builder<'a>, id: NodeId, cmd: &'a Command) -> Call<'a> {
    let ast = b.ast;
    Call {
        id,
        name: ast.str(cmd.name),
        cmd,
        span: ast.span(id),
    }
}

/// `body` with the first letter of its first text in upper case (LaTeX's
/// `\@firstupper`, for `\Ac`, `\Cref`-style capitalised forms).
pub(crate) fn capitalize(mut body: Vec<Node>) -> Vec<Node> {
    fn first(nodes: &mut [Node]) -> bool {
        for n in nodes {
            match n {
                Node::Text(t) => {
                    if let Some(c) = t.chars().next() {
                        let up: String = c.to_uppercase().collect();
                        t.replace_range(..c.len_utf8(), &up);
                        return true;
                    }
                }
                Node::Group(g) | Node::Inline(g) => {
                    if first(g) {
                        return true;
                    }
                }
                Node::Box { body, .. } => {
                    if first(body) {
                        return true;
                    }
                }
                _ => {}
            }
        }
        false
    }
    first(&mut body);
    body
}

/// `\mbox{body}`: content that is never broken across lines.
#[inline]
pub(crate) fn mbox(body: Vec<Node>) -> Node {
    Node::Box {
        kind: crate::tree::BoxKind::Make {
            width: None,
            pos: 'c',
        },
        body,
    }
}

/// The text of a list of document nodes, for state keys and comparisons.
pub(crate) fn plain(nodes: &[Node]) -> String {
    crate::tree::plain_text(nodes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct A(u32);
    #[derive(Default)]
    struct B(&'static str);

    /// SPEC §5.8 (ADR-0016): per-package state is keyed by type and created on first
    /// use.
    #[test]
    fn s5_8_typed_state_is_per_type() {
        let mut e = Ext::default();
        e.get_mut::<A>().0 += 2;
        e.get_mut::<B>().0 = "x";
        e.get_mut::<A>().0 += 1;
        assert_eq!(e.get_mut::<A>().0, 3);
        assert_eq!(e.get_mut::<B>().0, "x");
        assert_eq!(format!("{e:?}"), "Ext(2 states)");
    }
}
