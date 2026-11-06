//! The `listings` package (SPEC §5.8): `\lstset`, `\lstdefinestyle`,
//! `\lstdefinelanguage`, the `lstlisting` environment and `\lstinline`
//! (`\lstinputlisting` is spliced into an `lstlisting` by `inline_inputs`).
//!
//! - `build.rs`: keys, styles, languages and the lexer that splits lines into
//!   keyword/comment/string pieces (`Node::Listing`);
//! - `typeset.rs`: the layout hook of `Node::Listing` (line boxes, numbers, frame and
//!   background), mounted in the typesetter.

mod build;

pub(crate) use build::LstState;

use super::{Call, EnvCall, Module};
use crate::build::Builder;
use crate::tree::Node;
use folio_syntax::NodeKind;

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["listings"],
    commands: &[(
        &["lstset", "lstdefinestyle", "lstdefinelanguage", "lstinline"],
        command,
    )],
    environments: &[(&["lstlisting"], lstlisting)],
    ..Module::EMPTY
};

fn command(b: &mut Builder<'_>, c: &Call<'_>, out: &mut Vec<Node>) -> bool {
    b.listings_command(c.name, c.cmd, out)
}

fn lstlisting(b: &mut Builder<'_>, e: &EnvCall<'_>, out: &mut Vec<Node>) -> bool {
    let text = e
        .env
        .body
        .iter()
        .find_map(|&id| match b.ast.kind(id) {
            NodeKind::VerbatimText(t) => Some(b.s(*t).to_string()),
            _ => None,
        })
        .unwrap_or_default();
    let opts = b.arg_src(e.arg(0)).unwrap_or_default();
    b.lstlisting_env(&opts, &text, out);
    true
}
