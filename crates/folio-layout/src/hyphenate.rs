//! Hyphenating the words of a paragraph (TeX: The Program §891–§918).
//!
//! Before the second line-breaking pass every word that follows a glue node
//! is looked up in the hyphenation patterns, and the nodes of the word are
//! rebuilt with discretionary hyphens. Ligatures and kerns are reconstituted
//! with TeX's `reconstitute`, so `dif-fi-cult` gets `\discretionary{f-}{fi}{ffi}`
//! exactly as in TeX.

// keep: Variable names follow TeX: The Program (b, d, l, r, pi, ...) so the code
// can be checked against the WEB source section by section.
#![allow(
    clippy::many_single_char_names,
    clippy::similar_names,
    clippy::too_many_lines
)]

use crate::font::{FileResolver, FontId, FontStore, LoadError, NON_CHAR};
use crate::hyph::Patterns;
use crate::ligkern::Reconstitutor;
use crate::node::{Disc, KernKind, Node, NodeList, Whatsit};
use std::collections::BTreeMap;

/// Lowercase codes (`\lccode`) of font characters, mapped to the symbols
/// used by the patterns (Unicode scalar values). 0 means "not a letter".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LcCodes {
    lower: Vec<u32>,
    upper: Vec<bool>,
}

impl LcCodes {
    /// ASCII letters (the INITEX/LaTeX defaults, valid for OT1 and T1).
    pub fn ascii() -> LcCodes {
        let mut lower = vec![0u32; 256];
        let mut upper = vec![false; 256];
        for c in b'a'..=b'z' {
            lower[usize::from(c)] = u32::from(c);
            lower[usize::from(c - 32)] = u32::from(c);
            upper[usize::from(c - 32)] = true;
        }
        LcCodes { lower, upper }
    }

    /// Sets the lowercase symbol of character code `c` (`upper` if `c` is an
    /// uppercase letter).
    pub fn set(&mut self, c: u8, symbol: char, upper: bool) {
        self.lower[usize::from(c)] = u32::from(symbol);
        self.upper[usize::from(c)] = upper;
    }

    fn get(&self, c: u16) -> u32 {
        self.lower.get(usize::from(c)).copied().unwrap_or(0)
    }

    fn is_upper(&self, c: u16) -> bool {
        self.upper.get(usize::from(c)).copied().unwrap_or(false)
    }
}

impl Default for LcCodes {
    fn default() -> Self {
        LcCodes::ascii()
    }
}

/// Hyphenation tables by language number, plus the lowercase table.
#[derive(Clone, Debug, Default)]
pub struct Hyphenator {
    languages: BTreeMap<u8, Patterns>,
    /// The `\lccode` table.
    pub lc_codes: LcCodes,
}

impl Hyphenator {
    /// An empty hyphenator (no languages).
    pub fn new(lc_codes: LcCodes) -> Hyphenator {
        Hyphenator {
            languages: BTreeMap::new(),
            lc_codes,
        }
    }

    /// Installs the patterns of language `lang`.
    pub fn add_language(&mut self, lang: u8, patterns: Patterns) {
        self.languages.insert(lang, patterns);
    }

    /// The patterns of language `lang`.
    pub fn language(&self, lang: u8) -> Option<&Patterns> {
        self.languages.get(&lang)
    }

    /// The patterns of language `lang`, to add exceptions (`\hyphenation`).
    pub fn language_mut(&mut self, lang: u8) -> Option<&mut Patterns> {
        self.languages.get_mut(&lang)
    }

    /// pdflatex's English (language 0): Knuth's original `hyphen.tex`,
    /// which is what `language.dat` loads for `english` (SPEC §6.2).
    pub fn english(resolver: &dyn FileResolver) -> Result<Hyphenator, LoadError> {
        let mut h = Hyphenator::new(LcCodes::ascii());
        h.add_language(0, Patterns::load(resolver, "hyphen.tex")?);
        Ok(h)
    }
}

/// Language state while scanning a paragraph.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LangState {
    pub lang: u8,
    pub l_hyf: usize,
    pub r_hyf: usize,
}

/// TeX's `norm_min`.
pub(crate) fn norm_min(h: u8) -> usize {
    usize::from(h.clamp(1, 63))
}

/// Inserts discretionary hyphens into every hyphenatable word of `list`
/// (the effect of TeX's second-pass "try to hyphenate the following word"
/// on every glue node of the paragraph).
pub(crate) fn hyphenate_paragraph(
    list: &mut NodeList,
    fonts: &FontStore,
    hyph: &Hyphenator,
    init: LangState,
    uc_hyph: bool,
) {
    let mut st = init;
    let mut auto_breaking = true;
    let mut i = 0;
    while i < list.len() {
        match &list[i] {
            Node::Math(m) => auto_breaking = m.after,
            Node::Whatsit(w) => {
                if let Whatsit::Language {
                    lang,
                    left_min,
                    right_min,
                } = **w
                {
                    st = LangState {
                        lang,
                        l_hyf: norm_min(left_min),
                        r_hyf: norm_min(right_min),
                    };
                }
            }
            Node::Glue(_) if auto_breaking => try_hyphenate(list, i, fonts, hyph, &mut st, uc_hyph),
            _ => {}
        }
        i += 1;
    }
}

/// §894: try to hyphenate the word following the glue node at `cur_p`.
#[allow(clippy::too_many_lines)]
fn try_hyphenate(
    list: &mut NodeList,
    cur_p: usize,
    fonts: &FontStore,
    hyph: &Hyphenator,
    st: &mut LangState,
    uc_hyph: bool,
) {
    let lc = &hyph.lc_codes;
    // keep: §896: skip to node ha
    let mut prev_s = cur_p;
    let mut s = cur_p + 1;
    let hf: FontId;
    loop {
        let Some(node) = list.get(s) else { return };
        let c = match node {
            Node::Glyph(g) => Some((g.ch, g.font)),
            Node::Ligature(l) => l.orig.first().map(|&c| (c, l.glyph.font)),
            Node::Kern(k) if k.kind == KernKind::Font => None,
            Node::Whatsit(w) => {
                if let Whatsit::Language {
                    lang,
                    left_min,
                    right_min,
                } = **w
                {
                    *st = LangState {
                        lang,
                        l_hyf: norm_min(left_min),
                        r_hyf: norm_min(right_min),
                    };
                }
                None
            }
            _ => return,
        };
        if let Some((c, f)) = c {
            if lc.get(c) != 0 {
                if !lc.is_upper(c) || uc_hyph {
                    hf = f;
                    break;
                }
                return;
            }
        }
        prev_s = s;
        s += 1;
    }
    let font = fonts.get(hf);
    let Ok(hyf_char) = u16::try_from(font.hyphen_char) else {
        return;
    };
    if hyf_char > 255 {
        return;
    }
    let ha = prev_s;
    if st.l_hyf + st.r_hyf > 63 {
        return;
    }
    // keep: §897: skip to node hb, putting letters into hu and hc
    let mut hn = 0usize;
    let mut hu: Vec<u16> = vec![0];
    let mut hc: Vec<u32> = Vec::new();
    let mut hb = None;
    let mut hyf_bchar = NON_CHAR;
    'scan: while let Some(node) = list.get(s) {
        match node {
            Node::Glyph(g) => {
                if g.font != hf {
                    break;
                }
                hyf_bchar = g.ch;
                let l = lc.get(g.ch);
                if l == 0 || hn == 63 {
                    break;
                }
                hb = Some(s);
                hn += 1;
                hu.push(g.ch);
                hc.push(l);
                hyf_bchar = NON_CHAR;
            }
            Node::Ligature(lig) => {
                if lig.glyph.font != hf {
                    break;
                }
                let mut j = hn;
                if let Some(&first) = lig.orig.first() {
                    hyf_bchar = first;
                }
                let mut letters = Vec::new();
                for &c in &lig.orig {
                    let l = lc.get(c);
                    if l == 0 || j == 63 {
                        break 'scan;
                    }
                    j += 1;
                    letters.push((c, l));
                }
                for (c, l) in letters {
                    hu.push(c);
                    hc.push(l);
                }
                hb = Some(s);
                hn = j;
                hyf_bchar = if lig.right_boundary {
                    font.bchar
                } else {
                    NON_CHAR
                };
            }
            Node::Kern(k) if k.kind == KernKind::Font => {
                hb = Some(s);
                hyf_bchar = font.bchar;
            }
            _ => break,
        }
        s += 1;
    }
    // keep: §899: check the nodes following hb
    if hn < st.l_hyf + st.r_hyf {
        return;
    }
    let Some(hb) = hb else { return };
    loop {
        match list.get(s) {
            Some(Node::Glyph(_) | Node::Ligature(_)) => {}
            Some(Node::Kern(k)) => {
                if k.kind != KernKind::Font {
                    break;
                }
            }
            Some(
                Node::Whatsit(_)
                | Node::Glue(_)
                | Node::Penalty(_)
                | Node::Insert(_)
                | Node::Mark(_),
            )
            | None => break,
            Some(_) => return,
        }
        s += 1;
    }
    // keep: §923: find hyphen locations
    let Some(patterns) = hyph.language(st.lang) else {
        return;
    };
    let mut hyf = patterns.hyphenate(&hc, st.l_hyf, st.r_hyf);
    if !(st.l_hyf..=hn.saturating_sub(st.r_hyf)).any(|j| hyf[j] % 2 == 1) {
        return;
    }
    hyf.push(0); // keep: hyf[hn + 1]

    // keep: §903: replace nodes ha..hb by a sequence including discretionaries
    let bchar = hyf_bchar;
    let mut init_list = Vec::new();
    let mut init_lig = false;
    let mut init_lft = false;
    let j0: usize;
    let replace_from: usize;
    let ha_node = &list[ha];
    let same_font_char = match ha_node {
        Node::Glyph(g) if g.font == hf => Some((vec![g.ch], false, false, g.ch)),
        Node::Ligature(l) if l.glyph.font == hf => {
            Some((l.orig.clone(), true, l.left_boundary, l.glyph.ch))
        }
        _ => None,
    };
    let is_char_like = matches!(ha_node, Node::Glyph(_) | Node::Ligature(_));
    if let Some((orig, lig, lft, ch)) = same_font_char {
        init_list = orig;
        init_lig = lig;
        init_lft = lft;
        hu[0] = ch;
        if lig && init_list.is_empty() && init_lft {
            hu[0] = NON_CHAR;
            init_lig = false;
        }
        j0 = 0;
        replace_from = ha;
    } else if is_char_like || matches!(list.get(ha + 1), Some(Node::Ligature(l)) if l.left_boundary)
    {
        // keep: found2: left boundary reconstruction
        hu[0] = NON_CHAR;
        j0 = 0;
        replace_from = ha + 1;
    } else {
        j0 = 1;
        replace_from = ha + 1;
    }
    hu.push(NON_CHAR); // keep: hu[hn + 1] is never examined
    let mut r = Reconstitutor {
        font,
        fid: hf,
        hu,
        hyf,
        init_list,
        init_lig,
        init_lft,
        out: Vec::new(),
        hyphen_passed: 0,
    };
    let major = reconstitute_word(&mut r, j0, hn, bchar, hyf_char);
    list.splice(replace_from..=hb, major);
}

/// §913–§918: rebuilds `hu[j..=hn]` with discretionaries at the hyphens.
fn reconstitute_word(
    r: &mut Reconstitutor<'_>,
    mut j: usize,
    hn: usize,
    bchar: u16,
    hyf_char: u16,
) -> NodeList {
    let mut major: NodeList = Vec::new();
    let font_bchar = r.font.bchar;
    loop {
        let mut l = j;
        j = r.reconstitute(j, hn, bchar, hyf_char) + 1;
        let mut hold = std::mem::take(&mut r.out);
        if r.hyphen_passed == 0 {
            major.append(&mut hold);
            if r.hyf[j - 1] % 2 == 1 {
                l = j;
                r.hyphen_passed = j - 1;
            }
        }
        if r.hyphen_passed > 0 {
            // keep: §914: create and append a discretionary node
            loop {
                let mut replace = std::mem::take(&mut hold);
                let mut i = r.hyphen_passed;
                r.hyf[i] = 0;
                // keep: §915: the characters hu[l..=i] and a hyphen go into pre_break
                let mut pre = Vec::new();
                let has_hyphen = r.font.has_char(hyf_char);
                let mut saved = 0;
                if has_hyphen {
                    i += 1;
                    saved = r.hu[i];
                    r.hu[i] = hyf_char;
                }
                while l <= i {
                    l = r.reconstitute(l, i, font_bchar, NON_CHAR) + 1;
                    pre.append(&mut r.out);
                }
                if has_hyphen {
                    r.hu[i] = saved;
                    l = i;
                    i -= 1;
                }
                let _ = i;
                // keep: §916: the characters hu[i+1..] go into post_break until synchronized
                let mut post = Vec::new();
                let mut c_loc = 0usize;
                let mut c_saved = 0u16;
                if r.font.bchar_label.is_some() {
                    l -= 1;
                    c_saved = r.hu[l];
                    c_loc = l;
                    r.hu[l] = NON_CHAR;
                }
                while l < j {
                    loop {
                        l = r.reconstitute(l, hn, bchar, NON_CHAR) + 1;
                        if c_loc > 0 {
                            r.hu[c_loc] = c_saved;
                            c_loc = 0;
                        }
                        post.append(&mut r.out);
                        if l >= j {
                            break;
                        }
                    }
                    while l > j {
                        // keep: §917: append characters of hu[j..] to the replacement
                        j = r.reconstitute(j, hn, bchar, NON_CHAR) + 1;
                        replace.append(&mut r.out);
                    }
                }
                // keep: §918: forget the discretionary if the replacement is huge
                if replace.len() > 127 {
                    major.append(&mut replace);
                } else {
                    // keep: a discretionary lives until the page is written: drop the
                    // spare capacity of its (short) lists
                    pre.shrink_to_fit();
                    post.shrink_to_fit();
                    replace.shrink_to_fit();
                    major.push(Node::Disc(Box::new(Disc { pre, post, replace })));
                }
                r.hyphen_passed = j - 1;
                if r.hyf[j - 1] % 2 == 0 {
                    break;
                }
            }
        }
        if j > hn {
            break;
        }
    }
    major
}
