//! The colour stack of the PDF writer (SPEC §6.6, §8).
//!
//! Like pdfTeX's colour stack 0, the stack lives across pages: material
//! after a page break continues in the colour that was current, and each
//! page starts by reinstating it. Colour operators are written lazily,
//! just before something is painted, so a push/pop pair around nothing
//! costs nothing, and a `Q` (which resets the PDF graphics state) only
//! forgets what the content stream has set, not the logical colour.

use folio_layout::{Color, ColorOp};
use std::fmt::Write as _;

/// The logical colour stack and what the content stream currently has.
#[derive(Clone, Debug, Default)]
pub(crate) struct ColorStack {
    stack: Vec<Color>,
    /// The colour the PDF graphics state has (`None`: the PDF default,
    /// black).
    emitted: Option<Color>,
    /// `emitted` at each open `q`.
    saves: Vec<Option<Color>>,
}

impl ColorStack {
    /// The current logical colour.
    pub fn current(&self) -> Color {
        self.stack.last().copied().unwrap_or(Color::BLACK)
    }

    /// Applies a stack operation. Popping an empty stack is ignored.
    pub fn apply(&mut self, op: ColorOp) {
        match op {
            ColorOp::Push(c) => self.stack.push(c),
            ColorOp::Pop => {
                self.stack.pop();
            }
            ColorOp::Set(c) => match self.stack.last_mut() {
                Some(t) => *t = c,
                None => self.stack.push(c),
            },
        }
    }

    /// A new page: the graphics state is the PDF default again.
    pub fn begin_page(&mut self) {
        self.emitted = None;
        self.saves.clear();
    }

    /// `q`.
    pub fn save(&mut self) {
        self.saves.push(self.emitted);
    }

    /// `Q`: the graphics state's colour reverts to its value at the `q`.
    pub fn restore(&mut self) {
        if let Some(e) = self.saves.pop() {
            self.emitted = e;
        }
    }

    /// The operators to write before painting, if the content stream's
    /// colour differs from the logical one.
    pub fn sync(&mut self) -> Option<String> {
        let cur = self.current();
        if self.emitted.unwrap_or(Color::BLACK) == cur {
            return None;
        }
        self.emitted = Some(cur);
        Some(operators(cur))
    }
}

/// A 16.16 component printed as TeX's `print_scaled` does (at most five
/// decimals, the shortest that reads back to the same value), which is how
/// xcolor's values reach `\pdfcolorstack`.
pub(crate) fn component(v: u32) -> String {
    let v = v.min(65_536);
    let mut s = (v >> 16).to_string();
    let mut f = 10 * i64::from(v & 0xFFFF) + 5;
    if f != 5 {
        s.push('.');
        let mut delta: i64 = 10;
        loop {
            if delta > 65_536 {
                f = f + 0o100_000 - 50_000; // round the last digit
            }
            s.push(char::from(b'0' + (f / 65_536) as u8));
            f = 10 * (f % 65_536);
            delta *= 10;
            if f <= delta {
                break;
            }
        }
    }
    s
}

/// Fill and stroke operators for a colour (`rg RG`, `k K`, `g G`), as
/// xcolor's pdftex driver writes them.
#[allow(clippy::many_single_char_names)] // colour components
pub(crate) fn operators(c: Color) -> String {
    let mut s = String::new();
    match c {
        Color::Gray(g) => {
            let g = component(g);
            let _ = write!(s, "{g} g {g} G");
        }
        Color::Rgb(r, g, b) => {
            let v = format!("{} {} {}", component(r), component(g), component(b));
            let _ = write!(s, "{v} rg {v} RG");
        }
        Color::Cmyk(c, m, y, k) => {
            let v = format!(
                "{} {} {} {}",
                component(c),
                component(m),
                component(y),
                component(k)
            );
            let _ = write!(s, "{v} k {v} K");
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC §6.6: components print like TeX's print_scaled.
    #[test]
    fn s6_6_components_print_like_tex() {
        assert_eq!(component(0), "0");
        assert_eq!(component(65_536), "1");
        assert_eq!(component(32_768), "0.5");
        assert_eq!(component(16_384), "0.25");
        // 0.3 as TeX reads it (19661sp) prints back as 0.3
        assert_eq!(component(19_661), "0.3");
        assert_eq!(component(1), "0.00002");
    }

    // SPEC §6.6: the operators of each model.
    #[test]
    fn s6_6_operators() {
        assert_eq!(operators(Color::Gray(0)), "0 g 0 G");
        assert_eq!(
            operators(Color::Rgb(65_536, 0, 32_768)),
            "1 0 0.5 rg 1 0 0.5 RG"
        );
        assert_eq!(
            operators(Color::Cmyk(0, 0, 0, 65_536)),
            "0 0 0 1 k 0 0 0 1 K"
        );
    }

    // SPEC §6.6: lazy emission, page starts, and q/Q.
    #[test]
    fn s6_6_stack_survives_pages_and_restore() {
        let red = Color::Rgb(65_536, 0, 0);
        let mut s = ColorStack::default();
        assert_eq!(s.sync(), None); // black is the default
        s.apply(ColorOp::Push(red));
        assert_eq!(s.sync().as_deref(), Some("1 0 0 rg 1 0 0 RG"));
        assert_eq!(s.sync(), None);
        s.begin_page();
        assert!(s.sync().is_some(), "reinstated at the top of a page");
        s.save();
        s.apply(ColorOp::Push(Color::BLACK));
        assert!(s.sync().is_some());
        s.apply(ColorOp::Pop);
        s.restore();
        assert_eq!(s.sync(), None, "Q brought the stream back to red");
        s.apply(ColorOp::Pop);
        assert_eq!(s.sync().as_deref(), Some("0 g 0 G"));
        s.apply(ColorOp::Pop); // unbalanced pop is ignored
        assert_eq!(s.current(), Color::BLACK);
    }
}
