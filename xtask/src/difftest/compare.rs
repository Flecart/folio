//! Marker positions of `cargo xtask difftest`: the marker words of a generated document
//! (`gen.rs`) found in `pdftotext -bbox` output, and the comparison of the reference's
//! positions with folio's. Pure functions over text, unit-tested.
//!
//! A marker is a word `<Kind><n>q` (`P12q`, `Ia3q`; trailing `.,:;` stripped): a
//! capital, lower-case letters, digits, `q`. The k-th occurrence of a name is matched
//! with the k-th in the other PDF. A marker *mismatches* when it is missing, on another
//! page or column, or its `yMax` differs by more than the tolerance. The *class* of a
//! mismatching document localises the cause: the first pair of consecutive reference
//! markers (sorted by page, column, y) whose vertical gap differs by more than
//! [`GAP_EPS`] while both PDFs have the pair in the same column (`gap P→Ia +2.00pt`), or
//! else the first marker that moved to another page or column (`break S→P`) or is
//! missing (`missing N`) — whichever comes first. A spacing bug therefore shows up at
//! the construct that causes it, not at the page where the drift exceeds the tolerance.
//! With the horizontal check (`--x`) a marker that starts a construct (every kind but
//! the end-of-text `Z` and before-display `B`, whose x follows line breaking) also
//! mismatches when its `xMin` differs by more than the tolerance on the same line: class
//! `x P` (an indentation, a label width, a list margin).
//!
//! Does not own: generating (`gen.rs`), running the engines (`mod.rs`).

/// Gap differences below this (pt) are rounding, not a cause.
pub const GAP_EPS: f64 = 0.3;

/// One marker occurrence in a PDF.
#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub name: String,
    /// 0-based occurrence of `name`.
    pub occ: usize,
    /// 1-based page.
    pub page: usize,
    /// 0 or 1 (always 0 in a one-column document).
    pub col: u8,
    /// `yMax` of the word, pt from the page top.
    pub y: f64,
    pub x: f64,
}

impl Mark {
    pub fn pos(&self) -> String {
        format!("p{}c{} y{:.1}", self.page, self.col + 1, self.y)
    }
}

/// The kind of a marker name: its leading letters without the final `q`.
pub fn kind(name: &str) -> &str {
    let end = name
        .char_indices()
        .find(|(_, c)| c.is_ascii_digit())
        .map_or(name.len(), |(i, _)| i);
    &name[..end]
}

/// The marker name in a word, if it is one.
pub fn marker(word: &str) -> Option<&str> {
    let w = word.trim_end_matches(['.', ',', ':', ';', ')']);
    let w = w.trim_start_matches('(');
    let b = w.as_bytes();
    if b.len() < 3 || !b[0].is_ascii_uppercase() || *b.last()? != b'q' {
        return None;
    }
    let mid = &w[1..w.len() - 1];
    let letters = mid.bytes().take_while(u8::is_ascii_lowercase).count();
    let digits = &mid[letters..];
    (!digits.is_empty() && digits.bytes().all(|c| c.is_ascii_digit())).then_some(w)
}

fn attr(line: &str, key: &str) -> Option<f64> {
    let i = line.find(&format!("{key}=\""))? + key.len() + 2;
    let rest = &line[i..];
    rest[..rest.find('"')?].parse().ok()
}

/// The markers of `pdftotext -bbox` output, sorted by page, column, y, x; and the number
/// of pages. `cols == 2` splits each page at half its width.
pub fn marks(bbox: &str, cols: u8) -> (Vec<Mark>, usize) {
    let mut out = Vec::new();
    let mut page = 0;
    let mut width = 612.0;
    for line in bbox.lines() {
        let l = line.trim_start();
        if l.starts_with("<page") {
            page += 1;
            width = attr(l, "width").unwrap_or(612.0);
        } else if l.starts_with("<word") {
            let Some(text) = l.find('>').and_then(|i| l[i + 1..].strip_suffix("</word>")) else {
                continue;
            };
            let Some(name) = marker(text) else { continue };
            let x = attr(l, "xMin").unwrap_or(0.0);
            let y = attr(l, "yMax").unwrap_or(0.0);
            let col = u8::from(cols == 2 && x >= width / 2.0);
            out.push(Mark {
                name: name.to_string(),
                occ: 0,
                page,
                col,
                y,
                x,
            });
        }
    }
    out.sort_by(|a, b| {
        (a.page, a.col)
            .cmp(&(b.page, b.col))
            .then(a.y.total_cmp(&b.y))
            .then(a.x.total_cmp(&b.x))
    });
    let mut seen = std::collections::HashMap::<String, usize>::new();
    for m in &mut out {
        let n = seen.entry(m.name.clone()).or_default();
        m.occ = *n;
        *n += 1;
    }
    (out, page)
}

/// Horizontal differences below this (pt) are rounding (area `math`).
pub const X_EPS: f64 = 0.3;

/// Area `math`: [`compare`] plus the markers' x positions. A marker on the same
/// line in both PDFs whose `xMin` differs by more than [`X_EPS`] mismatches; the
/// class is the first such marker in reference order (`x Mfrac +0.83pt`: the
/// formula before it is too wide), unless a vertical class comes first.
pub fn compare_math(r: &[Mark], f: &[Mark], pages: (usize, usize), tol: f64) -> Outcome {
    let mut out = compare(r, f, pages, tol, false);
    let key = |m: &Mark| (m.name.clone(), m.occ);
    let fmap: std::collections::HashMap<_, _> = f.iter().map(|m| (key(m), m)).collect();
    let mut first_x: Option<(&Mark, &Mark)> = None;
    for m in r {
        let Some(g) = fmap.get(&key(m)).copied() else {
            continue;
        };
        let same_line = g.page == m.page && g.col == m.col && (g.y - m.y).abs() <= tol;
        if same_line && (g.x - m.x).abs() > X_EPS {
            if !out.diffs.iter().any(|d| d.reference == *m) {
                out.diffs.push(Diff {
                    reference: m.clone(),
                    folio: Some(g.clone()),
                });
            }
            first_x = first_x.or(Some((m, g)));
        }
    }
    if let Some((m, g)) = first_x {
        // the vertical class wins only if it names an earlier marker
        let vertical_first = out.class.is_some()
            && out.diffs.iter().any(|d| {
                d.reference.page < m.page
                    || (d.reference.page == m.page && d.reference.y < m.y - tol)
            });
        if !vertical_first {
            out.class = Some(format!("x {}", kind(&m.name)));
            out.dy = g.x - m.x;
            out.at = format!("{} x ref {:.1} folio {:.1} ({})", m.name, m.x, g.x, m.pos());
        }
    }
    out
}

/// One mismatching marker.
#[derive(Debug, Clone)]
pub struct Diff {
    pub reference: Mark,
    pub folio: Option<Mark>,
}

/// The comparison of one document.
#[derive(Debug, Clone, Default)]
pub struct Outcome {
    pub pages: (usize, usize),
    pub markers: usize,
    pub diffs: Vec<Diff>,
    /// Markers only folio printed.
    pub extra: Vec<String>,
    /// The localised cause: `gap P→Ia`, `break S→P`, `missing N`, `pages`.
    pub class: Option<String>,
    /// For a gap class: folio's gap minus the reference's (pt).
    pub dy: f64,
    /// The markers the class names, with both positions.
    pub at: String,
    /// Area `paragraphs`: the paragraphs whose line breaks differ (`conform/parbreak.rs`).
    pub broken_paragraphs: usize,
}

impl Outcome {
    pub fn mismatch(&self) -> bool {
        !self.diffs.is_empty()
            || !self.extra.is_empty()
            || self.pages.0 != self.pages.1
            || self.broken_paragraphs > 0
    }
    /// One line: the class and where.
    pub fn summary(&self) -> String {
        let class = self.class.as_deref().unwrap_or("-");
        let dy = if class.starts_with("gap") || class.starts_with("top") || class.starts_with("x ")
        {
            format!(" {:+.2}pt", self.dy)
        } else {
            String::new()
        };
        format!(
            "pages {}/{}  off {}/{}  {class}{dy}  {}",
            self.pages.0,
            self.pages.1,
            self.diffs.len() + self.extra.len(),
            self.markers,
            self.at
        )
    }
}

/// Marker kinds whose x is decided by line breaking, not by the construct.
fn x_free(name: &str) -> bool {
    matches!(kind(name), "Z" | "B")
}

/// Compare reference and folio markers (each from [`marks`]); `xcheck`: also compare
/// the x of the markers that start a construct.
pub fn compare(r: &[Mark], f: &[Mark], pages: (usize, usize), tol: f64, xcheck: bool) -> Outcome {
    let x_off = |m: &Mark, g: &Mark| {
        xcheck
            && !x_free(&m.name)
            && g.page == m.page
            && g.col == m.col
            && (g.y - m.y).abs() <= tol
            && (g.x - m.x).abs() > tol
    };
    let key = |m: &Mark| (m.name.clone(), m.occ);
    let fmap: std::collections::HashMap<_, _> = f.iter().map(|m| (key(m), m)).collect();
    let rkeys: std::collections::HashSet<_> = r.iter().map(key).collect();
    let mut out = Outcome {
        pages,
        markers: r.len(),
        ..Outcome::default()
    };
    for m in r {
        let g = fmap.get(&key(m)).copied();
        let off = g.is_none_or(|g| {
            g.page != m.page || g.col != m.col || (g.y - m.y).abs() > tol || x_off(m, g)
        });
        if off {
            out.diffs.push(Diff {
                reference: m.clone(),
                folio: g.cloned(),
            });
        }
    }
    out.extra = f
        .iter()
        .filter(|m| !rkeys.contains(&key(m)))
        .map(|m| format!("{}#{}", m.name, m.occ))
        .collect();
    if !out.mismatch() {
        return out;
    }
    // the localised class: walk the reference order
    let mut prev: Option<(&Mark, &Mark)> = None;
    for m in r {
        let Some(g) = fmap.get(&key(m)).copied() else {
            out.class = Some(format!("missing {}", kind(&m.name)));
            out.at = format!("{} {} → absent", m.name, m.pos());
            return out;
        };
        if let Some((pm, pg)) = prev {
            let same_ref = pm.page == m.page && pm.col == m.col;
            let same_folio = pg.page == g.page && pg.col == g.col;
            if same_ref && same_folio {
                let d = (g.y - pg.y) - (m.y - pm.y);
                if d.abs() > GAP_EPS {
                    out.class = Some(format!("gap {}→{}", kind(&pm.name), kind(&m.name)));
                    out.dy = d;
                    out.at = format!(
                        "{}→{} ref {:.1}→{:.1} folio {:.1}→{:.1} (p{}c{})",
                        pm.name,
                        m.name,
                        pm.y,
                        m.y,
                        pg.y,
                        g.y,
                        m.page,
                        m.col + 1
                    );
                    return out;
                }
            } else if same_ref != same_folio || (g.page, g.col) != (m.page, m.col) {
                out.class = Some(format!("break {}→{}", kind(&pm.name), kind(&m.name)));
                out.at = format!("{} ref {} folio {}", m.name, m.pos(), g.pos());
                return out;
            } else if (g.y - m.y).abs() > GAP_EPS {
                // the first marker of a column, in the same column in both
                out.class = Some(format!("top {}", kind(&m.name)));
                out.dy = g.y - m.y;
                out.at = format!("{} ref {} folio {}", m.name, m.pos(), g.pos());
                return out;
            }
        } else if (g.page, g.col) != (m.page, m.col) || (g.y - m.y).abs() > tol {
            out.class = Some(format!("first {}", kind(&m.name)));
            out.dy = g.y - m.y;
            out.at = format!("{} ref {} folio {}", m.name, m.pos(), g.pos());
            return out;
        }
        if x_off(m, g) {
            out.class = Some(format!("x {}", kind(&m.name)));
            out.dy = g.x - m.x;
            out.at = format!("{} ref x{:.1} folio x{:.1} ({})", m.name, m.x, g.x, m.pos());
            return out;
        }
        prev = Some((m, g));
    }
    if let Some(e) = out.extra.first() {
        out.class = Some(format!("extra {}", kind(e)));
        out.at.clone_from(e);
    } else {
        out.class = Some("pages".into());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

    fn bbox(words: &[(&str, f64, f64)]) -> String {
        let mut s = String::from("<page width=\"600.0\" height=\"800.0\">\n");
        for (w, x, y) in words {
            let _ = writeln!(
                s,
                "    <word xMin=\"{x}\" yMin=\"{}\" xMax=\"{}\" yMax=\"{y}\">{w}</word>",
                y - 8.0,
                x + 20.0
            );
        }
        s + "</page>\n"
    }

    // SPEC §9.2: markers are found and compared per column; a spacing error is
    // localised to the pair of markers around it.
    #[test]
    fn s9_2_markers_and_classes() {
        assert_eq!(marker("Ia12q."), Some("Ia12q"));
        assert_eq!(marker("P3q"), Some("P3q"));
        assert_eq!(marker("Pq"), None);
        assert_eq!(marker("alpha"), None);
        assert_eq!(marker("S3Q"), None);
        assert_eq!(kind("Sss12q"), "Sss");
        let r = bbox(&[
            ("P1q", 50.0, 100.0),
            ("Ia2q", 60.0, 112.0),
            ("P3q", 350.0, 100.0),
        ]);
        let (rm, rp) = marks(&r, 2);
        assert_eq!(rm.iter().map(|m| m.col).collect::<Vec<_>>(), [0, 0, 1]);
        let same = compare(&rm, &rm, (rp, rp), 1.5, true);
        assert!(!same.mismatch());
        let f = bbox(&[
            ("P1q", 50.0, 100.0),
            ("Ia2q", 60.0, 114.5),
            ("P3q", 350.0, 100.0),
        ]);
        let (fm, fp) = marks(&f, 2);
        let o = compare(&rm, &fm, (rp, fp), 1.5, true);
        assert!(o.mismatch());
        assert_eq!(o.class.as_deref(), Some("gap P→Ia"));
        assert!((o.dy - 2.5).abs() < 1e-9);
        let f = bbox(&[
            ("P1q", 50.0, 100.0),
            ("Ia2q", 360.0, 100.0),
            ("P3q", 350.0, 112.0),
        ]);
        let (fm, _) = marks(&f, 2);
        let o = compare(&rm, &fm, (1, 1), 1.5, true);
        assert_eq!(o.class.as_deref(), Some("break P→Ia"));
        let o = compare(&rm, &fm[..1], (1, 1), 1.5, true);
        assert_eq!(o.class.as_deref(), Some("missing Ia"));
        // the horizontal check: an indentation differs on the same line
        let f = bbox(&[
            ("P1q", 50.0, 100.0),
            ("Ia2q", 65.0, 112.0),
            ("P3q", 350.0, 100.0),
        ]);
        let (fm, _) = marks(&f, 2);
        let o = compare(&rm, &fm, (1, 1), 1.5, true);
        assert_eq!(o.class.as_deref(), Some("x Ia"));
        assert!(!compare(&rm, &fm, (1, 1), 1.5, false).mismatch());
    }
}

#[cfg(test)]
mod math_tests {
    use super::*;

    fn mk(name: &str, y: f64, x: f64) -> Mark {
        Mark {
            name: name.into(),
            occ: 0,
            page: 1,
            col: 0,
            y,
            x,
        }
    }

    // SPEC §9.2: area `math` compares x on a line.
    #[test]
    fn s9_2_math_markers_compare_x() {
        let r = [mk("P1q", 100.0, 72.0), mk("Mfrac2q", 100.0, 150.0)];
        let f = [mk("P1q", 100.0, 72.0), mk("Mfrac2q", 100.0, 151.0)];
        let o = compare_math(&r, &f, (1, 1), 0.5);
        assert_eq!(o.class.as_deref(), Some("x Mfrac"));
        assert!(o.mismatch());
        let o = compare_math(&r, &r, (1, 1), 0.5);
        assert!(!o.mismatch());
    }
}
