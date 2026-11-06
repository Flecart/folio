//! etoolbox's tests, booleans and toggles, executed structurally (SPEC §4.4): they are
//! macros with braced arguments (`\ifbool{x}{T}{F}`), not primitive conditionals.

use super::cond::TokMeaning;
use super::{EnvRef, Expander, Item};
use crate::ast::{Arg, Command, NodeKind};

/// What an etoolbox test decides: `Some(branch index)` or `None` (undecided).
type Branch = Option<usize>;

impl Expander<'_> {
    /// The etoolbox commands (§4.4). Returns `true` if `c` was consumed. An undecided
    /// test is left to the document stage, which renders its last argument (§3.3).
    #[allow(clippy::too_many_lines)] // one arm per command family
    pub(super) fn etoolbox_command(
        &mut self,
        nm: &str,
        c: &Command,
        env: &EnvRef,
        cx: &super::Ctxt,
        stack: &mut Vec<Item>,
    ) -> bool {
        match nm {
            // ---- booleans (`\newbool{x}` is `\newif\ifx`) and toggles
            "newbool" | "providebool" | "newtoggle" | "providetoggle" => {
                let Some(key) = self.flag_key(nm, c, env, cx) else {
                    return true;
                };
                if nm.starts_with("new") || self.lookup_bool(key).is_none() {
                    self.set_bool(key, false, true);
                }
                true
            }
            "setbool" | "settoggle" => {
                let (Some(key), Some(v)) =
                    (self.flag_key(nm, c, env, cx), self.arg_text(c, 1, env, cx))
                else {
                    return true;
                };
                let global = std::mem::take(&mut self.pending_global);
                self.set_bool(key, v.eq_ignore_ascii_case("true"), global);
                true
            }
            "booltrue" | "boolfalse" | "toggletrue" | "togglefalse" => {
                let Some(key) = self.flag_key(nm, c, env, cx) else {
                    return true;
                };
                let global = std::mem::take(&mut self.pending_global);
                self.set_bool(key, nm.ends_with("true"), global);
                true
            }
            "ifbool" | "notbool" | "iftoggle" | "nottoggle" => {
                let b = self
                    .flag_key(nm, c, env, cx)
                    .and_then(|k| self.lookup_bool(k))
                    .map(|v| usize::from(v == nm.starts_with("not")) + 1);
                Self::decide(b, c, env, cx, stack)
            }
            // ---- definedness: `\ifdef{\cs}`, `\ifcsdef{name}`
            "ifdef" | "ifndef" | "ifundef" | "ifcsdef" | "ifcsndef" | "ifcsundef" => {
                let Some(name) = self.cs_name(nm.starts_with("ifcs"), c, env, cx) else {
                    return false;
                };
                // \ifdef counts \relax as defined; \ifundef and \ifcsundef do not
                let yes = match nm {
                    "ifdef" | "ifcsdef" => self.is_defined(&name, false),
                    "ifndef" | "ifcsndef" => !self.is_defined(&name, false),
                    _ => !self.is_defined(&name, true),
                };
                Self::decide(Some(if yes { 1 } else { 2 }), c, env, cx, stack)
            }
            "ifdefempty" | "ifcsempty" | "ifdefvoid" | "ifcsvoid" => {
                let Some(name) = self.cs_name(nm.starts_with("ifcs"), c, env, cx) else {
                    return false;
                };
                let empty = matches!(self.meaning_of(&name, false, 0), TokMeaning::Empty);
                let void = nm.ends_with("void") && !self.is_defined(&name, true);
                Self::decide(Some(if empty || void { 1 } else { 2 }), c, env, cx, stack)
            }
            // ---- strings and numbers
            "ifstrequal" => {
                let b = match (self.arg_text(c, 0, env, cx), self.arg_text(c, 1, env, cx)) {
                    (Some(a), Some(b)) => Some(if a == b { 2 } else { 3 }),
                    _ => None,
                };
                Self::decide(b, c, env, cx, stack)
            }
            "ifstrempty" | "ifblank" => {
                let b = self
                    .arg_text(c, 0, env, cx)
                    .map(|t| if t.trim().is_empty() { 1 } else { 2 });
                Self::decide(b, c, env, cx, stack)
            }
            "ifnumcomp" => {
                let a = self.arg_int(c, 0, env, cx);
                let rel = self.arg_text(c, 1, env, cx);
                let b = self.arg_int(c, 2, env, cx);
                let r = match (a, rel.as_deref().map(str::trim), b) {
                    (Some(a), Some("<"), Some(b)) => Some(a < b),
                    (Some(a), Some("="), Some(b)) => Some(a == b),
                    (Some(a), Some(">"), Some(b)) => Some(a > b),
                    _ => None,
                };
                Self::decide(r.map(|r| if r { 3 } else { 4 }), c, env, cx, stack)
            }
            "ifnumequal" | "ifnumgreater" | "ifnumless" => {
                let r = match (self.arg_int(c, 0, env, cx), self.arg_int(c, 1, env, cx)) {
                    (Some(a), Some(b)) => Some(match nm {
                        "ifnumequal" => a == b,
                        "ifnumgreater" => a > b,
                        _ => a < b,
                    }),
                    _ => None,
                };
                Self::decide(r.map(|r| if r { 2 } else { 3 }), c, env, cx, stack)
            }
            "ifnumodd" => {
                let r = self.arg_int(c, 0, env, cx).map(|n| n % 2 != 0);
                Self::decide(r.map(|r| if r { 1 } else { 2 }), c, env, cx, stack)
            }
            // environment hooks: run inside the environment, at its begin or end (§4.4)
            "AtBeginEnvironment" | "AtEndEnvironment" => {
                let name = self.text_of_arg(c, 0, env, cx).trim().to_owned();
                let code = c.args.get(1).and_then(Arg::nodes).unwrap_or(&[]).to_vec();
                let key = (self.sym(&name), nm == "AtEndEnvironment");
                self.env_hooks
                    .entry(key)
                    .or_default()
                    .push((code, env.clone()));
                true
            }
            // ---- other hooks and patches act on token lists folio does not have: dropped
            "BeforeBeginEnvironment"
            | "AfterEndEnvironment"
            | "patchcmd"
            | "pretocmd"
            | "apptocmd"
            | "preto"
            | "gpreto"
            | "epreto"
            | "xpreto"
            | "robustify"
            | "undef"
            | "gundef"
            | "csundef"
            | "csgundef"
            | "listadd"
            | "listgadd"
            | "listeadd"
            | "listxadd" => true,
            _ => false,
        }
    }

    /// Pushes argument `b` (if decided); `false` leaves the command to the document stage.
    fn decide(
        b: Branch,
        c: &Command,
        env: &EnvRef,
        cx: &super::Ctxt,
        stack: &mut Vec<Item>,
    ) -> bool {
        let Some(i) = b else { return false };
        Self::push_arg(c, i, env, cx, stack);
        true
    }

    /// The key of a boolean (`\if<name>`, shared with `\newif`) or a toggle.
    fn flag_key(
        &mut self,
        nm: &str,
        c: &Command,
        env: &EnvRef,
        cx: &super::Ctxt,
    ) -> Option<crate::ast::Sym> {
        let name = self.arg_text(c, 0, env, cx)?;
        let name = name.trim();
        if name.is_empty() {
            return None;
        }
        Some(if nm.contains("toggle") {
            self.sym(&format!("@tgl:{name}"))
        } else {
            self.sym(&format!("if{name}"))
        })
    }

    /// The control-sequence name tested by `\ifdef{\cs}` (or `\ifcsdef{name}`).
    fn cs_name(
        &mut self,
        by_name: bool,
        c: &Command,
        env: &EnvRef,
        cx: &super::Ctxt,
    ) -> Option<String> {
        if by_name {
            return self.arg_text(c, 0, env, cx);
        }
        let n = c.args.first().and_then(Arg::nodes)?;
        match n
            .iter()
            .find(|&&id| !matches!(self.src.kind(id), NodeKind::Space))
        {
            Some(&id) => match self.src.kind(id) {
                NodeKind::Command(cmd) => Some(self.src.str(cmd.name).to_owned()),
                _ => None,
            },
            None => None,
        }
    }

    fn arg_int(&mut self, c: &Command, i: usize, env: &EnvRef, cx: &super::Ctxt) -> Option<i64> {
        self.arg_text(c, i, env, cx)?.trim().parse().ok()
    }
}
