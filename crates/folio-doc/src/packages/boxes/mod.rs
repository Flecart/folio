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
    ],
    commands: &[(
        &[
            "newtcolorbox",
            "renewtcolorbox",
            "tcbset",
            "tcbsubtitle",
            "tcbuselibrary",
            "usetikzlibrary",
            "usepgflibrary",
            "tikzset",
            "pgfkeys",
            "includecomment",
            "excludecomment",
            "listofalgorithms",
            "captionsetup",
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
    ..Module::EMPTY
};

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
