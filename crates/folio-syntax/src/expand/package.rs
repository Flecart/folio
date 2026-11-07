//! The options machinery of the class-author subset (SPEC §5.8): `\FolioPackage`
//! regions, `\DeclareOption`, `\ExecuteOptions`, `\ProcessOptions`,
//! `\PassOptionsToPackage`, `\CurrentOption`, and key=value options: kvoptions'
//! `\DeclareBoolOption`/`\DeclareComplementaryOption`/`\DeclareStringOption`/
//! `\ProcessKeyvalOptions` and xkeyval's `\define@boolkey`/`\ProcessOptionsX`
//! (boolean options are `\newif` switches the expander decides, §4.4).

use super::{EnvRef, Expander, Meaning};
use crate::ast::{Arg, ArgShape, ArgValue, Command, NodeId, NodeKind, Sym};

/// One executed package or class.
#[derive(Debug)]
pub(super) struct PkgFrame {
    /// The package name.
    pub name: Sym,
    /// Options it was loaded with (plus `\PassOptionsToPackage` ones).
    pub options: Vec<String>,
    /// `\DeclareOption{name}{code}`, in declaration order.
    pub declared: Vec<(String, Vec<NodeId>, EnvRef)>,
    /// `\DeclareOption*{code}`.
    pub star: Option<(Vec<NodeId>, EnvRef)>,
    /// `\ProcessOptions` ran.
    pub processed: bool,
    /// kvoptions' `prefix` (`\SetupKeyvalOptions`); the default is `<name>@`.
    pub kv_prefix: Option<String>,
    /// The key=value options declared so far (kvoptions, xkeyval).
    pub kv: Vec<(String, KvOpt)>,
}

/// One declared key=value option (SPEC §5.8).
#[derive(Debug, Clone)]
pub(super) enum KvOpt {
    /// A boolean: the switch `\if<name>` (without `if`).
    Bool(String),
    /// `\DeclareComplementaryOption`: sets this boolean option to the opposite.
    Complement(String),
    /// A string option: the macro holding its value.
    Str(String),
    /// xkeyval's `\define@choicekey`: the allowed values and the macro its code
    /// defines, to the value's index (`\def\m{\nr}` with the `[\val\nr]` bin) or to
    /// the value (`\def\m{#1}`).
    Choice {
        /// The allowed values.
        choices: Vec<String>,
        /// The macro the code defines.
        target: String,
        /// The macro gets the index, not the value.
        index: bool,
    },
}

/// The source offset of a command (its first argument's span; the region markers
/// always have one).
fn c_start(e: &Expander<'_>, c: &Command) -> u32 {
    c.args
        .iter()
        .find_map(|a| a.span)
        .map_or_else(|| e.pkg_open.last().copied().unwrap_or(0), |s| s.start)
}

fn split_opts(s: &str) -> Vec<String> {
    s.split(',')
        .map(|o| o.trim().to_owned())
        .filter(|o| !o.is_empty())
        .collect()
}

impl Expander<'_> {
    pub(super) fn text_of_arg(
        &mut self,
        c: &Command,
        i: usize,
        env: &EnvRef,
        cx: &super::Ctxt,
    ) -> String {
        let Some(n) = c.args.get(i).and_then(Arg::nodes) else {
            return String::new();
        };
        let (v, t) = self.expanded_text(n, env, cx);
        t.unwrap_or_else(|| crate::print_nodes(&self.out, &v))
    }

    /// Runs one option's code with `\CurrentOption` set.
    fn run_option(
        &mut self,
        opt: &str,
        code: &[NodeId],
        env: &EnvRef,
        out: &mut Vec<NodeId>,
        cx: &super::Ctxt,
    ) {
        let cur = self.sym("CurrentOption");
        self.define(cur, Meaning::Text(opt.to_owned()), false);
        let code = code.to_vec();
        self.expand_list(&code, env, false, out, cx);
    }

    /// The package commands of §5.8. Returns `true` if `c` was consumed.
    #[allow(clippy::too_many_lines)] // one arm per command
    pub(super) fn package_command(
        &mut self,
        nm: &str,
        c: &Command,
        env: &EnvRef,
        out: &mut Vec<NodeId>,
        cx: &super::Ctxt,
    ) -> bool {
        match nm {
            "FolioPackage" => {
                let name = self.text_of_arg(c, 0, env, cx).trim().to_owned();
                let mut options = split_opts(&self.text_of_arg(c, 1, env, cx));
                if let Some(extra) = self.passed.get(&name) {
                    options.extend(extra.iter().cloned());
                }
                let name_sym = self.sym(&name);
                self.loaded.push(name);
                self.pkg_open.push(c_start(self, c));
                self.pkg_out.push(out.len());
                self.pkgs.push(PkgFrame {
                    name: name_sym,
                    options,
                    declared: Vec::new(),
                    star: None,
                    processed: false,
                    kv_prefix: None,
                    kv: Vec::new(),
                });
                true
            }
            "FolioEndPackage" => {
                let frame = self.pkgs.pop();
                if let Some(start) = self.pkg_out.pop() {
                    // a package loaded from a hook inside the document (inconsolata's
                    // `\AtBeginDocument{..\usepackage{upquote}}`): the text that
                    // constructs outside the subset leave behind (`\catcode`'=..`) is
                    // not typeset (§5.8)
                    if self.in_document && start <= out.len() {
                        let tail: Vec<NodeId> = out.drain(start..).collect();
                        for n in tail {
                            if !matches!(
                                self.out.kind(n),
                                NodeKind::Text(_)
                                    | NodeKind::Space
                                    | NodeKind::ParBreak
                                    | NodeKind::Tilde
                                    | NodeKind::Group(_)
                            ) {
                                out.push(n);
                            }
                        }
                    }
                }
                if let Some(a) = self.pkg_open.pop() {
                    let b = c_start(self, c).max(a);
                    self.pkg_regions.push((a, b));
                    if let Some(f) = frame {
                        let name = self.out.str(f.name).to_owned();
                        self.out.stats.package_regions.push((name, a, b));
                    }
                    self.pkg_bytes += (b - a) as usize;
                }
                true
            }
            "DeclareOption" => {
                let star = matches!(c.args.first().map(|a| &a.value), Some(ArgValue::Bool(true)));
                let Some(frame_ok) = self.pkgs.last().map(|_| true) else {
                    return true;
                };
                let _ = frame_ok;
                if star {
                    let code = c.args.get(1).and_then(Arg::nodes).unwrap_or(&[]).to_vec();
                    if let Some(f) = self.pkgs.last_mut() {
                        f.star = Some((code, env.clone()));
                    }
                } else {
                    let name = self.text_of_arg(c, 1, env, cx).trim().to_owned();
                    let code = c.args.get(2).and_then(Arg::nodes).unwrap_or(&[]).to_vec();
                    if let Some(f) = self.pkgs.last_mut() {
                        f.declared.push((name, code, env.clone()));
                    }
                }
                true
            }
            "ExecuteOptions" => {
                let opts = split_opts(&self.text_of_arg(c, 0, env, cx));
                for o in opts {
                    let code = self
                        .pkgs
                        .last()
                        .and_then(|f| f.declared.iter().find(|d| d.0 == o))
                        .map(|d| (d.1.clone(), d.2.clone()));
                    if let Some((code, cenv)) = code {
                        self.run_option(&o, &code, &cenv, out, cx);
                    }
                }
                true
            }
            "ProcessOptions" => {
                let star = matches!(c.args.first().map(|a| &a.value), Some(ArgValue::Bool(true)));
                self.process_options(star, out, cx);
                true
            }
            "SetupKeyvalOptions"
            | "DeclareBoolOption"
            | "DeclareComplementaryOption"
            | "DeclareStringOption"
            | "ProcessKeyvalOptions"
            | "ProcessLocalKeyvalOptions"
            | "define@boolkey"
            | "define@choicekey"
            | "setkeys"
            | "ProcessOptionsX"
                if !self.pkgs.is_empty() =>
            {
                self.keyval_option(nm, c, env, cx);
                true
            }
            "PassOptionsToPackage" | "PassOptionsToClass" => {
                let opts = split_opts(&self.text_of_arg(c, 0, env, cx));
                let pkgs = split_opts(&self.text_of_arg(c, 1, env, cx));
                for p in pkgs {
                    self.passed
                        .entry(p)
                        .or_default()
                        .extend(opts.iter().cloned());
                }
                true
            }
            _ => false,
        }
    }

    /// kvoptions and xkeyval option declarations and processing (SPEC §5.8).
    #[allow(clippy::too_many_lines)] // one arm per command
    fn keyval_option(&mut self, nm: &str, c: &Command, env: &EnvRef, cx: &super::Ctxt) {
        let prefix = {
            let Some(f) = self.pkgs.last() else { return };
            f.kv_prefix
                .clone()
                .unwrap_or_else(|| format!("{}@", self.out.str(f.name)))
        };
        let arg = |e: &mut Self, i: usize| e.text_of_arg(c, i, env, cx).trim().to_owned();
        match nm {
            "SetupKeyvalOptions" => {
                let text = arg(self, 0);
                let mut family = None;
                let mut pre = None;
                for kv in text.split(',') {
                    match kv.split_once('=').map(|(k, v)| (k.trim(), v.trim())) {
                        Some(("family", v)) => family = Some(v.to_owned()),
                        Some(("prefix", v)) => pre = Some(v.to_owned()),
                        _ => {}
                    }
                }
                if let Some(p) = pre.or_else(|| family.map(|f| format!("{f}@"))) {
                    if let Some(f) = self.pkgs.last_mut() {
                        f.kv_prefix = Some(p);
                    }
                }
            }
            "DeclareBoolOption" => {
                let init = arg(self, 0) == "true";
                let name = arg(self, 1);
                let switch = format!("{prefix}{name}");
                let sym = self.sym(&format!("if{switch}"));
                self.set_bool(sym, init, true);
                if let Some(f) = self.pkgs.last_mut() {
                    f.kv.push((name, KvOpt::Bool(switch)));
                }
            }
            "DeclareComplementaryOption" => {
                let (name, target) = (arg(self, 0), arg(self, 1));
                if let Some(f) = self.pkgs.last_mut() {
                    f.kv.push((name, KvOpt::Complement(target)));
                }
            }
            "DeclareStringOption" => {
                let (init, name) = (arg(self, 0), arg(self, 1));
                let mac = format!("{prefix}{name}");
                let sym = self.sym(&mac);
                self.define(sym, Meaning::Text(init), true);
                if let Some(f) = self.pkgs.last_mut() {
                    f.kv.push((name, KvOpt::Str(mac)));
                }
            }
            "define@boolkey" => {
                // `\define@boolkey[prefix]{fam}[mp]{key}`: `\if<mp><key>`, the macro
                // prefix `<prefix>@<fam>@` by default (`KV`)
                let (pre, fam, mp, key) = (arg(self, 0), arg(self, 1), arg(self, 2), arg(self, 3));
                let mp = if !mp.is_empty() {
                    mp
                } else if pre.is_empty() {
                    format!("KV@{fam}@")
                } else {
                    format!("{pre}@{fam}@")
                };
                let switch = format!("{mp}{key}");
                let sym = self.sym(&format!("if{switch}"));
                self.set_bool(sym, false, true);
                if let Some(f) = self.pkgs.last_mut() {
                    f.kv.push((key, KvOpt::Bool(switch)));
                }
            }
            "define@choicekey" => {
                // `\define@choicekey*[mp]{fam}{key}[\val\nr]{choices}[default]{code}`
                let (key, choices) = (arg(self, 3), arg(self, 5));
                let raw = |e: &Self, i: usize| {
                    c.args
                        .get(i)
                        .and_then(Arg::nodes)
                        .map(|n| crate::print_nodes(e.src, n))
                        .unwrap_or_default()
                };
                let (bin, code) = (raw(self, 4), raw(self, 7));
                let nr = bin.split('\\').nth(2).map(|x| x.trim().to_owned());
                let Some(def) = code.trim().strip_prefix("\\def\\") else {
                    return;
                };
                let Some((target, body)) = def.split_once('{') else {
                    return;
                };
                let body = body.trim_end().trim_end_matches('}').trim();
                let index = nr.is_some_and(|n| body == format!("\\{n}"));
                if !index && body != "#1" {
                    return;
                }
                let choice = KvOpt::Choice {
                    choices: split_opts(&choices),
                    target: target.trim().to_owned(),
                    index,
                };
                if let Some(f) = self.pkgs.last_mut() {
                    f.kv.push((key, choice));
                }
            }
            _ => {
                // `\ProcessKeyvalOptions*` / `\ProcessOptionsX*`: the class options too;
                // `\setkeys[mp]{fam}{keys}`: these keys
                let star = matches!(c.args.first().map(|a| &a.value), Some(ArgValue::Bool(true)));
                let setkeys = nm == "setkeys";
                let keys = if setkeys { arg(self, 4) } else { String::new() };
                let Some(f) = self.pkgs.last() else { return };
                let mut opts = if setkeys {
                    split_opts(&keys)
                } else {
                    f.options.clone()
                };
                let kv = f.kv.clone();
                if star && !setkeys {
                    opts.extend(self.class_options.iter().cloned());
                }
                for o in opts {
                    let (k, v) = match o.split_once('=') {
                        Some((k, v)) => (k.trim().to_owned(), Some(v.trim().to_owned())),
                        None => (o.trim().to_owned(), None),
                    };
                    let Some((_, opt)) = kv.iter().rev().find(|(n, _)| *n == k) else {
                        continue;
                    };
                    let on = v.as_deref() != Some("false");
                    match opt {
                        KvOpt::Bool(sw) => {
                            let sym = self.sym(&format!("if{sw}"));
                            self.set_bool(sym, on, true);
                        }
                        KvOpt::Complement(target) => {
                            let sw = kv.iter().rev().find_map(|(n, o)| match o {
                                KvOpt::Bool(sw) if n == target => Some(sw.clone()),
                                _ => None,
                            });
                            if let Some(sw) = sw {
                                let sym = self.sym(&format!("if{sw}"));
                                self.set_bool(sym, !on, true);
                            }
                        }
                        KvOpt::Str(mac) => {
                            if let Some(v) = v {
                                let sym = self.sym(mac);
                                self.define(sym, Meaning::Text(v), true);
                            }
                        }
                        KvOpt::Choice {
                            choices,
                            target,
                            index,
                        } => {
                            let Some(v) = v else { continue };
                            let Some(i) = choices.iter().position(|x| *x == v) else {
                                continue;
                            };
                            let text = if *index { i.to_string() } else { v };
                            let sym = self.sym(target);
                            self.define(sym, Meaning::Text(text), true);
                        }
                    }
                }
            }
        }
    }

    /// `\ProcessOptions` (`*`: in the order given): runs the code of every declared
    /// option the package was loaded with (or the class was given), then
    /// `\DeclareOption*` for the others.
    fn process_options(&mut self, star: bool, out: &mut Vec<NodeId>, cx: &super::Ctxt) {
        let Some(f) = self.pkgs.last_mut() else {
            return;
        };
        if f.processed {
            return;
        }
        f.processed = true;
        let options = f.options.clone();
        let declared: Vec<(String, Vec<NodeId>, EnvRef)> = f
            .declared
            .iter()
            .map(|(a, b, c)| (a.clone(), b.clone(), c.clone()))
            .collect();
        let star_code = f.star.clone();
        let class_opts = self.class_options.clone();
        let mut runs: Vec<(String, Vec<NodeId>, EnvRef)> = Vec::new();
        if star {
            for o in &options {
                if let Some(d) = declared.iter().find(|d| d.0 == *o) {
                    runs.push(d.clone());
                } else if let Some((code, e)) = &star_code {
                    runs.push((o.clone(), code.clone(), e.clone()));
                }
            }
        } else {
            for d in &declared {
                if options.contains(&d.0) || class_opts.contains(&d.0) {
                    runs.push(d.clone());
                }
            }
            for o in &options {
                if !declared.iter().any(|d| d.0 == *o) {
                    if let Some((code, e)) = &star_code {
                        runs.push((o.clone(), code.clone(), e.clone()));
                    }
                }
            }
        }
        for (o, code, e) in runs {
            self.run_option(&o, &code, &e, out, cx);
        }
    }

    /// Adds `\PassOptionsToPackage` options to a native `\usepackage` (§5.8).
    pub(super) fn add_passed_options(&mut self, cmd: &mut Command) {
        if self.passed.is_empty() {
            return;
        }
        let Some(names) = cmd
            .args
            .iter()
            .find(|a| a.shape == ArgShape::Brace)
            .and_then(Arg::nodes)
            .and_then(|n| self.out.plain_text(n))
        else {
            return;
        };
        let mut extra = Vec::new();
        for p in names.split(',') {
            if let Some(o) = self.passed.get(p.trim()) {
                extra.extend(o.iter().cloned());
            }
        }
        if extra.is_empty() {
            return;
        }
        let span = folio_diag::Span::empty(self.src.file, 0);
        let opt = cmd
            .args
            .iter_mut()
            .take_while(|a| a.shape != ArgShape::Brace)
            .find(|a| matches!(a.value, ArgValue::Nodes(_) | ArgValue::Absent));
        if let Some(a) = opt {
            if let ArgValue::Nodes(n) = &mut a.value {
                let t = format!(",{}", extra.join(","));
                let s = self.out.intern(&t);
                n.push(self.out.push(NodeKind::Text(s), span));
            } else {
                let s = self.out.intern(&extra.join(","));
                a.value = ArgValue::Nodes(vec![self.out.push(NodeKind::Text(s), span)]);
                a.shape = ArgShape::Bracket;
            }
        } else {
            let s = self.out.intern(&extra.join(","));
            let node = self.out.push(NodeKind::Text(s), span);
            cmd.args.insert(
                0,
                Arg {
                    shape: ArgShape::Bracket,
                    value: ArgValue::Nodes(vec![node]),
                    math: false,
                    span: None,
                },
            );
        }
    }
}
