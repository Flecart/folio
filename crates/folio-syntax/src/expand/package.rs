//! The options machinery of the class-author subset (SPEC §5.8): `\FolioPackage`
//! regions, `\DeclareOption`, `\ExecuteOptions`, `\ProcessOptions`,
//! `\PassOptionsToPackage`, `\CurrentOption`.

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
                });
                true
            }
            "FolioEndPackage" => {
                self.pkgs.pop();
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
