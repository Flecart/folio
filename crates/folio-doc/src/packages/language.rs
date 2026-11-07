//! babel (SPEC §5.6): the main language (the last language option),
//! `\selectlanguage`, `\foreignlanguage` and the `otherlanguage` environments.

use super::{Call, EnvCall, Load, Module};
use crate::build::Builder;
use crate::tree::Node;

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["babel"],
    load: Some(load),
    commands: &[
        (&["selectlanguage"], selectlanguage),
        (&["foreignlanguage"], foreignlanguage),
        (
            &["renewcaptionname", "newcaptionname", "providecaptionname"],
            captionname,
        ),
    ],
    environments: &[(&["otherlanguage", "otherlanguage*"], otherlanguage)],
    ..Module::EMPTY
};

fn selectlanguage(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    let l = b.arg_text(a(0)).unwrap_or_default();
    b.language.clone_from(&l);
    out.push(Node::Language(l));
    true
}

/// KOMA-Script's (scrbase) `\renewcaptionname{lang}{\name}{text}`: the name string
/// (`\figurename`, ..) is `text` when `lang` is the current language; `\provide..` keeps
/// one already set.
fn captionname(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let lang = b.arg_text(args.first()).unwrap_or_default();
    let name = b
        .arg_src(args.get(1))
        .unwrap_or_default()
        .trim()
        .trim_start_matches('\\')
        .to_string();
    let text = b.arg_text(args.get(2)).unwrap_or_default();
    let current = lang.split(',').any(|l| l.trim() == b.language);
    if current && !name.is_empty() {
        let keep = call.name == "providecaptionname" && b.settings.names.contains_key(&name);
        if !keep {
            b.settings.names.insert(name, text);
        }
    }
    true
}

fn foreignlanguage(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    let l = b.arg_text(a(1)).unwrap_or_default();
    let saved = std::mem::replace(&mut b.language, l.clone());
    let body = b.conv_arg(a(2));
    b.language = saved.clone();
    let mut g = vec![Node::Language(l)];
    g.extend(body);
    g.push(Node::Language(saved));
    out.push(Node::Group(g));
    true
}

fn otherlanguage(b: &mut Builder<'_>, call: &EnvCall<'_>, out: &mut Vec<Node>) -> bool {
    let e = call.env;
    let l = b.arg_text(e.args.first()).unwrap_or_default();
    let saved = std::mem::replace(&mut b.language, l.clone());
    let mut body = vec![Node::Language(l)];
    b.list(&e.body, &mut body);
    b.language = saved.clone();
    body.push(Node::Language(saved));
    out.push(Node::Group(body));
    true
}

/// `\usepackage[languages]{babel}`: the last language option is the main language.
fn load(b: &mut Builder<'_>, l: &Load<'_>) {
    if let Some(lang) = l.options.iter().rev().find(|o| !o.contains('=')) {
        b.settings.language.clone_from(lang);
        b.language.clone_from(lang);
    }
}
