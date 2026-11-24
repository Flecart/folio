//! Page-layout packages (SPEC §6.2): geometry (`\geometry`, `\newgeometry`,
//! `\restoregeometry` and its options), fullpage and parskip.

use super::{Call, Load, Module};
use crate::build::Builder;
use crate::keyval;
use crate::tree::Node;

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["geometry", "fullpage", "parskip"],
    load: Some(load),
    commands: &[
        (&["geometry"], geometry),
        (&["newgeometry"], newgeometry),
        (&["restoregeometry"], restoregeometry),
    ],
    ..Module::EMPTY
};

fn geometry(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    let s = b.arg_src(a(0)).unwrap_or_default();
    b.settings.geometry.extend(keyval::pairs(&s));
    true
}

fn newgeometry(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    let s = b.arg_src(a(0)).unwrap_or_default();
    out.push(Node::Geometry(Some(s)));
    true
}

fn restoregeometry(_b: &mut Builder<'_>, _call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    out.push(Node::Geometry(None));
    true
}

fn load(b: &mut Builder<'_>, l: &Load<'_>) {
    let s = &mut b.settings;
    let opts = l.options;
    match l.name {
        "geometry" => {
            for o in opts {
                let (k, v) = o.split_once('=').unwrap_or((o, ""));
                s.geometry.push((k.to_string(), v.to_string()));
            }
        }
        // keep: 1in (`cm`: 1.5cm) margins on all four sides, the head and foot inside them;
        // `plain` (default) and `empty` drop the head's room, `empty` the foot's too
        "fullpage" => {
            let has = |k: &str| opts.iter().any(|o| o == k);
            let margin = if has("cm") { "1.5cm" } else { "1in" };
            let (head, foot, style) = if has("empty") {
                (false, false, "empty")
            } else if has("headings") {
                (true, true, "headings")
            } else if has("myheadings") {
                (true, true, "myheadings")
            } else {
                (false, true, "plain")
            };
            s.fullpage = Some((margin.into(), head, foot));
            s.page_style = style.into();
        }
        "parskip" => {
            s.parskip = true;
            // keep: at the \usepackage, so that earlier preamble values (a style file's
            // `\parindent 1em`, `\topsep 4pt`) are overridden and later ones win:
            // \parindent 0pt; \@listi's \topsep, \itemsep 0pt, \parsep \parskip, and
            // \partopsep 0pt (parskip v2)
            let size = b.class.size;
            let normal = crate::tree::Size::Normal.index();
            let bskip = b
                .settings
                .size_overrides
                .get(&normal)
                .map_or_else(|| crate::class::size_table(size)[normal].1 .0, |o| o.1);
            let half = bskip / 2;
            let s = &mut b.settings;
            for (k, v) in [
                ("parindent", "0pt".to_string()),
                ("topsep", "0pt".to_string()),
                ("itemsep", "0pt".to_string()),
                ("partopsep", "0pt".to_string()),
                ("parsep", format!("{half}sp plus 2pt")),
            ] {
                s.lengths
                    .push((k.into(), crate::tree::LengthExpr(v), false));
            }
        }
        _ => {}
    }
}
