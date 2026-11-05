//! Citations and the bibliography list (SPEC §7.1): LaTeX's `\cite` and
//! `thebibliography`, and natbib's author–year and numerical citation commands with
//! its package options and `\bibliographystyle` punctuation.

use super::{hbox_to, Engine};
use crate::class;
use crate::tree::{BibItem, BibLabel, FontDecl, Node};
use folio_layout::{Glue, Node as LNode, Order, Scaled};

/// natbib's citation punctuation and mode (`\bibpunct`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NatCfg {
    /// natbib is loaded.
    pub natbib: bool,
    /// Numerical citations.
    pub numbers: bool,
    /// Superscript numbers.
    pub sup: bool,
    pub open: String,
    pub close: String,
    /// Separator between citations (`;` or `,`).
    pub sep: String,
    /// Between author and year (`,`).
    pub aysep: String,
    /// Between years of one author (`,`).
    pub yysep: String,
    /// `sort` / `sort&compress`
    pub sort: bool,
    /// `compress` / `sort&compress`
    pub compress: bool,
}

/// natbib's options processed in declaration order (`\ProcessOptions`), then the
/// `\bibstyle@<style>` punctuation unless an option set `nobibstyle`.
pub(crate) fn natbib_config(
    opts: Option<&[String]>,
    style: Option<&str>,
    author_year: bool,
) -> NatCfg {
    let mut c = NatCfg {
        natbib: opts.is_some(),
        numbers: false,
        sup: false,
        open: "(".into(),
        close: ")".into(),
        sep: ";".into(),
        aysep: ",".into(),
        yysep: ",".into(),
        sort: false,
        compress: false,
    };
    let Some(opts) = opts else {
        c.numbers = true;
        c.open = "[".into();
        c.close = "]".into();
        c.sep = ",".into();
        return c;
    };
    let has = |o: &str| opts.iter().any(|x| x.trim() == o);
    c.sort = has("sort") || has("sort&compress");
    c.compress = has("compress") || has("sort&compress");
    let mut bibstyle = true;
    let round = |c: &mut NatCfg| {
        c.open = "(".into();
        c.close = ")".into();
    };
    let square = |c: &mut NatCfg| {
        c.open = "[".into();
        c.close = "]".into();
    };
    if has("numbers") {
        c.numbers = true;
        square(&mut c);
        c.sep = ",".into();
        bibstyle = false;
    }
    if has("super") {
        c.sup = true;
        c.numbers = true;
        c.open.clear();
        c.close.clear();
        bibstyle = false;
    }
    if has("authoryear") {
        c.numbers = false;
        round(&mut c);
        c.sep = ";".into();
        bibstyle = true;
    }
    if has("round") {
        round(&mut c);
        bibstyle = false;
    }
    if has("square") {
        square(&mut c);
        bibstyle = false;
    }
    if has("angle") {
        c.open = "<".into();
        c.close = ">".into();
        bibstyle = false;
    }
    if has("curly") {
        c.open = "{".into();
        c.close = "}".into();
        bibstyle = false;
    }
    if has("comma") {
        c.sep = ",".into();
        bibstyle = false;
    }
    if has("semicolon") || has("colon") {
        c.sep = ";".into();
        bibstyle = false;
    }
    if has("nobibstyle") {
        bibstyle = false;
    }
    if bibstyle {
        match style.unwrap_or("") {
            "plain" | "alpha" | "abbrv" | "unsrt" => {
                square(&mut c);
                c.sep = ",".into();
                c.numbers = true;
            }
            "plainnat" | "abbrvnat" | "unsrtnat" => {
                square(&mut c);
                c.sep = ",".into();
                c.numbers = false;
            }
            _ => {}
        }
    }
    // a \bibitem without an author-year label makes natbib numerical
    if !author_year {
        c.numbers = true;
    }
    c
}

impl Engine<'_> {
    fn nat_cfg(&self) -> NatCfg {
        let s = &self.doc.settings;
        natbib_config(
            s.packages.get("natbib").map(Vec::as_slice),
            s.bib.style.as_deref(),
            s.bib.author_year || s.bib.labels.is_empty(),
        )
    }

    fn label(&mut self, key: &str) -> Option<BibLabel> {
        let l = self.doc.settings.bib.labels.get(key).cloned();
        if l.is_none() {
            let k = format!("cite:{key}");
            if self.warned.insert(k) {
                self.diags.push(folio_diag::Diagnostic::new(
                    folio_diag::codes::DOC_UNDEFINED_CITE,
                    format!("citation `{key}` is undefined"),
                ));
            }
        }
        l
    }

    fn missing_cite(&mut self) {
        self.push_state();
        self.font_decl(FontDecl::Series(crate::tree::Series::Bold));
        self.text("?");
        self.pop_state();
    }

    fn short(&mut self, l: &BibLabel, long: bool, cap: bool) {
        let names = if long {
            l.long.clone().unwrap_or_else(|| l.short.clone())
        } else {
            l.short.clone()
        };
        if cap {
            let mut n = names;
            if let Some(Node::Text(t)) = n.first_mut() {
                let mut cs = t.chars();
                if let Some(f) = cs.next() {
                    *t = f.to_uppercase().chain(cs).collect();
                }
            }
            self.nodes(&n);
        } else {
            self.nodes(&names);
        }
    }

    /// A citation command (SPEC §7.1).
    pub(crate) fn cite(
        &mut self,
        cmd: &str,
        keys: &[String],
        notes: &(Option<Vec<Node>>, Option<Vec<Node>>),
    ) {
        let cfg = self.nat_cfg();
        let star = cmd.ends_with('*');
        let base = cmd.trim_end_matches('*');
        let cap = base.starts_with(char::is_uppercase);
        let base = base.to_lowercase();
        let (pre, post) = notes;
        let space = |e: &mut Self| e.space();
        let post_note = |e: &mut Self| {
            if let Some(p) = post {
                e.text(",");
                e.space();
                e.nodes(p);
            }
        };
        let pre_note = |e: &mut Self| {
            if let Some(p) = pre {
                e.nodes(p);
                e.space();
            }
        };
        let labels: Vec<Option<BibLabel>> = keys.iter().map(|k| self.label(k)).collect();
        let base = if base == "cite" {
            if cfg.numbers || !cfg.natbib {
                "citep".to_string()
            } else {
                "citet".to_string()
            }
        } else {
            base
        };
        match base.as_str() {
            "citeauthor" => {
                for (i, l) in labels.iter().enumerate() {
                    if i > 0 {
                        self.text(&cfg.sep);
                        space(self);
                    }
                    match l {
                        Some(l) => self.short(l, star, cap),
                        None => self.missing_cite(),
                    }
                }
            }
            "citeyear" | "citeyearpar" => {
                if base == "citeyearpar" {
                    self.text(&cfg.open);
                    pre_note(self);
                }
                for (i, l) in labels.iter().enumerate() {
                    if i > 0 {
                        self.text(&cfg.sep);
                        space(self);
                    }
                    match l {
                        Some(l) => self.nodes(&l.year),
                        None => self.missing_cite(),
                    }
                }
                if base == "citeyearpar" {
                    post_note(self);
                    self.text(&cfg.close);
                }
            }
            "citet" | "citealt" if !cfg.numbers => {
                let paren = base == "citet";
                for (i, l) in labels.iter().enumerate() {
                    if i > 0 {
                        self.text(&cfg.sep);
                        space(self);
                    }
                    let Some(l) = l else {
                        self.missing_cite();
                        continue;
                    };
                    if i == 0 {
                        pre_note(self);
                    }
                    self.short(l, star, cap && i == 0);
                    self.tie();
                    if paren {
                        self.text(&cfg.open);
                    }
                    self.nodes(&l.year);
                    if i + 1 == labels.len() {
                        post_note(self);
                    }
                    if paren {
                        self.text(&cfg.close);
                    }
                }
            }
            "citet" | "citealt" => {
                // numerical: Author [n]
                for (i, l) in labels.iter().enumerate() {
                    if i > 0 {
                        self.text(&cfg.sep);
                        space(self);
                    }
                    let Some(l) = l else {
                        self.missing_cite();
                        continue;
                    };
                    self.short(l, star, cap && i == 0);
                    self.tie();
                    self.text(&cfg.open);
                    self.nodes(&l.num);
                    if i + 1 == labels.len() {
                        post_note(self);
                    }
                    self.text(&cfg.close);
                }
            }
            _ => {
                // citep, citealp, citenum, parencite, ...
                let brackets = base != "citealp" && base != "citenum";
                if cfg.sup && brackets {
                    self.cite_super(&labels);
                    return;
                }
                if brackets {
                    self.text(&cfg.open);
                }
                pre_note(self);
                if (cfg.numbers || !cfg.natbib) && (cfg.sort || cfg.compress) {
                    self.cite_numbers_sorted(&labels, &cfg);
                    post_note(self);
                    if brackets {
                        self.text(&cfg.close);
                    }
                    return;
                }
                let mut prev_short: Option<String> = None;
                for (i, l) in labels.iter().enumerate() {
                    let Some(l) = l else {
                        if i > 0 {
                            self.text(&cfg.sep);
                            space(self);
                        }
                        self.missing_cite();
                        prev_short = None;
                        continue;
                    };
                    if cfg.numbers || !cfg.natbib {
                        if i > 0 {
                            self.text(&cfg.sep);
                            space(self);
                        }
                        self.nodes(&l.num);
                        continue;
                    }
                    let sh = crate::tree::plain_text(&l.short);
                    if prev_short.as_deref() == Some(sh.as_str()) {
                        // natbib merges the years of one author: (Knuth, 1984, 1986)
                        self.text(&cfg.yysep);
                        space(self);
                        self.nodes(&l.year);
                        continue;
                    }
                    if i > 0 {
                        self.text(&cfg.sep);
                        space(self);
                    }
                    self.short(l, star, cap && i == 0);
                    self.text(&cfg.aysep);
                    space(self);
                    self.nodes(&l.year);
                    prev_short = Some(sh);
                }
                post_note(self);
                if brackets {
                    self.text(&cfg.close);
                }
            }
        }
    }

    /// natbib's `sort`/`compress`: numbers in order, runs of three or more as `1–3`.
    fn cite_numbers_sorted(&mut self, labels: &[Option<BibLabel>], cfg: &NatCfg) {
        let mut nums: Vec<(i64, Vec<Node>)> = Vec::new();
        let mut other: Vec<Option<Vec<Node>>> = Vec::new();
        for l in labels {
            match l {
                Some(l) => match crate::tree::plain_text(&l.num).trim().parse::<i64>() {
                    Ok(n) => nums.push((n, l.num.clone())),
                    Err(_) => other.push(Some(l.num.clone())),
                },
                None => other.push(None),
            }
        }
        if cfg.sort {
            nums.sort_by_key(|x| x.0);
        }
        let mut parts: Vec<Vec<Node>> = Vec::new();
        let mut i = 0;
        while i < nums.len() {
            let mut j = i;
            while cfg.compress && j + 1 < nums.len() && nums[j + 1].0 == nums[j].0 + 1 {
                j += 1;
            }
            if j >= i + 2 {
                let mut p = nums[i].1.clone();
                p.push(Node::Text("\u{2013}".into()));
                p.extend(nums[j].1.iter().cloned());
                parts.push(p);
                i = j + 1;
            } else {
                parts.push(nums[i].1.clone());
                i += 1;
            }
        }
        let mut first = true;
        for p in parts.into_iter().map(Some).chain(other) {
            if !first {
                self.text(&cfg.sep);
                self.space();
            }
            first = false;
            match p {
                Some(p) => self.nodes(&p),
                None => self.missing_cite(),
            }
        }
    }

    fn cite_super(&mut self, labels: &[Option<BibLabel>]) {
        let mut nodes = Vec::new();
        for (i, l) in labels.iter().enumerate() {
            if i > 0 {
                nodes.push(Node::Text(",".into()));
            }
            match l {
                Some(l) => nodes.extend(l.num.iter().cloned()),
                None => nodes.push(Node::Text("?".into())),
            }
        }
        let mut body = vec![Node::Font(FontDecl::Size(crate::tree::Size::Script))];
        body.extend(nodes);
        self.node(&Node::Box {
            kind: crate::tree::BoxKind::Raise(crate::tree::LengthExpr("1ex".into())),
            body,
        });
    }

    fn tie(&mut self) {
        self.node(&Node::Tie);
    }

    /// `thebibliography` (LaTeX's, or natbib's) (SPEC §7.1).
    pub(crate) fn bibliography(&mut self, items: &[BibItem]) {
        if items.is_empty() {
            return;
        }
        let cfg = self.nat_cfg();
        let book = matches!(self.doc.class.name.as_str(), "report" | "book");
        let name_key = if book { "bibname" } else { "refname" };
        let title = self
            .doc
            .settings
            .names
            .get(name_key)
            .cloned()
            .unwrap_or_else(|| crate::build::default_name(name_key, "").to_string());
        self.node(&Node::Heading {
            level: if book { 0 } else { 1 },
            number: None,
            title: vec![Node::Text(title)],
            mark: String::new(),
            anchor: String::new(),
            appendix: false,
        });
        let size = self.doc.class.size;
        let lp = class::list_params(size, 1);
        // \list: \topsep (+\partopsep in vertical mode); natbib's \bibsep = \itemsep +
        // \parsep of \@listi; \parsep 0
        let bibsep = Glue {
            width: lp.item_sep.width + lp.par_sep.width,
            stretch: lp.item_sep.stretch + lp.par_sep.stretch,
            shrink: lp.item_sep.shrink + lp.par_sep.shrink,
            ..lp.item_sep
        };
        let item_sep = if cfg.natbib { bibsep } else { lp.item_sep };
        self.par_end();
        let parskip = self.register("parskip").unwrap_or(Glue::ZERO);
        let top = Glue {
            width: lp.top_sep.width + lp.par_top_sep.width + parskip.width,
            stretch: lp.top_sep.stretch + lp.par_top_sep.stretch + parskip.stretch,
            shrink: lp.top_sep.shrink + lp.par_top_sep.shrink + parskip.shrink,
            ..lp.top_sep
        };
        self.addvspace(top);
        self.push_state();
        self.st_mut().lengths.insert("parindent".into(), Glue::ZERO);
        self.st_mut().lengths.insert("parskip".into(), Glue::ZERO);
        let em = self.em();
        self.st_mut().sloppy = Some(em.mul_int(3));
        let author_year = cfg.natbib && !cfg.numbers;
        // label width: the widest `[n]` (\settowidth\labelwidth{\@biblabel{widest}})
        let label_sep = self.register("labelsep").map_or(em.div_int(2), |g| g.width);
        let mut label_w = Scaled::ZERO;
        let mut labels = Vec::new();
        if !author_year {
            for it in items {
                let num = self
                    .doc
                    .settings
                    .bib
                    .labels
                    .get(&it.key)
                    .map(|l| l.num.clone())
                    .unwrap_or_default();
                let mut n = vec![Node::Text("[".into())];
                n.extend(num);
                n.push(Node::Text("]".into()));
                let b = self.hbox_of(&n);
                label_w = label_w.max(b.width);
                labels.push(b);
            }
        }
        for (i, it) in items.iter().enumerate() {
            if i > 0 {
                self.addvspace(item_sep);
            }
            let hang = if author_year { em } else { label_w + label_sep };
            self.par_override = Some(super::blocks::ParOverride {
                inter_line: 0,
                raggedright: false,
                hang: Some(hang),
            });
            if let Some(c) = self.ctx.last_mut() {
                c.no_indent_next = true;
            }
            self.ensure_par();
            if !author_year {
                let b = labels[i].clone();
                let lb = hbox_to(vec![b.into_hlist(), LNode::glue(fil())], label_w);
                self.push_node(lb.into_hlist());
                self.push_node(LNode::kern(label_sep));
            }
            self.anchor(&format!("cite.{}", it.key));
            self.nodes(&it.text);
            // natbib's \sfcode`\.\@m: no extra space after periods (initials)
            if cfg.natbib {
                if let Some(p) = self.cur_par() {
                    let mut items = Vec::with_capacity(p.items.len());
                    for i in std::mem::take(&mut p.items) {
                        let dot = matches!(i, super::inline::HItem::Char(_, 46));
                        items.push(i);
                        if dot {
                            items.push(super::inline::HItem::Sf(1000));
                        }
                    }
                    p.items = items;
                }
            }
            self.par_end();
        }
        self.pop_state();
        self.par_end();
        self.addvspace(top);
        if let Some(c) = self.ctx.last_mut() {
            c.endpe = true;
        }
    }
}

fn fil() -> Glue {
    Glue {
        stretch: Scaled::pt(1),
        stretch_order: Order::Fil,
        ..Glue::ZERO
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn o(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn s7_1_natbib_bibstyle_punctuation() {
        // no options: \bibstyle{abbrvnat} gives [Author, Year; ...] with commas
        let c = natbib_config(Some(&[]), Some("abbrvnat"), true);
        assert_eq!(
            (c.open.as_str(), c.close.as_str(), c.sep.as_str()),
            ("[", "]", ",")
        );
        assert!(!c.numbers);
        // round,authoryear: nobibstyle, round, semicolon
        let c = natbib_config(Some(&o(&["round", "authoryear"])), Some("plainnat"), true);
        assert_eq!((c.open.as_str(), c.sep.as_str()), ("(", ";"));
        // numbers
        let c = natbib_config(Some(&o(&["numbers"])), Some("plainnat"), true);
        assert!(c.numbers);
        assert_eq!(c.open, "[");
        // labels without author-year force numbers
        let c = natbib_config(Some(&[]), Some("plain"), false);
        assert!(c.numbers);
        // no natbib: LaTeX's [1, 2]
        let c = natbib_config(None, Some("plain"), false);
        assert!(c.numbers && !c.natbib);
    }
}
