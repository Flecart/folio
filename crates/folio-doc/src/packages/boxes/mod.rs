//! The box, float and caption packages of P5e (SPEC §5.8): tcolorbox (`\newtcolorbox`,
//! `\tcbset`, the `tcolorbox` environment), adjustbox, wrapfig, comment, nicefrac and the
//! caption package's `\captionsetup`/`\captionof`.
//!
//! - `build.rs`: the builder side (keys, styles, `\newtcolorbox` definitions);
//! - `typeset.rs`: the layout hooks of `Node::TcBox`, `Node::Box` (adjustbox, graphicx
//!   transformations, multirow, `\shortstack`), `Node::Wrap` and `Node::NiceFrac`,
//!   mounted in the typesetter.

mod build;

pub(crate) use build::BoxState;

use super::{Call, EnvCall, Module};
use crate::build::Builder;
use crate::tree::Node;

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &[
        "tcolorbox",
        "adjustbox",
        "wrapfig",
        "comment",
        "nicefrac",
        "caption",
        "capt-of",
    ],
    commands: &[(
        &[
            "newtcolorbox",
            "renewtcolorbox",
            "tcbset",
            "tcbsubtitle",
            "tcbuselibrary",
            "includecomment",
            "excludecomment",
            "listofalgorithms",
            "captionsetup",
            "DeclareCaptionFont",
            "captionof",
            "newblock",
            "nicefrac",
            "adjustbox",
        ],
        command,
    )],
    environments: &[(
        &[
            "tcolorbox",
            "comment",
            "adjustbox",
            "wrapfigure",
            "wraptable",
        ],
        environment,
    )],
    defined_environment: Some(defined_environment),
    load: Some(load),
    ..Module::EMPTY
};

/// `\usepackage[font=small,skip=3pt]{caption}`: the options are a `\captionsetup` for
/// every float kind, at this point of the preamble (also when caption is loaded again;
/// SPEC §5.8).
fn load(b: &mut Builder<'_>, l: &super::Load<'_>) {
    if l.name != "caption" {
        return;
    }
    for o in l.options {
        if let Some((k, v)) = o.split_once('=') {
            b.settings
                .caption
                .push((String::new(), k.trim().to_string(), v.trim().to_string()));
        }
    }
}

fn command(b: &mut Builder<'_>, c: &Call<'_>, out: &mut Vec<Node>) -> bool {
    b.boxes_command(c.id, c.name, c.cmd, out)
}

fn environment(b: &mut Builder<'_>, e: &EnvCall<'_>, out: &mut Vec<Node>) -> bool {
    b.boxes_environment(e.id, e.name, e.env, out)
}

/// A `\newtcolorbox` environment.
fn defined_environment(b: &mut Builder<'_>, e: &EnvCall<'_>, out: &mut Vec<Node>) -> bool {
    b.pkg.boxes.tcb.contains_key(e.name) && b.boxes_environment(e.id, e.name, e.env, out)
}
