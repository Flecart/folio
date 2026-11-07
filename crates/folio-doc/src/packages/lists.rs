//! enumitem (SPEC §5.4): `\setlist` defaults and `\newlist` lists (the lists themselves
//! are the kernel's `list_env`, which also reads the enumerate package's `[(i)]` labels
//! and enumitem's with `shortlabels`).
//! A `\newlist` environment is asked for as an environment the document defined.

use super::{Call, EnvCall, Module};
use crate::build::Builder;
use crate::tree::{ListKind, Node};

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["enumitem", "enumerate"],
    commands: &[
        (&["setlist"], setlist),
        (
            &["setitemize", "setenumerate", "setdescription"],
            setlist_of,
        ),
        (&["newlist", "renewlist"], newlist),
    ],
    defined_environment: Some(defined_list),
    ..Module::EMPTY
};

/// A `\newlist` list.
fn defined_list(b: &mut Builder<'_>, call: &EnvCall<'_>, out: &mut Vec<Node>) -> bool {
    let Some(&(kind, _)) = b.new_lists.get(call.name) else {
        return false;
    };
    b.list_env(call.name, kind, false, call.env, out);
    true
}

fn setlist(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    let which = b.arg_text(a(1)).unwrap_or_default();
    let keys = b.arg_src(a(2)).unwrap_or_default();
    let (names, level) = match which.split_once(',') {
        Some((n, l)) => (n.trim().to_string(), l.trim().parse().ok()),
        None => (which.trim().to_string(), None),
    };
    for n in names.split(',') {
        b.list_defaults
            .keys
            .push((n.trim().to_string(), level, keys.clone()));
    }
    true
}

/// enumitem's older interface: `\setitemize[level]{keys}` is
/// `\setlist[itemize,level]{keys}` (also `\setenumerate`, `\setdescription`).
fn setlist_of(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let name = call.name.trim_start_matches("set").to_string();
    let level = args
        .iter()
        .find(|x| matches!(x.shape, folio_syntax::ast::ArgShape::Bracket))
        .and_then(|o| b.arg_text(Some(o))?.trim().parse().ok());
    let keys = b.arg_src(args.last()).unwrap_or_default();
    b.list_defaults.keys.push((name, level, keys));
    true
}

fn newlist(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    let nm = b.arg_text(a(0)).unwrap_or_default();
    let ty = b.arg_text(a(1)).unwrap_or_default();
    let depth = b.arg_text(a(2)).and_then(|d| d.parse().ok()).unwrap_or(1);
    let kind = match ty.trim_end_matches('*') {
        "enumerate" => ListKind::Enumerate,
        "description" => ListKind::Description,
        _ => ListKind::Itemize,
    };
    for l in 1..=depth.min(4) {
        let cname = format!("{nm}{}", crate::counters::roman(i64::from(l)));
        if !b.counters.exists(&cname) {
            b.counters.new_counter(&cname, None);
        }
    }
    b.new_lists.insert(nm, (kind, depth));
    true
}
