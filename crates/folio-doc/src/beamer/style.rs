//! beamer's colour and font model (SPEC §5.10.4): `\setbeamercolor{name}{fg=,bg=,
//! parent=,use=}` and `\setbeamerfont{name}{size=,series=,shape=,family=,parent=}`.
//!
//! A beamer colour has an optional foreground and background, each an xcolor
//! expression, and parents it inherits unset parts from; `use=` makes other beamer
//! colours available to the expressions as `name.fg`/`name.bg`. Expressions also see
//! `fg`/`bg`, the colour inherited so far (else `normal text`'s). The starred forms
//! clear the entry first. Fonts work the same way with font attributes; a font's
//! parents apply first, then its own attributes.

use crate::color::ColorTable;
use crate::keyval;
use crate::tree::{Family, FontDecl, Series, Shape, Size};
use folio_layout::Color;
use std::collections::BTreeMap;

/// One `\setbeamercolor` entry.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ColorEntry {
    fg: Option<String>,
    bg: Option<String>,
    parents: Vec<String>,
    uses: Vec<String>,
}

/// One `\setbeamerfont` entry.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct FontEntry {
    /// `None`: not set; `Some(None)`: set to nothing (`size={}`).
    #[allow(clippy::option_option)]
    size: Option<Option<Size>>,
    series: Option<Series>,
    shape: Option<Shape>,
    family: Option<Family>,
    parents: Vec<String>,
}

/// The beamer colours and fonts defined so far.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Styles {
    colors: BTreeMap<String, ColorEntry>,
    fonts: BTreeMap<String, FontEntry>,
}

fn list(v: &str) -> Vec<String> {
    keyval::strip_braces(v.trim())
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn size_of(v: &str) -> Option<Size> {
    let v = keyval::strip_braces(v.trim()).trim();
    match v.trim_start_matches('\\') {
        "Tiny" => Some(Size::Tiny),
        "" => None,
        n => Size::from_command(n),
    }
}

/// `size*={a}{b}`: the size class nearest to `a` pt (folio's sizes are the class's).
fn abs_size(v: &str) -> Option<Size> {
    let a = v.trim().trim_start_matches('{');
    let a: f64 = a.split('}').next()?.trim().parse().ok()?;
    let table = [
        (5.0, Size::Tiny),
        (7.0, Size::Script),
        (8.0, Size::Footnote),
        (9.0, Size::Small),
        (10.5, Size::Normal),
        (12.0, Size::Large1),
        (14.4, Size::Large2),
        (17.28, Size::Large3),
        (20.74, Size::Huge1),
        (24.88, Size::Huge2),
    ];
    table
        .iter()
        .min_by(|x, y| (x.0 - a).abs().total_cmp(&(y.0 - a).abs()))
        .map(|t| t.1)
}

impl Styles {
    /// `\setbeamercolor{name}{keys}` (`star`: the entry is cleared first).
    pub fn set_color(&mut self, name: &str, keys: &str, star: bool) {
        let e = self.colors.entry(name.trim().to_string()).or_default();
        if star {
            *e = ColorEntry::default();
        }
        for (k, v) in keyval::pairs(keys) {
            let v = keyval::strip_braces(v.trim()).trim().to_string();
            match k.trim() {
                "fg" => e.fg = Some(v),
                "bg" => e.bg = Some(v),
                "parent" => e.parents = list(&v),
                "use" => e.uses = list(&v),
                _ => {}
            }
        }
    }

    /// `\setbeamerfont{name}{keys}`.
    pub fn set_font(&mut self, name: &str, keys: &str, star: bool) {
        let e = self.fonts.entry(name.trim().to_string()).or_default();
        if star {
            *e = FontEntry::default();
        }
        for (k, v) in keyval::pairs(keys) {
            let t = keyval::strip_braces(v.trim()).trim().to_string();
            let cmd = t.trim_start_matches('\\');
            match k.trim() {
                "size" => e.size = Some(size_of(&t)),
                "size*" => e.size = Some(abs_size(&v)),
                "series" => {
                    e.series = match cmd {
                        "bfseries" | "bf" => Some(Series::Bold),
                        "mdseries" | "normalfont" => Some(Series::Medium),
                        _ => None,
                    };
                }
                "shape" => {
                    e.shape = match cmd {
                        "itshape" | "it" => Some(Shape::Italic),
                        "slshape" | "sl" => Some(Shape::Slanted),
                        "scshape" | "sc" => Some(Shape::SmallCaps),
                        "upshape" | "normalfont" => Some(Shape::Upright),
                        _ => None,
                    };
                }
                "family" => {
                    e.family = match cmd {
                        "rmfamily" | "rm" => Some(Family::Roman),
                        "sffamily" | "sf" => Some(Family::Sans),
                        "ttfamily" | "tt" => Some(Family::Mono),
                        _ => None,
                    };
                }
                "parent" => e.parents = list(&t),
                _ => {}
            }
        }
    }

    /// Whether `name` is a defined beamer colour.
    pub fn has_color(&self, name: &str) -> bool {
        self.colors.contains_key(name.trim())
    }

    /// The colour `name` resolved to (fg, bg), in the xcolor table `t`.
    pub fn color(&self, name: &str, t: &ColorTable) -> (Option<Color>, Option<Color>) {
        let mut scratch = t.clone();
        self.color_in(name.trim(), &mut scratch, 0)
    }

    fn color_in(
        &self,
        name: &str,
        t: &mut ColorTable,
        depth: u32,
    ) -> (Option<Color>, Option<Color>) {
        let Some(e) = self.colors.get(name) else {
            return (None, None);
        };
        if depth > 24 {
            return (None, None);
        }
        let e = e.clone();
        for u in &e.uses {
            let (f, b) = self.color_in(u, t, depth + 1);
            define(t, &format!("{u}.fg"), f);
            define(t, &format!("{u}.bg"), b);
        }
        let (mut fg, mut bg) = (None, None);
        for p in &e.parents {
            let (f, b) = self.color_in(p, t, depth + 1);
            fg = f.or(fg);
            bg = b.or(bg);
        }
        // `fg`/`bg` in an expression: the colour so far, else normal text's
        let (nf, nb) = if name == "normal text" {
            (None, None)
        } else {
            self.color_in("normal text", t, depth + 1)
        };
        define(t, "fg", fg.or(nf).or(Some(Color::BLACK)));
        define(t, "bg", bg.or(nb).or(Some(Color::Gray(65_536))));
        let eval = |t: &ColorTable, x: &Option<String>, prev: Option<Color>| match x.as_deref() {
            None => prev,
            Some("") => None,
            Some(s) => t.eval(s).ok().or(prev),
        };
        let f2 = eval(t, &e.fg, fg);
        let b2 = eval(t, &e.bg, bg);
        (f2, b2)
    }

    /// The font `name` as declarations (parents first).
    pub fn font(&self, name: &str) -> Vec<FontDecl> {
        let mut out = Vec::new();
        self.font_in(name.trim(), &mut out, 0);
        out
    }

    fn font_in(&self, name: &str, out: &mut Vec<FontDecl>, depth: u32) {
        let Some(e) = self.fonts.get(name) else {
            return;
        };
        if depth > 24 {
            return;
        }
        for p in &e.parents {
            self.font_in(p, out, depth + 1);
        }
        if let Some(Some(s)) = e.size {
            out.push(FontDecl::Size(s));
        }
        if let Some(f) = e.family {
            out.push(FontDecl::Family(f));
        }
        if let Some(s) = e.series {
            out.push(FontDecl::Series(s));
        }
        if let Some(s) = e.shape {
            out.push(FontDecl::Shape(s));
        }
    }
}

fn define(t: &mut ColorTable, name: &str, c: Option<Color>) {
    if let Some(c) = c {
        t.define(name, c);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn s5_10_4_color_inheritance() {
        let mut s = Styles::default();
        let mut t = ColorTable::new();
        t.define_model("beamer@blendedblue", "rgb", "0.2,0.2,0.7");
        s.set_color("normal text", "fg=black,bg=white", false);
        s.set_color("structure", "fg=beamer@blendedblue", false);
        s.set_color(
            "palette primary",
            "use=structure,fg=white,bg=structure.fg",
            true,
        );
        s.set_color("titlelike", "parent=palette primary", false);
        s.set_color("frametitle", "parent=titlelike", false);
        s.set_color(
            "block title",
            "use=structure,fg=white,bg=structure.fg!75!black",
            false,
        );
        s.set_color(
            "block body",
            "parent=normal text,use=block title,bg=block title.bg!10!bg",
            false,
        );
        let blue = t.eval("beamer@blendedblue").unwrap();
        assert_eq!(
            s.color("frametitle", &t),
            (Some(Color::Gray(65_536)), Some(blue))
        );
        let bb = s.color("block body", &t);
        assert_eq!(bb.0, Some(t.eval("black").unwrap()));
        let tb = t.eval("beamer@blendedblue!75!black").unwrap();
        let mut t2 = t.clone();
        t2.define("x", tb);
        assert_eq!(bb.1, Some(t2.eval("x!10!white").unwrap()));
        // fg= empty: no colour
        s.set_color("headline", "fg=", false);
        assert_eq!(s.color("headline", &t), (None, None));
        assert_eq!(s.color("undefined", &t), (None, None));
    }

    #[test]
    fn s5_10_4_fonts() {
        let mut s = Styles::default();
        s.set_font("structure", "series=\\bfseries", false);
        s.set_font("frametitle", "parent=structure,size=\\Large", false);
        assert_eq!(
            s.font("frametitle"),
            vec![FontDecl::Series(Series::Bold), FontDecl::Size(Size::Large2)]
        );
        s.set_font("item projected", "size*={7}{8}", false);
        assert_eq!(s.font("item projected"), vec![FontDecl::Size(Size::Script)]);
        s.set_font("block title", "size={}", false);
        assert!(s.font("block title").is_empty());
    }
}
