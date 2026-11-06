//! beamer overlay specifications (SPEC §5.10.2, ADR-0014): `<2->`, `<+->`, `<1,3-4>`,
//! `<beamer>`, `<2-| handout:0>`, `<+-| alert@+>`.
//!
//! A specification is parsed once into parts and evaluated against the overlay state of
//! the slide being built: the slide number, `beamerpauses` (what `+` and `.` stand for)
//! and the mode. Evaluation also records the largest slide number a specification
//! mentions, which is how the builder knows that a frame needs another slide.

/// The mode a document is built in (beamer's `\mode`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// The presentation (beamer mode).
    #[default]
    Beamer,
    /// `handout`: one slide per frame unless a `handout:` specification says otherwise.
    Handout,
    /// `trans`: like handout.
    Trans,
    /// Article mode (`beamerarticle`).
    Article,
}

impl Mode {
    /// The mode name in specifications.
    pub fn name(self) -> &'static str {
        match self {
            Mode::Beamer => "beamer",
            Mode::Handout => "handout",
            Mode::Trans => "trans",
            Mode::Article => "article",
        }
    }

    /// Whether a part prefixed `m:` (or a mode-only specification `<m>`) applies.
    pub fn matches(self, m: &str) -> bool {
        match m {
            "all" => true,
            "presentation" => self != Mode::Article,
            "second" => false,
            _ => m == self.name(),
        }
    }
}

/// A slide number of a range: a number, `+`/`.` with an offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Bound {
    Num(i32),
    /// `+(k)`: `beamerpauses + k` (the counter steps after the specification).
    Plus(i32),
    /// `.(k)`: `beamerpauses - 1 + k`.
    Dot(i32),
}

/// One range: `n`, `n-`, `-n`, `n-m`, `*` (both open).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Range {
    from: Option<Bound>,
    to: Option<Bound>,
}

/// One `|`-separated part: `[mode:]ranges`, `action@ranges` or a bare mode name.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Part {
    mode: Option<String>,
    action: Option<String>,
    ranges: Vec<Range>,
}

/// A parsed overlay specification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spec {
    parts: Vec<Part>,
}

const MODES: [&str; 7] = [
    "beamer",
    "handout",
    "trans",
    "article",
    "presentation",
    "all",
    "second",
];

fn bound(s: &str) -> Option<Bound> {
    let s = s.trim();
    let (head, off) = match s.split_once('(') {
        Some((h, o)) => (h.trim(), o.trim_end_matches(')').trim().parse().ok()?),
        None => (s, 0),
    };
    match head {
        "+" => Some(Bound::Plus(off)),
        "." => Some(Bound::Dot(off)),
        n => n.parse().ok().map(|v: i32| Bound::Num(v + off)),
    }
}

fn range(s: &str) -> Option<Range> {
    let s = s.trim();
    if s == "*" || s.is_empty() {
        return Some(Range {
            from: None,
            to: None,
        });
    }
    // a `-` that is not inside `(..)` (offsets may be negative: `+(-1)`)
    let mut depth = 0;
    let mut dash = None;
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            '-' if depth == 0 => {
                dash = Some(i);
                break;
            }
            _ => {}
        }
    }
    match dash {
        None => {
            let b = bound(s)?;
            Some(Range {
                from: Some(b),
                to: Some(b),
            })
        }
        Some(i) => {
            let (a, b) = (s[..i].trim(), s[i + 1..].trim());
            Some(Range {
                from: if a.is_empty() { None } else { Some(bound(a)?) },
                to: if b.is_empty() { None } else { Some(bound(b)?) },
            })
        }
    }
}

impl Spec {
    /// Parses the text between `<` and `>`; `None` if it is not a specification.
    pub fn parse(s: &str) -> Option<Spec> {
        let mut parts = Vec::new();
        for p in s.split('|') {
            let p = p.trim();
            if p.is_empty() {
                continue;
            }
            if MODES.contains(&p) {
                parts.push(Part {
                    mode: Some(p.to_string()),
                    action: None,
                    ranges: Vec::new(),
                });
                continue;
            }
            let (mode, rest) = match p.split_once(':') {
                Some((m, r)) if MODES.contains(&m.trim()) => (Some(m.trim().to_string()), r),
                Some(_) => return None,
                None => (None, p),
            };
            let (action, rest) = match rest.split_once('@') {
                Some((a, r)) => (Some(a.trim().to_string()), r),
                None => (None, rest),
            };
            let ranges = rest.split(',').map(range).collect::<Option<Vec<_>>>()?;
            parts.push(Part {
                mode,
                action,
                ranges,
            });
        }
        Some(Spec { parts })
    }

    /// `true` if the specification has a `+` (it steps `beamerpauses`).
    fn has_plus(&self) -> bool {
        self.parts.iter().any(|p| {
            p.ranges.iter().any(|r| {
                matches!(r.from, Some(Bound::Plus(_))) || matches!(r.to, Some(Bound::Plus(_)))
            })
        })
    }

    /// `true` if the specification is only mode names (`<beamer>`, `<article>`).
    pub fn mode_only(&self) -> bool {
        !self.parts.is_empty() && self.parts.iter().all(|p| p.ranges.is_empty())
    }
}

/// What a specification says about the current slide.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Eval {
    /// The material is shown (the visibility part holds for the slide).
    pub on: bool,
    /// Actions (`alert@2`) and whether each holds for this slide.
    pub actions: Vec<(String, bool)>,
}

/// The overlay state of the slide being built.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Overlay {
    /// The slide being built (1-based).
    pub slide: u32,
    /// beamer's `beamerpauses` counter.
    pub pauses: i32,
    /// The largest slide number seen so far.
    pub max: u32,
    /// The mode.
    pub mode: Mode,
}

impl Overlay {
    /// The state at the start of slide `slide` of a frame.
    pub fn new(slide: u32, mode: Mode) -> Overlay {
        Overlay {
            slide,
            pauses: 1,
            max: 1,
            mode,
        }
    }

    fn value(&self, b: Bound) -> i32 {
        match b {
            Bound::Num(n) => n,
            Bound::Plus(k) => self.pauses + k,
            Bound::Dot(k) => self.pauses - 1 + k,
        }
    }

    fn note(&mut self, n: i32) {
        if let Ok(n) = u32::try_from(n) {
            self.max = self.max.max(n);
        }
    }

    fn in_ranges(&mut self, ranges: &[Range]) -> bool {
        let s = i32::try_from(self.slide).unwrap_or(i32::MAX);
        let mut hit = false;
        for r in ranges {
            let a = r.from.map(|b| self.value(b));
            let b = r.to.map(|b| self.value(b));
            if let Some(a) = a {
                self.note(a);
            }
            if let Some(b) = b {
                self.note(b);
            }
            if a.is_none_or(|a| s >= a) && b.is_none_or(|b| s <= b) {
                hit = true;
            }
        }
        hit
    }

    /// Evaluates `spec` for the current slide (and steps `beamerpauses` after a `+`).
    pub fn eval(&mut self, spec: &Spec) -> Eval {
        let mut ev = Eval {
            on: true,
            actions: Vec::new(),
        };
        if spec.mode_only() {
            ev.on = spec
                .parts
                .iter()
                .any(|p| p.mode.as_deref().is_some_and(|m| self.mode.matches(m)));
            return ev;
        }
        let presentation = self.mode == Mode::Beamer;
        let mut vis: Option<bool> = None;
        for p in &spec.parts {
            let applies = match &p.mode {
                Some(m) => self.mode.matches(m),
                // unprefixed parts are beamer mode's
                None => presentation,
            };
            if !applies || p.ranges.is_empty() {
                continue;
            }
            let hit = self.in_ranges(&p.ranges);
            match &p.action {
                Some(a) => ev.actions.push((a.clone(), hit)),
                None => vis = Some(vis.unwrap_or(false) || hit),
            }
        }
        // no part for this mode: shown (handout shows every overlay on one slide)
        ev.on = vis.unwrap_or(true);
        if spec.has_plus() {
            self.pauses += 1;
        }
        ev
    }

    /// `\pause[n]`: the material after it is shown from slide `beamerpauses` on.
    pub fn pause(&mut self, n: Option<i32>) -> bool {
        if self.mode != Mode::Beamer {
            return true;
        }
        match n {
            Some(n) => self.pauses = n,
            None => self.pauses += 1,
        }
        self.note(self.pauses);
        i64::from(self.slide) >= i64::from(self.pauses)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn on(ov: &mut Overlay, s: &str) -> bool {
        ov.eval(&Spec::parse(s).expect("spec")).on
    }

    #[test]
    fn s5_10_2_ranges() {
        let mut o = Overlay::new(2, Mode::Beamer);
        assert!(on(&mut o, "2-"));
        assert!(!on(&mut o, "3-"));
        assert!(on(&mut o, "-2"));
        assert!(on(&mut o, "1,2"));
        assert!(!on(&mut o, "1,3-4"));
        assert_eq!(o.max, 4);
        assert!(on(&mut o, "*"));
    }

    #[test]
    fn s5_10_2_plus_and_dot() {
        // \item<+-> three times: slides 1, 2, 3
        let mut o = Overlay::new(2, Mode::Beamer);
        let r: Vec<bool> = (0..3).map(|_| on(&mut o, "+-")).collect();
        assert_eq!(r, vec![true, true, false]);
        assert_eq!(o.max, 3);
        // `.` is the last `+` (3 here)
        assert!(!on(&mut o, ".-"));
        assert!(on(&mut o, "-."));
        // offsets
        let mut o = Overlay::new(3, Mode::Beamer);
        assert!(on(&mut o, "+(2)-"));
        assert_eq!(o.pauses, 2);
    }

    #[test]
    fn s5_10_2_modes() {
        let mut o = Overlay::new(1, Mode::Handout);
        // handout shows overlays unless a handout part says otherwise
        assert!(on(&mut o, "3-"));
        assert!(!on(&mut o, "2-| handout:0"));
        assert!(!on(&mut o, "beamer"));
        assert!(on(&mut o, "presentation"));
        let mut o = Overlay::new(1, Mode::Beamer);
        assert!(on(&mut o, "handout:0"));
        assert!(on(&mut o, "beamer"));
        assert!(!on(&mut o, "article"));
    }

    #[test]
    fn s5_10_2_actions_and_pause() {
        let mut o = Overlay::new(2, Mode::Beamer);
        let e = o.eval(&Spec::parse("+-| alert@+").expect("spec"));
        assert!(e.on);
        assert_eq!(e.actions, vec![("alert".to_string(), false)]);
        let mut o = Overlay::new(1, Mode::Beamer);
        assert!(!o.pause(None));
        assert_eq!(o.max, 2);
        assert!(Spec::parse("foo:2").is_none());
        assert!(Spec::parse("x").is_none());
    }
}
