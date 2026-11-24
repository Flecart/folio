//! Ligature and kerning programs (TeX: The Program §905–§911).
//!
//! [`Reconstitutor::reconstitute`] translates a run of characters
//! `hu[j..=n]` of one font into glyph, ligature and kern nodes, one "cut
//! prefix" at a time, exactly as TeX's `reconstitute` does. The text builder
//! uses it for ordinary text and the hyphenation pass uses it to rebuild
//! hyphenated words, so both always agree on the ligatures and kerns of a
//! word.

// keep: Variable names follow TeX: The Program (b, d, l, r, pi, ...) so the code
// can be checked against the WEB source section by section.
#![allow(
    clippy::many_single_char_names,
    clippy::similar_names,
    clippy::too_many_lines
)]

use crate::font::{Font, FontId, KERN_FLAG, NON_CHAR, STOP_FLAG};
use crate::node::{Glyph, Kern, KernKind, Ligature, Node};
use crate::scaled::Scaled;

/// Makes a glyph node for character `c` of `font` (zero metrics if the
/// character does not exist; callers filter missing characters first).
pub(crate) fn glyph(font: &Font, fid: FontId, c: u16) -> Glyph {
    let m = font.char(c);
    Glyph {
        font: fid,
        ch: c,
        width: m.map_or(Scaled::ZERO, |m| m.width),
        height: m.map_or(Scaled::ZERO, |m| m.height),
        depth: m.map_or(Scaled::ZERO, |m| m.depth),
    }
}

/// State of a reconstitution: the word `hu`, its hyphen values `hyf`, and the
/// optional prefix (`init_list`) for `j = 0`.
pub(crate) struct Reconstitutor<'a> {
    pub font: &'a Font,
    pub fid: FontId,
    /// `hu[0..=n]`; `hu[0]` may be [`NON_CHAR`] for the left boundary.
    pub hu: Vec<u16>,
    /// `hyf[0..=n]`; odd values mark allowed hyphens after `hu[j]`.
    pub hyf: Vec<u8>,
    /// Characters standing for `hu[0]` when `j = 0`.
    pub init_list: Vec<u16>,
    /// Does `init_list` form a ligature?
    pub init_lig: bool,
    /// If so, did that ligature involve the left boundary?
    pub init_lft: bool,
    /// Output of the last call (TeX's `hold_head` list).
    pub out: Vec<Node>,
    /// TeX's `hyphen_passed`.
    pub hyphen_passed: usize,
}

struct LigItem {
    ch: u16,
    /// The original character this pseudo-ligature consumed, if any.
    consumed: Option<u16>,
}

enum Flow {
    Continue,
    Done,
}

impl Reconstitutor<'_> {
    fn odd_hyf(&self, j: usize) -> bool {
        self.hyf.get(j).is_some_and(|h| h % 2 == 1)
    }

    fn push_char(&mut self, c: u16) {
        let g = glyph(self.font, self.fid, c);
        self.out.push(Node::Glyph(g));
    }

    /// Translates the cut prefix starting at `hu[j]` into `self.out` and
    /// returns its last index `m` (TeX's `reconstitute(j, n, bchar, hchar)`).
    #[allow(clippy::too_many_lines)]
    pub fn reconstitute(
        &mut self,
        mut j: usize,
        n: usize,
        mut bchar: u16,
        mut hchar: u16,
    ) -> usize {
        self.hyphen_passed = 0;
        self.out.clear();
        let mut w = Scaled::ZERO;
        let mut lft_hit = false;
        let mut rt_hit = false;
        let mut cur_l = self.hu[j];
        let mut cur_q = 0usize;
        let mut ligature_present = false;
        if j == 0 {
            ligature_present = self.init_lig;
            for c in self.init_list.clone() {
                self.push_char(c);
            }
            if ligature_present {
                lft_hit = self.init_lft;
            }
        } else if cur_l < NON_CHAR {
            self.push_char(cur_l);
        }
        let mut lig_stack: Vec<LigItem> = Vec::new();
        let mut cur_r: u16;
        let mut cur_rh: u16;
        macro_rules! set_cur_r {
            () => {
                cur_r = if j < n { self.hu[j + 1] } else { bchar };
                cur_rh = if self.odd_hyf(j) { hchar } else { NON_CHAR };
            };
        }
        set_cur_r!();

        // keep: wrap_lig: turn the pending characters after `cur_q` into a ligature.
        let wrap_lig = |this: &mut Self,
                        ligature_present: &mut bool,
                        lft_hit: &mut bool,
                        rt_hit: &mut bool,
                        cur_l: u16,
                        cur_q: usize,
                        right: bool,
                        stack_empty: bool| {
            if *ligature_present {
                let orig: Vec<u16> = this
                    .out
                    .drain(cur_q..)
                    .filter_map(|n| {
                        if let Node::Glyph(g) = n {
                            Some(g.ch)
                        } else {
                            None
                        }
                    })
                    .collect();
                let mut lig = Ligature {
                    glyph: glyph(this.font, this.fid, cur_l),
                    orig,
                    left_boundary: false,
                    right_boundary: false,
                };
                if *lft_hit {
                    lig.left_boundary = true;
                    *lft_hit = false;
                }
                if right && stack_empty {
                    lig.right_boundary = true;
                    *rt_hit = false;
                }
                this.out.push(Node::Ligature(Box::new(lig)));
                *ligature_present = false;
            }
        };

        loop {
            // keep: §909: if there's a ligature or kern at the cursor position, ...
            let start = self.font.lig_kern_start(cur_l);
            let flow = 'scan: {
                let Some(mut k) = start else {
                    break 'scan Flow::Done;
                };
                let test_char = if cur_rh < NON_CHAR { cur_rh } else { cur_r };
                loop {
                    let Some(&q) = self.font.lig_kern.get(k) else {
                        break 'scan Flow::Done;
                    };
                    if u16::from(q.next) == test_char && q.skip <= STOP_FLAG {
                        if cur_rh < NON_CHAR {
                            self.hyphen_passed = j;
                            hchar = NON_CHAR;
                            cur_rh = NON_CHAR;
                            break 'scan Flow::Continue;
                        }
                        if hchar < NON_CHAR && self.odd_hyf(j) {
                            self.hyphen_passed = j;
                            hchar = NON_CHAR;
                        }
                        if q.op < KERN_FLAG {
                            // keep: §911: carry out a ligature replacement
                            if cur_l == NON_CHAR {
                                lft_hit = true;
                            }
                            if j == n && lig_stack.is_empty() {
                                rt_hit = true;
                            }
                            let rem = u16::from(q.rem);
                            match q.op {
                                1 | 5 => {
                                    cur_l = rem;
                                    ligature_present = true;
                                }
                                2 | 6 => {
                                    cur_r = rem;
                                    if let Some(top) = lig_stack.last_mut() {
                                        top.ch = cur_r;
                                    } else if j == n {
                                        bchar = NON_CHAR;
                                        lig_stack.push(LigItem {
                                            ch: cur_r,
                                            consumed: None,
                                        });
                                    } else {
                                        let next = self.hu[j + 1];
                                        lig_stack.push(LigItem {
                                            ch: cur_r,
                                            consumed: Some(next),
                                        });
                                    }
                                }
                                3 => {
                                    cur_r = rem;
                                    lig_stack.push(LigItem {
                                        ch: cur_r,
                                        consumed: None,
                                    });
                                }
                                7 | 11 => {
                                    let empty = lig_stack.is_empty();
                                    wrap_lig(
                                        self,
                                        &mut ligature_present,
                                        &mut lft_hit,
                                        &mut rt_hit,
                                        cur_l,
                                        cur_q,
                                        false,
                                        empty,
                                    );
                                    cur_q = self.out.len();
                                    cur_l = rem;
                                    ligature_present = true;
                                }
                                _ => {
                                    cur_l = rem;
                                    ligature_present = true;
                                    if let Some(top) = lig_stack.pop() {
                                        if let Some(c) = top.consumed {
                                            self.push_char(c);
                                            j += 1;
                                        }
                                        if let Some(t) = lig_stack.last() {
                                            cur_r = t.ch;
                                        } else {
                                            set_cur_r!();
                                        }
                                    } else if j == n {
                                        break 'scan Flow::Done;
                                    } else {
                                        self.push_char(cur_r);
                                        j += 1;
                                        set_cur_r!();
                                    }
                                }
                            }
                            if q.op > 4 && q.op != 7 {
                                break 'scan Flow::Done;
                            }
                            break 'scan Flow::Continue;
                        }
                        w = self.font.kern_of(q);
                        break 'scan Flow::Done;
                    }
                    if q.skip >= STOP_FLAG {
                        if cur_rh == NON_CHAR {
                            break 'scan Flow::Done;
                        }
                        cur_rh = NON_CHAR;
                        break 'scan Flow::Continue;
                    }
                    k += usize::from(q.skip) + 1;
                }
            };
            if matches!(flow, Flow::Continue) {
                continue;
            }
            // keep: §910: append a ligature and/or kern to the translation
            let empty = lig_stack.is_empty();
            let right = rt_hit;
            wrap_lig(
                self,
                &mut ligature_present,
                &mut lft_hit,
                &mut rt_hit,
                cur_l,
                cur_q,
                right,
                empty,
            );
            if w != Scaled::ZERO {
                self.out.push(Node::Kern(Kern {
                    width: w,
                    kind: KernKind::Font,
                }));
                w = Scaled::ZERO;
            }
            if let Some(top) = lig_stack.pop() {
                cur_q = self.out.len();
                cur_l = top.ch;
                ligature_present = true;
                // keep: pop_lig_stack
                if let Some(c) = top.consumed {
                    self.push_char(c);
                    j += 1;
                }
                if let Some(t) = lig_stack.last() {
                    cur_r = t.ch;
                } else {
                    set_cur_r!();
                }
                continue;
            }
            break;
        }
        j
    }
}

/// Translates a whole run of characters of one font (with boundary
/// characters at both ends) into nodes, as TeX's main loop does.
pub(crate) fn translate_run(
    font: &Font,
    fid: FontId,
    chars: &[u16],
    right_boundary: bool,
) -> Vec<Node> {
    let n = chars.len();
    let mut hu = Vec::with_capacity(n + 2);
    hu.push(NON_CHAR);
    hu.extend_from_slice(chars);
    hu.push(NON_CHAR);
    let mut r = Reconstitutor {
        font,
        fid,
        hu,
        hyf: vec![0; n + 2],
        init_list: Vec::new(),
        init_lig: false,
        init_lft: false,
        out: Vec::new(),
        hyphen_passed: 0,
    };
    let bchar = if right_boundary { font.bchar } else { NON_CHAR };
    let mut result = Vec::with_capacity(n);
    let mut j = 0;
    while j <= n {
        j = r.reconstitute(j, n, bchar, NON_CHAR) + 1;
        result.append(&mut r.out);
    }
    result
}
