//! Building horizontal lists from text (TeX: The Program §1034–§1044).
//!
//! [`HListBuilder`] turns characters into glyph, ligature and kern nodes
//! using the font's lig/kern program, and spaces into interword glue scaled
//! by the space factor (`\sfcode` semantics, `\frenchspacing` optional).

use crate::font::{FontId, FontStore};
use crate::glue::Glue;
use crate::ligkern::translate_run;
use crate::node::{GlueKind, Node, NodeList};
use crate::scaled::Scaled;

/// Space factor codes (`\sfcode`), indexed by character code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SfCodes(pub Vec<u16>);

impl SfCodes {
    /// INITEX values: 999 for `A`–`Z`, 1000 otherwise.
    pub fn initex() -> SfCodes {
        let mut v = vec![1000u16; 256];
        for c in b'A'..=b'Z' {
            v[usize::from(c)] = 999;
        }
        SfCodes(v)
    }

    /// LaTeX's `\nonfrenchspacing` values: `.?!` 3000, `:` 2000, `;` 1500,
    /// `,` 1250, and `)'` `]` 0 (from `latex.ltx`).
    pub fn latex() -> SfCodes {
        let mut s = SfCodes::initex();
        for (c, v) in [
            (b'.', 3000),
            (b'?', 3000),
            (b'!', 3000),
            (b':', 2000),
            (b';', 1500),
            (b',', 1250),
        ] {
            s.0[usize::from(c)] = v;
        }
        for c in [b')', b'\'', b']'] {
            s.0[usize::from(c)] = 0;
        }
        s
    }

    /// `\frenchspacing`: punctuation gets 1000.
    #[must_use]
    pub fn french(mut self) -> SfCodes {
        for c in [b'.', b'?', b'!', b':', b';', b','] {
            self.0[usize::from(c)] = 1000;
        }
        self
    }

    /// The code of `c` (1000 outside the table).
    pub fn get(&self, c: u16) -> u16 {
        self.0.get(usize::from(c)).copied().unwrap_or(1000)
    }
}

impl Default for SfCodes {
    fn default() -> Self {
        SfCodes::latex()
    }
}

/// Parameters of the text builder.
#[derive(Clone, Debug, PartialEq)]
pub struct TextParams {
    /// `\sfcode` table.
    pub sfcodes: SfCodes,
    /// `\spaceskip` (replaces the font's interword glue if set).
    pub space_skip: Option<Glue>,
    /// `\xspaceskip` (used when the space factor is ≥ 2000, if set).
    pub xspace_skip: Option<Glue>,
    /// Insert an empty discretionary after the font's hyphen character
    /// (TeX does this in paragraphs but not in `\hbox`es).
    pub hyphen_discs: bool,
}

impl Default for TextParams {
    fn default() -> Self {
        TextParams {
            sfcodes: SfCodes::latex(),
            space_skip: None,
            xspace_skip: None,
            hyphen_discs: true,
        }
    }
}

/// Missing characters reported by the builder (TeX's "Missing character").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingChar {
    /// The font.
    pub font: FontId,
    /// The character code.
    pub ch: u16,
}

/// Builds a horizontal list.
#[derive(Debug)]
pub struct HListBuilder<'a> {
    fonts: &'a FontStore,
    font: FontId,
    params: TextParams,
    list: NodeList,
    run: Vec<u16>,
    space_factor: i32,
    missing: Vec<MissingChar>,
}

impl<'a> HListBuilder<'a> {
    /// A builder that starts in `font`.
    pub fn new(fonts: &'a FontStore, font: FontId, params: TextParams) -> Self {
        HListBuilder {
            fonts,
            font,
            params,
            list: Vec::new(),
            run: Vec::new(),
            space_factor: 1000,
            missing: Vec::new(),
        }
    }

    /// The current font.
    pub fn font(&self) -> FontId {
        self.font
    }

    /// Switches font (ends the current run of characters).
    pub fn set_font(&mut self, font: FontId) {
        if font != self.font {
            self.flush();
            self.font = font;
        }
    }

    /// The current space factor.
    pub fn space_factor(&self) -> i32 {
        self.space_factor
    }

    /// Sets `\spaceskip` and `\xspaceskip` for the interword glue that follows
    /// (`None`: the font's glue).
    pub fn set_space_skips(&mut self, space: Option<Glue>, xspace: Option<Glue>) {
        self.params.space_skip = space;
        self.params.xspace_skip = xspace;
    }

    /// Sets the space factor (e.g. `\@` or after a box).
    pub fn set_space_factor(&mut self, sf: i32) {
        self.space_factor = sf;
    }

    /// Appends one character code of the current font.
    pub fn char(&mut self, c: u16) {
        // keep: §1034: adjust the space factor
        let s = i32::from(self.params.sfcodes.get(c));
        if s == 1000 {
            self.space_factor = 1000;
        } else if s < 1000 {
            if s > 0 {
                self.space_factor = s;
            }
        } else if self.space_factor < 1000 {
            self.space_factor = 1000;
        } else {
            self.space_factor = s;
        }
        if self.fonts.get(self.font).has_char(c) {
            self.run.push(c);
        } else {
            self.missing.push(MissingChar {
                font: self.font,
                ch: c,
            });
        }
    }

    /// Appends text: ASCII bytes are font character codes; each space (or run
    /// of whitespace) becomes interword glue. Non-ASCII characters are
    /// reported as missing; encoding conversion belongs to the caller.
    pub fn text(&mut self, s: &str) {
        let mut last_space = false;
        for ch in s.chars() {
            if ch.is_whitespace() {
                if !last_space {
                    self.space();
                }
                last_space = true;
                continue;
            }
            last_space = false;
            match u8::try_from(u32::from(ch)) {
                Ok(b) if b.is_ascii() => self.char(u16::from(b)),
                _ => self.missing.push(MissingChar {
                    font: self.font,
                    ch: u16::try_from(u32::from(ch)).unwrap_or(0xFFFF),
                }),
            }
        }
    }

    /// Interword space according to the space factor (§1041–§1044).
    pub fn space(&mut self) {
        self.flush();
        let g = self.space_glue(self.space_factor);
        self.list.push(Node::glue_kind(g, GlueKind::Space));
    }

    /// A control space `\ ` (space factor treated as 1000).
    pub fn control_space(&mut self) {
        self.flush();
        let g = self.space_glue(1000);
        self.list.push(Node::glue_kind(g, GlueKind::Space));
    }

    /// A tie `~`: `\penalty10000` followed by a control space.
    pub fn tie(&mut self) {
        self.flush();
        self.list.push(Node::Penalty(10_000));
        self.control_space();
    }

    /// The interword glue for space factor `sf` in the current font.
    pub fn space_glue(&self, sf: i32) -> Glue {
        let f = self.fonts.get(self.font);
        let font_glue = Glue::new(f.space(), f.space_stretch(), f.space_shrink());
        if sf == 1000 {
            return self.params.space_skip.unwrap_or(font_glue);
        }
        if sf >= 2000 {
            if let Some(x) = self.params.xspace_skip {
                return x;
            }
        }
        let mut g = self.params.space_skip.unwrap_or(font_glue);
        if sf >= 2000 {
            g.width += f.extra_space();
        }
        g.stretch = g.stretch.xn_over_d(sf, 1000);
        g.shrink = g.shrink.xn_over_d(1000, sf);
        g
    }

    /// Appends an arbitrary node (ends the current run of characters).
    pub fn push(&mut self, node: Node) {
        self.flush();
        if node.is_non_discardable() && !matches!(node, Node::Penalty(_)) && !node.is_char() {
            // keep: boxes set the space factor to 1000 (§1076)
            if matches!(
                node,
                Node::HList(_) | Node::VList(_) | Node::Rule(_) | Node::Image(_)
            ) {
                self.space_factor = 1000;
            }
        }
        self.list.push(node);
    }

    /// Appends glue.
    pub fn glue(&mut self, g: Glue) {
        self.push(Node::glue(g));
    }

    /// Appends an explicit kern.
    pub fn kern(&mut self, w: Scaled) {
        self.push(Node::kern(w));
    }

    /// Appends a penalty.
    pub fn penalty(&mut self, p: i32) {
        self.push(Node::Penalty(p));
    }

    /// Appends the paragraph indentation box.
    pub fn indent(&mut self, width: Scaled) {
        self.push(Node::empty_hbox(width));
    }

    /// Characters that the fonts don't have, in order of occurrence.
    pub fn missing_chars(&self) -> &[MissingChar] {
        &self.missing
    }

    /// Finishes the list.
    pub fn finish(mut self) -> NodeList {
        self.flush();
        self.list
    }

    /// Translates the pending run of characters through the lig/kern program.
    fn flush(&mut self) {
        if self.run.is_empty() {
            return;
        }
        let font = self.fonts.get(self.font);
        let nodes = translate_run(font, self.font, &self.run, true);
        self.run.clear();
        let hyphen = u16::try_from(font.hyphen_char).ok();
        for n in nodes {
            let ends_with_hyphen = self.params.hyphen_discs
                && hyphen.is_some_and(|h| match &n {
                    Node::Glyph(g) => g.ch == h,
                    Node::Ligature(l) => l.orig.last() == Some(&h),
                    _ => false,
                });
            self.list.push(n);
            if ends_with_hyphen {
                self.list.push(Node::Disc(Box::default()));
            }
        }
    }
}
