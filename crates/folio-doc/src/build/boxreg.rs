//! Box registers (SPEC §5.2 "Box registers"): `\setbox\r=\vbox{..}` (also `\hbox`,
//! `\vtop`) stores its material under the register instead of setting it where it
//! stands, and `\box\r`, `\unvbox\r`, `\unhbox\r`, `\copy\r` (and LaTeX's `\usebox`)
//! set the stored material there. The material is built when it is stored, so counters
//! and labels read then are the values of that moment. A box that starts with
//! `\unvbox\r` of its own register appends to it: the textbook idiom that collects
//! solutions while the exercises are read and prints them at the end
//! (`\setbox\answers=\vbox{\unvbox\answers\medskip\par #1\par}`, then
//! `\unvbox\answers`). Box dimensions (`\wd\r`, `\ht\r`) are not modelled.
//!
//! Entry points: [`Builder::setbox`] and [`Builder::use_box`], called from the
//! `build.rs::list` loop. Not here: `\sbox`/`\savebox` with `\newsavebox` (not
//! modelled) and the inline boxes themselves (`build.rs`, `typeset/inline.rs`).

use super::Builder;
use crate::packages::api::state;
use crate::tree::Node;
use folio_syntax::ast::ArgValue;
use folio_syntax::{NodeId, NodeKind};
use std::collections::HashMap;

/// The stored material of each box register, by the register's name.
#[derive(Default)]
struct BoxRegs(HashMap<String, Vec<Node>>);

impl Builder<'_> {
    /// The register named by the nodes at `ids[j..]` (`\r`, or a number `0`): its name
    /// and the index after it.
    fn box_register(&self, ids: &[NodeId], mut j: usize) -> Option<(String, usize)> {
        while j < ids.len() && matches!(self.ast.kind(ids[j]), NodeKind::Space) {
            j += 1;
        }
        match self.ast.kind(*ids.get(j)?) {
            NodeKind::Command(c) if c.args.is_empty() => Some((self.s(c.name).to_string(), j + 1)),
            NodeKind::Text(t) => {
                let t = self.s(*t);
                let digits: String = t.chars().take_while(char::is_ascii_digit).collect();
                (!digits.is_empty() && digits.len() == t.trim_end_matches('=').len())
                    .then(|| (digits, j + 1))
            }
            _ => None,
        }
    }

    /// `\setbox\r=\vbox{..}` at `ids[i]`: stores the box's material under `\r` and
    /// returns the index after the box; `None` (nothing consumed) for any other shape.
    pub(crate) fn setbox(&mut self, ids: &[NodeId], i: usize) -> Option<usize> {
        let (reg, mut j) = self.box_register(ids, i + 1)?;
        // the optional `=` (it may be glued to a numeric register: `0=`)
        loop {
            match ids.get(j).map(|&id| self.ast.kind(id)) {
                Some(NodeKind::Space) => j += 1,
                Some(NodeKind::Text(t)) if self.s(*t).trim() == "=" => j += 1,
                _ => break,
            }
        }
        let bx = *ids.get(j)?;
        let NodeKind::Command(c) = self.ast.kind(bx) else {
            return None;
        };
        if !matches!(self.s(c.name), "vbox" | "hbox" | "vtop") {
            return None;
        }
        let body: Vec<NodeId> = c
            .args
            .iter()
            .rev()
            .find_map(|a| match &a.value {
                ArgValue::Nodes(n) => Some(n.clone()),
                _ => None,
            })
            .unwrap_or_default();
        // `\unvbox\r` (or `\unhbox\r`, `\box\r`, `\copy\r`) of its own register first:
        // append
        let mut k = 0;
        while k < body.len() && matches!(self.ast.kind(body[k]), NodeKind::Space) {
            k += 1;
        }
        let append = body.get(k).is_some_and(|&b| {
            matches!(
                self.ast.command_name(b),
                Some("unvbox" | "unhbox" | "box" | "copy")
            ) && self
                .box_register(&body, k + 1)
                .is_some_and(|(r, _)| r == reg)
        });
        let rest = if append {
            let (_, after) = self.box_register(&body, k + 1)?;
            &body[after..]
        } else {
            &body[..]
        };
        let mut material = Vec::new();
        self.list(rest, &mut material);
        let regs = &mut state::<BoxRegs>(self).0;
        if append {
            regs.entry(reg).or_default().extend(material);
        } else {
            regs.insert(reg, material);
        }
        Some(j + 1)
    }

    /// `\box\r`, `\unvbox\r`, `\unhbox\r`, `\copy\r` or `\usebox{\r}` at `ids[i]`
    /// for a register `\setbox` stored: sets its material into `out` (`\copy` and
    /// `\usebox` keep it, the others empty the register) and returns the index after
    /// the register; `None` for a register nothing was stored in.
    pub(crate) fn use_box(
        &mut self,
        ids: &[NodeId],
        i: usize,
        out: &mut Vec<Node>,
    ) -> Option<usize> {
        let cmd = self.ast.command_name(ids[i])?.to_string();
        let (reg, j) = if cmd == "usebox" {
            let NodeKind::Command(c) = self.ast.kind(ids[i]) else {
                return None;
            };
            let arg = c.args.first().and_then(|a| match &a.value {
                ArgValue::Nodes(n) => Some(n.clone()),
                _ => None,
            })?;
            (self.box_register(&arg, 0)?.0, i + 1)
        } else {
            self.box_register(ids, i + 1)?
        };
        let keep = matches!(cmd.as_str(), "copy" | "unhcopy" | "unvcopy" | "usebox");
        let regs = &mut state::<BoxRegs>(self).0;
        let material = if keep {
            regs.get(&reg)?.clone()
        } else {
            regs.remove(&reg)?
        };
        out.extend(material);
        Some(j)
    }
}
