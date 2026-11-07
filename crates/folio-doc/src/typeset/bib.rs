//! Citations and the bibliography list (SPEC §7.1): LaTeX's `\cite` and
//! `thebibliography`, and natbib's author–year and numerical citation commands with
//! its package options and `\bibliographystyle` punctuation; the size a style's own
//! `\thebibliography` selects (`style_bib_font`) and its skips before the heading
//! (`Engine::style_bib_preskip`).

use super::{hbox_nat, hbox_to, Engine};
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
    /// Text after the separator's space (`IEEEtran`'s `[1], [2]`: `],` + space + `[`).
    pub sep_after: String,
    /// The space after the separator: cite.sty's `\citepunct` is a thin `.13em` (its
    /// `space` option: an interword space, `nospace`: none).
    pub sep_space: SepSpace,
}

/// The space after a citation separator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SepSpace {
    /// An interword space.
    Word,
    /// cite.sty's `\hskip.13em plus.1em minus.1em`.
    Thin,
    /// None.
    None,
}

/// natbib's options processed in declaration order (`\ProcessOptions`), then the
/// `\bibstyle@<style>` punctuation unless an option set `nobibstyle` or the document
/// called `\setcitestyle`/`\bibpunct` (natbib's `\NAT@@setcites` gobbles `\bibstyle`),
/// then those calls in order (`cite_style`: `(key, value)` pairs).
pub(crate) fn natbib_config(
    opts: Option<&[String]>,
    style: Option<&str>,
    author_year: bool,
    cite_style: &[(String, String)],
) -> NatCfg {
    let mut c = NatCfg {
        sep_after: String::new(),
        sep_space: SepSpace::Word,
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
    if has("nobibstyle") || !cite_style.is_empty() {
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
    for (k, v) in cite_style {
        match (k.as_str(), v.as_str()) {
            ("round", _) => round(&mut c),
            ("square", _) => square(&mut c),
            ("angle", _) => {
                c.open = "<".into();
                c.close = ">".into();
            }
            ("curly", _) => {
                c.open = "{".into();
                c.close = "}".into();
            }
            ("semicolon" | "colon", _) => c.sep = ";".into(),
            ("comma", _) => c.sep = ",".into(),
            ("authoryear", _) => c.numbers = false,
            ("numbers", _) => {
                c.numbers = true;
                c.sup = false;
            }
            ("super", _) => {
                c.numbers = true;
                c.sup = true;
            }
            // acmart's \setcitestyle also takes the sorting options
            ("sort", _) => c.sort = true,
            ("nosort", _) => c.sort = false,
            ("compress", _) => c.compress = true,
            ("nocompress", _) => c.compress = false,
            ("sort&compress", _) => {
                c.sort = true;
                c.compress = true;
            }
            ("open", v) => c.open = v.into(),
            ("close", v) => c.close = v.into(),
            ("citesep", v) => c.sep = v.into(),
            ("aysep", v) => c.aysep = v.into(),
            ("yysep", v) => c.yysep = v.into(),
            // \bibpunct's fourth argument: n numbers, s superscripts, else author-year
            ("mode", v) => {
                c.numbers = v == "n" || v == "s";
                c.sup = v == "s";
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

/// The size a style's redefined `\thebibliography` selects (SPEC §7.1): the first size
/// command of its begin code (`\ifx` operands skipped), a `\fontsize{a}{b}`, or a macro
/// defined as LaTeX 2.09's `\@setsize\x{skip}\ypt\@ypt` (acl.sty's `\@normalsize`).
fn style_bib_font(names: &std::collections::BTreeMap<String, String>) -> Option<FontDecl> {
    let src = names.get("thebibliography")?;
    let cmds = control_words(src);
    let mut i = 0;
    while i < cmds.len() {
        let (name, rest) = &cmds[i];
        if name == "ifx" {
            i += 3;
            continue;
        }
        if let Some(sz) = crate::tree::Size::from_command(name) {
            return Some(FontDecl::Size(sz));
        }
        if name == "fontsize" || name == "@setsize" {
            return setsize(name, rest);
        }
        if let Some(def) = names.get(name.as_str()) {
            if let Some((n, r)) = control_words(def)
                .into_iter()
                .find(|(n, _)| n == "@setsize" || n == "fontsize")
            {
                return setsize(&n, &r);
            }
        }
        i += 1;
    }
    None
}

/// The control words of `src`, each with the text after it.
fn control_words(src: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = src;
    while let Some(k) = rest.find('\\') {
        let after = &rest[k + 1..];
        let n = after
            .find(|c: char| !(c.is_ascii_alphabetic() || c == '@'))
            .unwrap_or(after.len());
        if n > 0 {
            out.push((after[..n].to_string(), after[n..].to_string()));
        }
        rest = &after[n.max(1).min(after.len())..];
    }
    out
}

/// The `\leftmargin` a style's redefined `\thebibliography` gives its list (SPEC §7.1):
/// the length of `\setlength{\leftmargin}{x}` or `\leftmargin x` (a control word or
/// a dimension), as source text.
fn style_bib_leftmargin(names: &std::collections::BTreeMap<String, String>) -> Option<String> {
    let src = names.get("thebibliography")?;
    if let Some(i) = src.find("\\setlength{\\leftmargin}") {
        let rest = src[i + "\\setlength{\\leftmargin}".len()..].trim_start();
        let inner = rest.strip_prefix('{')?;
        let mut depth = 0usize;
        for (k, c) in inner.char_indices() {
            match c {
                '{' => depth += 1,
                '}' if depth == 0 => return Some(inner[..k].trim().to_string()),
                '}' => depth -= 1,
                _ => {}
            }
        }
        return None;
    }
    let i = src.find("\\leftmargin")?;
    let rest = src[i + "\\leftmargin".len()..].trim_start();
    let rest = rest.strip_prefix('=').unwrap_or(rest).trim_start();
    if let Some(cs) = rest.strip_prefix('\\') {
        let n = cs
            .find(|c: char| !(c.is_ascii_alphabetic() || c == '@'))
            .unwrap_or(cs.len());
        return (n > 0).then(|| format!("\\{}", &cs[..n]));
    }
    let n = rest
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
        .unwrap_or(rest.len());
    let unit = rest[n..].get(..2)?;
    (n > 0 && unit.chars().all(|c| c.is_ascii_alphabetic()))
        .then(|| format!("{}{unit}", &rest[..n]))
}

/// `\fontsize{a}{b}` or `\@setsize\x{b}\apt\@apt` (`rest`: the text after the name;
/// arguments braced or single control words, as printed).
fn setsize(name: &str, rest: &str) -> Option<FontDecl> {
    let mut args = Vec::new();
    let mut r = rest;
    while args.len() < 4 {
        r = r.trim_start();
        if let Some(inner) = r.strip_prefix('{') {
            let e = inner.find('}')?;
            args.push(inner[..e].trim().to_string());
            r = &inner[e + 1..];
        } else if let Some(after) = r.strip_prefix('\\') {
            let n = after
                .find(|c: char| !(c.is_ascii_alphabetic() || c == '@'))
                .unwrap_or(after.len());
            args.push(format!("\\{}", &after[..n]));
            r = &after[n..];
        } else {
            break;
        }
    }
    let pt = |v: &str| {
        let v = crate::build::replace_constants(v);
        let v = v.trim();
        let v = if v.ends_with(|c: char| c.is_ascii_digit() || c == '.') {
            format!("{v}pt")
        } else {
            v.to_string()
        };
        Scaled::parse(&v)
    };
    // \fontsize{size}{skip}; \@setsize\name{skip}\size\@size
    let (a, b) = if name == "fontsize" {
        (args.first()?, args.get(1)?)
    } else {
        (args.get(2)?, args.get(1)?)
    };
    Some(FontDecl::Exact {
        size: pt(a)?.0,
        skip: pt(b)?.0,
    })
}

impl Engine<'_> {
    /// The space a style's `\thebibliography` adds before its heading (SPEC §7.1): its
    /// `\vskip`s of `\parskip`, `\baselineskip` (the body's before its size selection,
    /// the new size's after) or a length, up to the `\section`; a negative last one is
    /// taken back by the heading's `\addvspace` (`\@xaddvskip`). acl.sty:
    /// `\vskip\parskip\vskip\baselineskip` (body) `..\vskip-\parskip\vskip-\baselineskip`
    /// (new) leaves one body `\baselineskip` above `References`.
    fn style_bib_preskip(&mut self) -> Option<Scaled> {
        let names = &self.doc.settings.names;
        let src = names.get("thebibliography")?;
        let cmds = control_words(src);
        let size = style_bib_font(names);
        let body_bs = self.baselineskip().width;
        let parskip = self.register("parskip").map_or(Scaled::ZERO, |g| g.width);
        let new_bs = match size {
            Some(d) => {
                self.push_state();
                self.font_decl(d);
                let b = self.baselineskip().width;
                self.pop_state();
                b
            }
            None => body_bs,
        };
        let names = &self.doc.settings.names;
        let mut skips: Vec<Scaled> = Vec::new();
        let mut after_size = false;
        let mut i = 0;
        while i < cmds.len() {
            let (name, rest) = &cmds[i];
            match name.as_str() {
                "section" | "chapter" | "list" => break,
                "ifx" => {
                    i += 3;
                    continue;
                }
                "vskip" => {
                    let r = rest.trim_start();
                    let (neg, r) = match r.strip_prefix('-') {
                        Some(r) => (true, r.trim_start()),
                        None => (false, r),
                    };
                    let v = if let Some((n, _)) = r
                        .strip_prefix('\\')
                        .and_then(|_| control_words(r).into_iter().next())
                    {
                        match n.as_str() {
                            "parskip" => Some(parskip),
                            "baselineskip" => Some(if after_size { new_bs } else { body_bs }),
                            _ => None,
                        }
                    } else {
                        let d: String = r
                            .chars()
                            .take_while(|c| c.is_ascii_digit() || *c == '.')
                            .collect();
                        Scaled::parse(&format!("{d}pt"))
                    };
                    if let Some(v) = v {
                        skips.push(if neg { -v } else { v });
                    }
                    if r.starts_with('\\') {
                        i += 1; // the register's own control word
                    }
                }
                n if crate::tree::Size::from_command(n).is_some()
                    || n == "fontsize"
                    || n == "@setsize"
                    || names
                        .get(n)
                        .is_some_and(|d| d.contains("@setsize") || d.contains("fontsize")) =>
                {
                    after_size = true;
                }
                _ => {}
            }
            i += 1;
        }
        let last = *skips.last()?;
        let sum = skips.iter().fold(Scaled::ZERO, |a, b| a + *b);
        let extra = if last < Scaled::ZERO { sum - last } else { sum };
        (extra > Scaled::ZERO).then_some(extra)
    }

    fn nat_cfg(&self) -> NatCfg {
        let s = &self.doc.settings;
        let mut c = natbib_config(
            s.packages.get("natbib").map(Vec::as_slice),
            s.bib.punct_style.as_deref(),
            s.bib.author_year || s.bib.labels.is_empty(),
            &s.bib.cite_style,
        );
        if let Some(o) = s.packages.get("cite").filter(|_| !c.natbib) {
            // cite.sty (SPEC §7.1): sorted, ranges compressed, `,` + a thin space
            let has = |k: &str| o.iter().any(|x| x == k);
            c.sort = !has("nosort");
            c.compress = !has("nocompress");
            c.sep_space = if has("space") {
                SepSpace::Word
            } else if has("nospace") {
                SepSpace::None
            } else {
                SepSpace::Thin
            };
            if has("super") || has("superscript") {
                c.sup = true;
            }
        }
        if !c.natbib && s.class_style.module == Some("IEEEtran") {
            // IEEEtran's \@citess: every number in its own brackets, `[1], [2]`
            c.sep = "],".into();
            c.sep_after = "[".into();
        }
        c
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
    /// A part of a citation (names, year or number) linked to the entry of `key`, as
    /// natbib does with hyperref: each part is its own link (SPEC §8).
    fn cite_part(&mut self, key: &str, f: impl FnOnce(&mut Self)) {
        self.linked(Some(format!("cite.{key}")), super::links::LinkKind::Cite, f);
    }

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
        // cite.sty's `\citen`/`\citeonline`: the numbers alone
        let base = if base == "citen" || base == "citeonline" {
            "citenum".to_string()
        } else {
            base
        };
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
                        Some(l) => self.cite_part(&keys[i], |e| e.short(l, star, cap)),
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
                        Some(l) => self.cite_part(&keys[i], |e| e.nodes(&l.year)),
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
                    self.cite_part(&keys[i], |e| e.short(l, star, cap && i == 0));
                    self.tie();
                    if paren {
                        self.text(&cfg.open);
                    }
                    self.cite_part(&keys[i], |e| e.nodes(&l.year));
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
                    self.cite_part(&keys[i], |e| e.short(l, star, cap && i == 0));
                    self.tie();
                    self.text(&cfg.open);
                    self.cite_part(&keys[i], |e| e.nodes(&l.num));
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
                    let k = keys.first().cloned().unwrap_or_default();
                    self.cite_part(&k, |e| e.cite_super(&labels));
                    return;
                }
                if brackets {
                    self.text(&cfg.open);
                }
                pre_note(self);
                if (cfg.numbers || !cfg.natbib) && (cfg.sort || cfg.compress) {
                    self.cite_numbers_sorted(&labels, keys, &cfg);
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
                            self.cite_sep_space(cfg.sep_space);
                            if !cfg.sep_after.is_empty() {
                                self.text(&cfg.sep_after);
                            }
                        }
                        self.cite_part(&keys[i], |e| e.nodes(&l.num));
                        continue;
                    }
                    let sh = crate::tree::plain_text(&l.short);
                    if prev_short.as_deref() == Some(sh.as_str()) {
                        // natbib merges the years of one author: (Knuth, 1984, 1986)
                        self.text(&cfg.yysep);
                        space(self);
                        self.cite_part(&keys[i], |e| e.nodes(&l.year));
                        continue;
                    }
                    if i > 0 {
                        self.text(&cfg.sep);
                        space(self);
                    }
                    self.cite_part(&keys[i], |e| e.short(l, star, cap && i == 0));
                    self.text(&cfg.aysep);
                    space(self);
                    self.cite_part(&keys[i], |e| e.nodes(&l.year));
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
    fn cite_numbers_sorted(&mut self, labels: &[Option<BibLabel>], keys: &[String], cfg: &NatCfg) {
        // each number links to its entry; a range `1–3` links its two ends (natbib)
        let mut nums: Vec<(i64, Vec<Node>, &str)> = Vec::new();
        let mut other: Vec<Option<(Vec<Node>, &str)>> = Vec::new();
        for (l, k) in labels.iter().zip(keys) {
            match l {
                Some(l) => match crate::tree::plain_text(&l.num).trim().parse::<i64>() {
                    Ok(n) => nums.push((n, l.num.clone(), k.as_str())),
                    Err(_) => other.push(Some((l.num.clone(), k.as_str()))),
                },
                None => other.push(None),
            }
        }
        if cfg.sort {
            nums.sort_by_key(|x| x.0);
        }
        let mut parts: Vec<Vec<(Vec<Node>, Option<&str>)>> = Vec::new();
        let mut i = 0;
        while i < nums.len() {
            let mut j = i;
            while cfg.compress && j + 1 < nums.len() && nums[j + 1].0 == nums[j].0 + 1 {
                j += 1;
            }
            if j >= i + 2 {
                parts.push(vec![
                    (nums[i].1.clone(), Some(nums[i].2)),
                    (vec![Node::Text("\u{2013}".into())], None),
                    (nums[j].1.clone(), Some(nums[j].2)),
                ]);
                i = j + 1;
            } else {
                parts.push(vec![(nums[i].1.clone(), Some(nums[i].2))]);
                i += 1;
            }
        }
        let others = other
            .into_iter()
            .map(|o| o.map(|(n, k)| vec![(n, Some(k))]));
        let mut first = true;
        for p in parts.into_iter().map(Some).chain(others) {
            if !first {
                self.text(&cfg.sep);
                self.cite_sep_space(cfg.sep_space);
            }
            first = false;
            match p {
                Some(p) => {
                    for (n, k) in p {
                        match k {
                            Some(k) => self.cite_part(k, |e| e.nodes(&n)),
                            None => self.nodes(&n),
                        }
                    }
                }
                None => self.missing_cite(),
            }
        }
    }

    fn cite_sep_space(&mut self, s: SepSpace) {
        match s {
            SepSpace::Word => self.space(),
            SepSpace::Thin => {
                let em = self.em();
                self.push_node(LNode::glue(Glue::new(
                    em.xn_over_d(13, 100),
                    em.xn_over_d(1, 10),
                    em.xn_over_d(1, 10),
                )));
            }
            SepSpace::None => {}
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
        let book = self.doc.class.has_chapters();
        let name_key = if book { "bibname" } else { "refname" };
        let title = self
            .doc
            .settings
            .names
            .get(name_key)
            .cloned()
            .unwrap_or_else(|| crate::build::default_name(name_key, "").to_string());
        if let Some(k) = self.style_bib_preskip() {
            // a kern: the heading's \addvspace adds its whole skip after it
            self.par_end();
            self.vpush(LNode::kern(k));
        }
        self.node(&Node::Heading(Box::new(crate::tree::Heading {
            level: if book { 0 } else { 1 },
            number: None,
            title: vec![Node::Text(title)],
            mark: String::new(),
            anchor: String::new(),
            appendix: false,
            star: false,
        })));
        // the first-level list parameters in effect: a class module's (acmart: \itemsep
        // and \parsep 0pt) or the preamble's, else the size's
        let kernel = self.doc.settings.class_style.module.is_none();
        let llncs = self.doc.settings.class_style.module == Some("llncs");
        let lp = if !self.standard_lists() {
            class::list_params(self.doc.class.size, 1)
        } else if llncs && !cfg.natbib {
            // llncs's thebibliography is a \list after its `\small`, whose `\@listi`
            // sets `\topsep 8pt plus2pt minus4pt`, `\parsep 0pt plus1pt minus1pt`,
            // `\itemsep 0pt`
            class::ListParams {
                top_sep: Glue::new(Scaled::pt(8), Scaled::pt(2), Scaled::pt(4)),
                par_sep: Glue::new(Scaled::ZERO, Scaled::pt(1), Scaled::pt(1)),
                item_sep: Glue::ZERO,
                ..class::list_params(self.doc.class.size, 1)
            }
        } else if cfg.natbib {
            self.list_skips(1, false)
        } else if kernel {
            self.list_params_of_list(1)
        } else {
            // a class module's own bibliography list (IEEEtran's): its size's skips
            class::list_params(self.doc.class.size, 1)
        };
        // \list: \topsep (+\partopsep in vertical mode); natbib's \bibsep = \itemsep +
        // \parsep of \@listi, unless the document sets it; \parsep 0
        let bibsep = self.preamble_length("bibsep").unwrap_or(Glue {
            width: lp.item_sep.width + lp.par_sep.width,
            stretch: lp.item_sep.stretch + lp.par_sep.stretch,
            shrink: lp.item_sep.shrink + lp.par_sep.shrink,
            ..lp.item_sep
        });
        // the kernel's thebibliography is a \list too: \itemsep plus the \parskip of its
        // paragraphs (\parsep) between items, as natbib's \bibsep
        // biblatex's list (D-211): `\itemsep\bibitemsep` (the list's `\itemsep`) and
        // `\parsep\bibparsep` (0pt)
        let item_sep = if self.doc.settings.bib.biblatex {
            lp.item_sep
        } else if cfg.natbib || kernel {
            bibsep
        } else {
            lp.item_sep
        };
        self.par_end();
        let parskip = self.register("parskip").unwrap_or(Glue::ZERO);
        let top = Glue {
            width: lp.top_sep.width + lp.par_top_sep.width + parskip.width,
            stretch: lp.top_sep.stretch + lp.par_top_sep.stretch + parskip.stretch,
            shrink: lp.top_sep.shrink + lp.par_top_sep.shrink + parskip.shrink,
            ..lp.top_sep
        };
        // the list's `\@topsepadd` (`\@endparenv` adds it at the end)
        let end_skip = Glue {
            width: lp.top_sep.width + lp.par_top_sep.width,
            stretch: lp.top_sep.stretch + lp.par_top_sep.stretch,
            shrink: lp.top_sep.shrink + lp.par_top_sep.shrink,
            ..lp.top_sep
        };
        if self.ctx.last().is_some_and(|c| c.nobreak) {
            // right after the heading (`\if@nobreak`): the first `\item` is `\@nbitem`,
            // `\addvspace{\@outerparskip - \parskip}` with the list's `\parskip\parsep`
            // (natbib's \parsep 0pt), not `\@topsep` (SPEC §7.1)
            let ps = if cfg.natbib || self.doc.settings.bib.biblatex {
                Glue::ZERO
            } else {
                lp.par_sep
            };
            self.addvspace(Glue {
                width: parskip.width - ps.width,
                stretch: parskip.stretch - ps.stretch,
                shrink: parskip.shrink - ps.shrink,
                ..parskip
            });
            if ps.width != Scaled::ZERO {
                // the first item's `\parskip` (= `\parsep`; the items here set none)
                self.vskip(ps);
            }
        } else {
            self.addvspace(top);
        }
        self.push_state();
        if let Some(sz) = self.doc.settings.class_style.bib_size {
            // the class's bibliography size (IEEEtran \footnotesize, llncs \small)
            self.font_decl(FontDecl::Size(sz));
        }
        if let Some(d) = style_bib_font(&self.doc.settings.names) {
            // a style's own `\def\thebibliography` that selects a size (acl.sty:
            // `\def\baselinestretch{1}` and its 2.09 `\@normalsize`, 10pt on 11pt)
            self.font_decl(d);
        }
        // a style's own list margin (acl.sty: `\setlength{\leftmargin}{\parindent}`,
        // read before the list's `\parindent\listparindent`; 0pt under parskip.sty)
        let style_hang = style_bib_leftmargin(&self.doc.settings.names).map(|e| self.dimen_of(&e));
        self.st_mut().lengths.insert("parindent".into(), Glue::ZERO);
        self.st_mut().lengths.insert("parskip".into(), Glue::ZERO);
        let em = self.em();
        self.st_mut().sloppy = Some(em.mul_int(3));
        // thebibliography (kernel and natbib): \clubpenalty4000 \widowpenalty4000
        for k in ["#clubpenalty", "#widowpenalty"] {
            self.st_mut()
                .lengths
                .insert(k.into(), Glue::fixed(Scaled(4000)));
        }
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
                // a class's `\@biblabel` (`#1.`, SPEC §5.8 "Redefinitions"); natbib
                // sets its own
                let (open, close) = match &self.doc.settings.kernel.biblabel {
                    Some((a, b)) if !cfg.natbib => (a.clone(), b.clone()),
                    // llncs's thebibliography: `\def\@biblabel##1{##1.}`
                    _ if llncs && !cfg.natbib => (String::new(), ".".to_string()),
                    _ => ("[".to_string(), "]".to_string()),
                };
                let mut n = vec![Node::Text(open)];
                n.extend(num);
                n.push(Node::Text(close));
                let b = self.hbox_of(&n);
                label_w = label_w.max(b.width);
                labels.push(b);
            }
            // `\settowidth\labelwidth{\@biblabel{#1}}` of `\begin{thebibliography}{#1}`:
            // the argument's width, not the widest label's (proportional digits differ)
            if let Some(w) = self.doc.settings.bib.widest.clone() {
                let (open, close) = match &self.doc.settings.kernel.biblabel {
                    Some((a, b)) if !cfg.natbib => (a.clone(), b.clone()),
                    // llncs's thebibliography: `\def\@biblabel##1{##1.}`
                    _ if llncs && !cfg.natbib => (String::new(), ".".to_string()),
                    _ => ("[".to_string(), "]".to_string()),
                };
                let mut n = vec![Node::Text(open)];
                n.extend(w);
                n.push(Node::Text(close));
                label_w = self.hbox_of(&n).width;
            }
        }
        for (i, it) in items.iter().enumerate() {
            if i > 0 {
                // `\@item`: `\addpenalty\@itempenalty` (-`\@lowpenalty`) `\addvspace\itemsep`
                self.addpenalty(-51);
                self.addvspace(item_sep);
            }
            let hang = if author_year {
                style_hang.unwrap_or(em)
            } else {
                label_w + label_sep
            };
            self.par_override = Some(super::blocks::ParOverride {
                inter_line: 0,
                raggedright: false,
                hang: Some(hang),
            });
            if let Some(c) = self.ctx.last_mut() {
                c.no_indent_next = true;
            }
            self.ensure_par();
            if author_year {
                // `\item`'s `\@labels` box (`\hskip\itemindent` = -`\bibhang`, ..):
                // zero width, but it starts the line, so the first character does not
                // protrude; nor does microtype's `\leftprotrusion` after `\@item`, whose
                // next token in `\bibitem` is code, not text (SPEC §6.2)
                let lb = hbox_nat(vec![
                    LNode::glue(Glue::fixed(-hang)),
                    LNode::glue(Glue::fixed(hang)),
                ]);
                self.push_node(lb.into_hlist());
            } else {
                // `\@item`: `\hbox to\labelwidth{\hfil label}` (`\@mklab`), or the
                // label's own box when it is wider, after `\hskip-\labelwidth-\labelsep`
                let b = labels[i].clone();
                let lb = if b.width > label_w {
                    b
                } else {
                    hbox_to(vec![LNode::glue(fil()), b.into_hlist()], label_w)
                };
                self.push_node(lb.into_hlist());
                self.push_node(LNode::kern(label_sep));
            }
            self.anchor(&format!("cite.{}", it.key));
            self.nodes(&it.text);
            // thebibliography's (and natbib's) \sfcode`\.\@m: no extra space after
            // periods (initials)
            {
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
        if !cfg.natbib {
            // `\endlist`; natbib's `\bibcleanup` (`\vskip-\lastskip`) takes it back
            self.addvspace(end_skip);
        }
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
        let c = natbib_config(Some(&[]), Some("abbrvnat"), true, &[]);
        assert_eq!(
            (c.open.as_str(), c.close.as_str(), c.sep.as_str()),
            ("[", "]", ",")
        );
        assert!(!c.numbers);
        // round,authoryear: nobibstyle, round, semicolon
        let c = natbib_config(
            Some(&o(&["round", "authoryear"])),
            Some("plainnat"),
            true,
            &[],
        );
        assert_eq!((c.open.as_str(), c.sep.as_str()), ("(", ";"));
        // numbers
        let c = natbib_config(Some(&o(&["numbers"])), Some("plainnat"), true, &[]);
        assert!(c.numbers);
        assert_eq!(c.open, "[");
        // labels without author-year force numbers
        let c = natbib_config(Some(&[]), Some("plain"), false, &[]);
        assert!(c.numbers);
        // no natbib: LaTeX's [1, 2]
        let c = natbib_config(None, Some("plain"), false, &[]);
        assert!(c.numbers && !c.natbib);
    }

    #[test]
    fn s7_1_setcitestyle_overrides_bibstyle() {
        let kv = |v: &[(&str, &str)]| -> Vec<(String, String)> {
            v.iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect()
        };
        // any \setcitestyle gobbles \bibstyle{abbrvnat}: natbib's defaults stay (round, ;)
        let c = natbib_config(Some(&[]), Some("abbrvnat"), true, &kv(&[("aysep", ",")]));
        assert_eq!((c.open.as_str(), c.sep.as_str()), ("(", ";"));
        let c = natbib_config(
            Some(&[]),
            Some("abbrvnat"),
            true,
            &kv(&[("square", ""), ("citesep", ";"), ("yysep", ";")]),
        );
        assert_eq!(
            (c.open.as_str(), c.sep.as_str(), c.yysep.as_str()),
            ("[", ";", ";")
        );
        // \bibpunct{[}{]}{,}{n}{}{,}
        let c = natbib_config(
            Some(&[]),
            Some("plainnat"),
            true,
            &kv(&[
                ("open", "["),
                ("close", "]"),
                ("citesep", ","),
                ("mode", "n"),
                ("aysep", ""),
                ("yysep", ","),
            ]),
        );
        assert!(c.numbers);
        assert_eq!(c.open, "[");
    }
}
