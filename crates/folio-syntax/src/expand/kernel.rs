//! Kernel commands the expander executes structurally (SPEC §4.4, §5.8): the
//! `\@if..` tests, `\IfFileExists`, `\@namedef`/`\@nameuse`, `\g@addto@macro`,
//! `\AtBeginDocument`/`\AtEndDocument`, the bookkeeping of loaded packages, and the
//! kernel, class and engine switches (`KERNEL_SWITCHES`, `class_switches`,
//! `engine_switches`).

use super::{EnvRef, Expander, Item, MacroDef, Meaning};
use crate::ast::{Arg, Command, NodeId, NodeKind};
use crate::signature::Signature;
use std::rc::Rc;

/// Kernel registers and size macros that stand for fixed text (§5.8): `7\p@` is
/// `7pt`, `\@xpt` is `10`.
const CONSTANTS: &[(&str, &str)] = &[
    ("p@", "pt"),
    ("z@", "0pt"),
    ("@plus", " plus "),
    ("@minus", " minus "),
    ("m@ne", "-1"),
    ("@ne", "1"),
    ("tw@", "2"),
    ("thr@@", "3"),
    ("sixt@@n", "16"),
    ("@m", "1000"),
    ("@M", "10000"),
    ("@MM", "20000"),
    ("@vpt", "5"),
    ("@vipt", "6"),
    ("@viipt", "7"),
    ("@viiipt", "8"),
    ("@ixpt", "9"),
    ("@xpt", "10"),
    ("@xipt", "10.95"),
    ("@xiipt", "12"),
    ("@xivpt", "14.4"),
    ("@xviipt", "17.28"),
    ("@xxpt", "20.74"),
    ("@xxvpt", "24.88"),
];

/// The LaTeX kernel's `\newif` switches and their initial values (§4.4).
const KERNEL_SWITCHES: &[(&str, bool)] = &[
    ("if@tempswa", false),
    ("if@filesw", true),
    ("if@compatibility", false),
    ("if@twocolumn", false),
    ("if@twoside", false),
    ("if@reversemargin", false),
    ("if@mainmatter", true),
    ("if@openright", false),
    ("if@nobreak", false),
    ("if@noskipsec", true),
    ("if@inlabel", false),
    ("if@newlist", false),
    ("if@noparitem", false),
    ("if@noparlist", false),
    ("if@minipage", false),
    ("if@nmbrlist", false),
    ("if@afterindent", true),
    ("if@ignore", false),
    ("if@insert", false),
];

impl Expander<'_> {
    /// Defines [`CONSTANTS`] at document level, and the kernel's switches with
    /// their LaTeX values before any class sets them (§4.4): `\if@tempswa` false,
    /// `\if@filesw` true (folio writes its auxiliary data), no compatibility
    /// mode, one-sided one-column layout (a class's options then set the layout
    /// switches, `class_switches`).
    pub(super) fn seed_constants(&mut self) {
        for (n, t) in CONSTANTS {
            let sym = self.sym(n);
            self.define(sym, Meaning::Text((*t).to_owned()), true);
        }
        for (n, v) in KERNEL_SWITCHES {
            let sym = self.sym(n);
            self.set_bool(sym, *v, true);
        }
    }

    pub(super) fn arg_text(
        &mut self,
        c: &Command,
        i: usize,
        env: &EnvRef,
        cx: &super::Ctxt,
    ) -> Option<String> {
        let n = c.args.get(i).and_then(Arg::nodes)?;
        let (_, t) = self.expanded_text(n, env, cx);
        t.map(|t| t.trim().to_owned())
    }

    /// Pushes branch `i` (0-based argument index) of `c`, if present.
    pub(super) fn push_arg(
        c: &Command,
        i: usize,
        env: &EnvRef,
        cx: &super::Ctxt,
        stack: &mut Vec<Item>,
    ) {
        if let Some(n) = c.args.get(i).and_then(Arg::nodes) {
            Self::push_nodes(stack, n, env, cx);
        }
    }

    /// Records `\usepackage`/`\RequirePackage`/`\documentclass` (the command is still
    /// emitted for the document stage).
    pub(super) fn note_load(&mut self, nm: &str, c: &Command, env: &EnvRef, cx: &super::Ctxt) {
        let Some(names) = self.arg_text(c, 1, env, cx) else {
            return;
        };
        let options: Vec<String> = self
            .arg_text(c, 0, env, cx)
            .unwrap_or_default()
            .split(',')
            .map(|o| o.trim().to_owned())
            .filter(|o| !o.is_empty())
            .collect();
        for p in names.split(',') {
            let p = p.trim();
            if p.is_empty() {
                continue;
            }
            self.sigs.load_package(p);
            // the classes with chapters: report and those built on it (manifest `requires`)
            let chapters = p == "report"
                || crate::manifest::lookup(p).is_some_and(|s| s.requires.contains(&"report"));
            if matches!(nm, "documentclass" | "LoadClass") && chapters {
                self.declared.insert("c@chapter".into());
                self.declared.insert("thechapter".into());
            }
            self.loaded.push(p.to_owned());
            self.load_options
                .entry(p.to_owned())
                .or_default()
                .extend(options.iter().cloned());
            self.engine_switches(p);
        }
    }

    /// The engine tests of `ifpdf`, `ifxetex`, `ifluatex` and `iftex` as declared
    /// booleans (§4.4): folio is a pdfTeX-like engine producing PDF.
    fn engine_switches(&mut self, package: &str) {
        let switches: &[(&str, bool)] = match package {
            "ifpdf" => &[("ifpdf", true)],
            "ifxetex" => &[("ifxetex", false)],
            "ifluatex" => &[("ifluatex", false)],
            "iftex" => &[
                ("ifpdftex", true),
                ("ifPDFTeX", true),
                ("ifxetex", false),
                ("ifXeTeX", false),
                ("ifluatex", false),
                ("ifLuaTeX", false),
                ("ifluahbtex", false),
                ("ifLuaHBTeX", false),
                ("iftutex", false),
                ("ifTUTeX", false),
                ("ifptex", false),
                ("ifuptex", false),
                ("ifluametatex", false),
            ],
            _ => &[],
        };
        for (name, v) in switches {
            let sym = self.sym(name);
            self.set_bool(sym, *v, true);
        }
    }

    /// The standard classes' layout switches (`\if@twocolumn`, `\if@twoside`,
    /// `\if@openright`, `\if@titlepage`, `\if@mainmatter`, `\if@openbib`) as declared
    /// booleans, set from the class options and whether the class is a book (§4.4): what
    /// `article`/`report`/`book` set before any package code tests them.
    fn class_switches(&mut self, c: &Command, env: &EnvRef, cx: &super::Ctxt) {
        let Some(names) = self.arg_text(c, 1, env, cx) else {
            return;
        };
        let class = names.split(',').next().unwrap_or("").trim().to_owned();
        let based_on = |base: &str| {
            class == base
                || crate::manifest::lookup(&class).is_some_and(|s| s.requires.contains(&base))
        };
        let (book, chapters) = (based_on("book"), based_on("book") || based_on("report"));
        let opt = |o: &str| self.class_options.iter().any(|x| x == o);
        let switches = [
            ("if@twocolumn", opt("twocolumn")),
            ("if@twoside", opt("twoside") || (book && !opt("oneside"))),
            (
                "if@openright",
                opt("openright") || (book && !opt("openany")),
            ),
            (
                "if@titlepage",
                opt("titlepage") || (chapters && !opt("notitlepage")),
            ),
            ("if@mainmatter", true),
            ("if@openbib", opt("openbib")),
        ];
        for (name, v) in switches {
            let sym = self.sym(name);
            self.set_bool(sym, v, true);
        }
        // the class's own option booleans (`@if=` in its signature file)
        for (name, expr) in crate::sigtable::option_booleans(&class) {
            let v = crate::sigtable::option_value(&expr, &self.class_options);
            let sym = self.sym(&name);
            self.set_bool(sym, v, true);
        }
    }

    /// Executes a kernel command structurally. Returns `true` if `c` was consumed.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)] // one arm per command
    pub(super) fn kernel_command(
        &mut self,
        nm: &str,
        c: &Command,
        env: &EnvRef,
        out: &mut Vec<NodeId>,
        cx: &super::Ctxt,
        stack: &mut Vec<Item>,
    ) -> bool {
        let _ = out;
        match nm {
            "@ifundefined" => {
                let Some(name) = self.arg_text(c, 0, env, cx) else {
                    return false;
                };
                let undefined = !self.is_defined(&name, true);
                Self::push_arg(c, if undefined { 1 } else { 2 }, env, cx, stack);
                true
            }
            "@ifpackageloaded" | "@ifclassloaded" => {
                let Some(name) = self.arg_text(c, 0, env, cx) else {
                    return false;
                };
                let yes = self.loaded.iter().any(|p| *p == name);
                Self::push_arg(c, if yes { 1 } else { 2 }, env, cx, stack);
                true
            }
            "@ifpackagewith" | "@ifclasswith" => {
                // loaded, and with every one of the options (§5.8)
                let (Some(name), Some(want)) =
                    (self.arg_text(c, 0, env, cx), self.arg_text(c, 1, env, cx))
                else {
                    return false;
                };
                let name = name.trim().to_owned();
                let have = self.load_options.get(&name);
                let yes = self.loaded.iter().any(|p| *p == name)
                    && want
                        .split(',')
                        .map(str::trim)
                        .filter(|o| !o.is_empty())
                        .all(|o| have.is_some_and(|h| h.iter().any(|x| x == o)));
                Self::push_arg(c, if yes { 2 } else { 3 }, env, cx, stack);
                true
            }
            "IfFileExists" => {
                let Some(name) = self.arg_text(c, 0, env, cx) else {
                    return false;
                };
                let yes = self.opts.file_exists.0.as_ref().is_some_and(|f| f(&name));
                Self::push_arg(c, if yes { 1 } else { 2 }, env, cx, stack);
                true
            }
            "@ifnextchar" => {
                // `\@ifnextchar\bgroup` takes the false branch (D-042): a macro that ends
                // the true branch would not take the group as its argument, and loops
                let bgroup = c.args.first().and_then(Arg::nodes).is_some_and(|n| {
                    matches!(n, [id] if matches!(self.src.kind(*id),
                        NodeKind::Command(k) if self.src.str(k.name) == "bgroup"))
                });
                if bgroup {
                    Self::push_arg(c, 2, env, cx, stack);
                    return true;
                }
                // `\@ifnextchar\cs{T}{F}`: compares control sequences; the test token is
                // never expanded (hott's `\@ifnextchar\sm` inside `\sm` would recurse)
                let cs = c.args.first().and_then(Arg::nodes).and_then(|n| match n {
                    [id] => match self.src.kind(*id) {
                        NodeKind::Command(k) => Some(k.name),
                        _ => None,
                    },
                    _ => None,
                });
                if let Some(name) = cs {
                    let want = self.src.str(name).to_owned();
                    let yes = self.next_command_is(&want, stack);
                    Self::push_arg(c, if yes { 1 } else { 2 }, env, cx, stack);
                    return true;
                }
                let Some(ch) = self.arg_text(c, 0, env, cx).and_then(|t| t.chars().next()) else {
                    return false;
                };
                let yes = self.next_char_is(ch, stack, false);
                Self::push_arg(c, if yes { 1 } else { 2 }, env, cx, stack);
                true
            }
            // `\detokenize{..}`: the material as text, as written (§4.4)
            "detokenize" => {
                let Some(n) = c.args.first().and_then(Arg::nodes) else {
                    return false;
                };
                let has_param = n
                    .iter()
                    .any(|&id| matches!(self.src.kind(id), NodeKind::Param { .. }));
                let text = if has_param {
                    let mut v = Vec::new();
                    self.expand_list(n, env, false, &mut v, cx);
                    crate::print_nodes(&self.out, &v)
                } else {
                    crate::print_nodes(self.src, n)
                };
                let sym = self.sym(&text);
                let span = n
                    .first()
                    .map_or(self.src.span(self.src.root), |&f| self.src.span(f));
                out.push(self.emit_node(NodeKind::Text(sym), span, cx.origin));
                true
            }
            // `\string\cs`: the name `\cs` as text (its parsed arguments follow as
            // content); `\string c`: the character
            "string" if c.args.is_empty() => {
                // skip blanks; a macro parameter is replaced by its argument first
                for _ in 0..16 {
                    let Some(Item::Node(id, e, cx2)) = stack.last() else {
                        break;
                    };
                    let (id, e, cx2) = (*id, e.clone(), cx2.clone());
                    match self.src.kind(id) {
                        NodeKind::Space | NodeKind::Comment(_) => {
                            stack.pop();
                        }
                        NodeKind::Param { number, depth } => {
                            let (number, depth) = (*number, *depth);
                            stack.pop();
                            let span = self.src.span(id);
                            self.param(number, depth, span, &e, out, &cx2, stack);
                        }
                        _ => break,
                    }
                }
                match stack.pop() {
                    Some(Item::Node(id, e, cx2)) => match self.src.kind(id) {
                        NodeKind::Command(k) => {
                            let name = format!("\\{}", self.src.str(k.name));
                            let sp = self.src.span(id);
                            for a in k.args.iter().rev() {
                                if a.nodes().is_some() {
                                    stack.push(Item::Leftover(
                                        Box::new(a.clone()),
                                        e.clone(),
                                        cx2.clone(),
                                    ));
                                }
                            }
                            let s = self.sym(&name);
                            stack.push(Item::Text(s, sp, cx2));
                        }
                        _ => stack.push(Item::Node(id, e, cx2)),
                    },
                    Some(other) => stack.push(other),
                    None => {}
                }
                true
            }
            "@ifstar" => {
                let yes = self.next_char_is('*', stack, true);
                Self::push_arg(c, usize::from(!yes), env, cx, stack);
                true
            }
            "@namedef" | "csdef" | "csgdef" | "csedef" | "csxdef" => {
                let Some(name) = self.arg_text(c, 0, env, cx) else {
                    return false;
                };
                let body = c.args.get(1).and_then(Arg::nodes).unwrap_or(&[]).to_vec();
                let def = MacroDef {
                    sig: Signature::empty(),
                    defaults: Vec::new(),
                    body,
                    math_body: None,
                    closure: env.clone(),
                    level: env.as_ref().map_or(0, |b| b.level + 1),
                    extra: Vec::new(),
                };
                let sym = self.sym(&name);
                let global =
                    std::mem::take(&mut self.pending_global) || matches!(nm, "csgdef" | "csxdef");
                self.define(sym, Meaning::Macro(Rc::new(def)), global);
                true
            }
            "@float" | "@dblfloat" => {
                // `\@float{type}[pos] .. \end@float` in the same list: a float (§5.8)
                let ty = self.arg_text(c, 0, env, cx).unwrap_or_default();
                let pos = self.arg_text(c, 1, env, cx);
                let endname = if nm == "@float" {
                    "end@float"
                } else {
                    "end@dblfloat"
                };
                let mut items = Vec::new();
                let mut closed = false;
                while let Some(it) = stack.pop() {
                    if let Item::Node(id, ..) = &it {
                        if self.src.command_name(*id) == Some(endname) {
                            closed = true;
                            break;
                        }
                    }
                    items.push(it);
                }
                if !closed {
                    // no matching end in this list: leave the material in place
                    for it in items.into_iter().rev() {
                        stack.push(it);
                    }
                    return true;
                }
                let mut body = Vec::new();
                self.push_scope();
                self.expand_items(items, false, &mut body);
                self.pop_scope();
                let span = cx
                    .origin
                    .unwrap_or(folio_diag::Span::empty(self.src.file, 0));
                let name = match ty.as_str() {
                    "table" => "table",
                    _ => "figure",
                };
                let name = if nm == "@dblfloat" {
                    format!("{name}*")
                } else {
                    name.to_owned()
                };
                let pos = pos.unwrap_or_else(|| "tbp".into());
                let ps = self.sym(&pos);
                let pnode = self.emit_node(NodeKind::Text(ps), span, cx.origin);
                let e = crate::ast::Environment {
                    name: self.sym(&name),
                    args: vec![Arg {
                        shape: crate::ast::ArgShape::Bracket,
                        value: crate::ast::ArgValue::Nodes(vec![pnode]),
                        math: false,
                        span: None,
                    }],
                    body,
                    math: false,
                    known: true,
                    begin_span: span,
                    end_span: Some(span),
                    dangling: false,
                };
                out.push(self.emit_node(NodeKind::Environment(Box::new(e)), span, cx.origin));
                true
            }
            "@nameuse" | "csuse" => {
                let Some(name) = self.arg_text(c, 0, env, cx) else {
                    return false;
                };
                let sym = self.sym(&name);
                match self.lookup(sym).cloned() {
                    Some(Meaning::Macro(m)) => {
                        let span = self.src.span(
                            c.args[0]
                                .nodes()
                                .and_then(|n| n.first().copied())
                                .unwrap_or(self.src.root),
                        );
                        let pkg = self.is_package_code(&m.body);
                        Self::call(pkg, sym, span, &m, &[], env, false, cx, stack);
                    }
                    Some(Meaning::Text(t)) => {
                        let s = self.sym(&t);
                        stack.push(Item::Text(
                            s,
                            folio_diag::Span::empty(self.src.file, 0),
                            cx.clone(),
                        ));
                    }
                    _ => {
                        let cmd = Command {
                            name: sym,
                            args: Vec::new(),
                            known: self.sigs.command(&name).is_some(),
                            transparent: false,
                        };
                        let span = cx
                            .origin
                            .unwrap_or(folio_diag::Span::empty(self.src.file, 0));
                        out.push(self.emit_node(NodeKind::Command(Box::new(cmd)), span, cx.origin));
                    }
                }
                true
            }
            "g@addto@macro" | "appto" | "gappto" | "eappto" | "xappto" | "addto" => {
                let Some(target) = c.args.first().and_then(Arg::nodes) else {
                    return false;
                };
                let Some(name) = self.name_of(target, env, cx) else {
                    return false;
                };
                let code = c.args.get(1).and_then(Arg::nodes).unwrap_or(&[]).to_vec();
                // appending is charged to the node budget, so a runaway loop of
                // `\g@addto@macro` stops (§4.2)
                let cost = 1 + self.lookup(name).map_or(0, |m| {
                    if let Meaning::Macro(m) = m {
                        m.extra.len()
                    } else {
                        0
                    }
                });
                self.budget_used += cost;
                if !self.pkgs.is_empty() {
                    self.pkg_budget_used += cost;
                }
                let span = self
                    .src
                    .span(target.first().copied().unwrap_or(self.src.root));
                if self.over_budget(span) {
                    return true;
                }
                let new = match self.lookup(name).cloned() {
                    Some(Meaning::Macro(m)) => {
                        let mut extra = m.extra.clone();
                        extra.push((code, env.clone()));
                        MacroDef {
                            sig: m.sig.clone(),
                            defaults: m.defaults.clone(),
                            body: m.body.clone(),
                            math_body: m.math_body.clone(),
                            closure: m.closure.clone(),
                            level: m.level,
                            extra,
                        }
                    }
                    None if !self.is_defined(self.out.str(name), false) => MacroDef {
                        sig: Signature::empty(),
                        defaults: Vec::new(),
                        body: Vec::new(),
                        math_body: None,
                        closure: env.clone(),
                        level: 0,
                        extra: vec![(code, env.clone())],
                    },
                    // a built-in (or an alias): its native meaning stays
                    _ => return true,
                };
                let global =
                    !matches!(nm, "appto" | "eappto") || std::mem::take(&mut self.pending_global);
                self.define(name, Meaning::Macro(Rc::new(new)), global);
                true
            }
            "AtBeginDocument" | "AtEndDocument" | "AtEndPreamble" | "AfterPreamble"
            | "AfterEndPreamble" => {
                let Some(code) = c.args.first().and_then(Arg::nodes) else {
                    return true;
                };
                let hook = (
                    code.to_vec(),
                    env.clone(),
                    cx.clone(),
                    self.pkgs.last().map(|p| p.name),
                );
                if self.in_document && nm != "AtEndDocument" {
                    Self::push_nodes(stack, code, env, cx);
                } else if nm == "AtEndDocument" {
                    self.at_end.push(hook);
                } else {
                    self.at_begin.push(hook);
                }
                true
            }
            "newcounter" => {
                if let Some(n) = self.arg_text(c, 0, env, cx) {
                    self.declared.insert(format!("c@{n}"));
                    self.declared.insert(format!("the{n}"));
                }
                false
            }
            "newlength" | "newdimen" | "newskip" | "newcount" | "newtoks" | "newbox" => {
                if let Some(t) = c.args.first().and_then(Arg::nodes) {
                    if let Some(n) = self.name_of(t, env, cx) {
                        let n = self.out.str(n).to_owned();
                        self.declared.insert(n);
                    }
                }
                false
            }
            "usepackage" | "RequirePackage" | "documentclass" | "LoadClass" => {
                if matches!(nm, "documentclass" | "LoadClass") {
                    let o = self.arg_text(c, 0, env, cx).unwrap_or_default();
                    self.class_options.extend(
                        o.split(',')
                            .map(|s| s.trim().to_owned())
                            .filter(|s| !s.is_empty()),
                    );
                }
                self.note_load(nm, c, env, cx);
                if matches!(nm, "documentclass" | "LoadClass") {
                    self.class_switches(c, env, cx);
                    if self.document_class.is_none() {
                        let name = self.arg_text(c, 1, env, cx).unwrap_or_default();
                        let within = self
                            .pkgs
                            .iter()
                            .map(|f| self.out.str(f.name).to_owned())
                            .collect();
                        self.document_class = Some(super::DocumentClass {
                            name: name.split(',').next().unwrap_or("").trim().to_owned(),
                            within,
                        });
                    }
                }
                false
            }
            "title" | "author" | "date" | "thanks" => {
                // the kernel's `\@title`, `\@author`, `\@date` for user title layouts
                let Some(body) = c.args.iter().rev().find_map(Arg::nodes) else {
                    return false;
                };
                let key = if nm == "thanks" { "@thanksbody" } else { nm };
                let def = MacroDef {
                    sig: Signature::empty(),
                    defaults: Vec::new(),
                    body: body.to_vec(),
                    math_body: None,
                    closure: env.clone(),
                    level: env.as_ref().map_or(0, |b| b.level + 1),
                    extra: Vec::new(),
                };
                let sym = self.sym(&format!("@{}", key.trim_start_matches('@')));
                self.define(sym, Meaning::Macro(Rc::new(def)), true);
                false
            }
            _ => false,
        }
    }

    /// Expands the collected `\AtBeginDocument` hooks (at `\begin{document}`).
    pub(super) fn run_hooks(&mut self, end: bool, math: bool, out: &mut Vec<NodeId>) {
        let hooks = if end {
            std::mem::take(&mut self.at_end)
        } else {
            std::mem::take(&mut self.at_begin)
        };
        for (code, env, cx, pkg) in hooks {
            // package hooks run with the package's skip rules (§5.8)
            if let Some(name) = pkg {
                self.pkgs.push(super::package::PkgFrame {
                    name,
                    options: Vec::new(),
                    declared: Vec::new(),
                    star: None,
                    processed: true,
                    kv_prefix: None,
                    kv: Vec::new(),
                });
            }
            let start = out.len();
            self.expand_list(&code, &env, math, out, &cx);
            if pkg.is_some() {
                self.pkgs.pop();
                if !end {
                    // a package's `\AtBeginDocument` code sets things up; the text that
                    // constructs outside the subset leave behind (rotating's
                    // `\setkeys{Grot}{units=360}`) is not typeset, as for a package
                    // loaded inside the document (§5.8)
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
        }
    }
}
