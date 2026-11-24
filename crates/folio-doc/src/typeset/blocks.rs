//! Block material: headings (`\@startsection`), lists, environments, theorems, title,
//! abstract, TOC/LOF/LOT, floats, verbatim and display math.

use super::inline::HItem;
use super::{hbox_nat, hbox_to, vbox_nat, Engine, FloatBox, PageMarker, VItem};
use crate::class;
use crate::tree::{
    Caption, EnvKind, FloatKind, FontDecl, Item, ListKind, ListOf, ListOpts, MathEnv, Node,
    ParDecl, RefKind, Series, Shape, Size, Theorem, TitleData,
};
use folio_layout::{
    BoxNode, Glue, GlueKind, Node as LNode, NodeList, Order, Rule, Scaled, Whatsit,
};
use std::sync::Arc;

/// Paragraph parameters a block overrides for one paragraph (headings).
#[derive(Clone, Copy, Debug, Hash)]
pub struct ParOverride {
    /// `\interlinepenalty`
    pub inter_line: i32,
    /// `\raggedright`
    pub raggedright: bool,
    /// `\hangindent`
    pub hang: Option<Scaled>,
}

fn fil() -> Glue {
    Glue {
        stretch: Scaled::pt(1),
        stretch_order: Order::Fil,
        ..Glue::ZERO
    }
}

impl Engine<'_> {
    /// Dispatches one tree node.
    #[allow(clippy::too_many_lines)]
    pub(crate) fn node(&mut self, n: &Node) {
        // a `SyncTeX` point is for the text right after it (SPEC §9.4): one that other
        // code typeset in its own way is not given to later text
        if self.sync_pending.is_some() && !matches!(n, Node::Text(_)) {
            self.sync_pending = None;
        }
        match n {
            Node::Text(t) => self.text(t),
            Node::Logo(l) => self.logo(*l == crate::tree::Logo::LaTeX),
            Node::PageVar(v) => self.page_var_in_body(*v),
            Node::Space => self.space(),
            Node::Tie => {
                let f = self.font();
                self.push_item(HItem::Tie(f));
            }
            Node::ControlSpace => {
                let f = self.font();
                self.push_item(HItem::CtrlSpace(f));
            }
            Node::SpaceFactor(s) => {
                if self.cur_par().is_some() {
                    self.push_item(HItem::Sf(*s));
                }
            }
            Node::ItalicCorr => self.italic_corr(),
            Node::MaybeIc => self.maybe_ic(),
            Node::Group(c) => self.group(c),
            Node::Inline(c) => self.nodes(c),
            Node::Font(d) => self.font_decl(*d),
            Node::Color(d) => self.color_decl(d),
            Node::Par(d) => {
                let st = self.st_mut();
                st.align = *d;
                if *d != ParDecl::Justified {
                    st.lengths.insert("parindent".into(), Glue::ZERO);
                }
            }
            Node::Symbol { font, code } => {
                if let Some(f) = self.symbol_font(font) {
                    self.push_item(HItem::Char(f, *code));
                }
            }
            Node::Accent { accent, base } => {
                let font = self.font();
                let code = crate::encoding::accent_code(self.enc, *accent);
                let bchar = match base.as_slice() {
                    [Node::Text(t)] if t.chars().count() == 1 => t.chars().next(),
                    _ => None,
                };
                match (code, bchar) {
                    (Some(a), Some(b)) => {
                        let bcode = match crate::encoding::encode(b, self.enc) {
                            crate::encoding::Glyphs::Code(c) => c,
                            _ => b as u16,
                        };
                        self.make_accent(font, a, font, bcode);
                    }
                    _ => self.group(base),
                }
            }
            Node::Math { body, display } => self.inline_math(body, *display),
            // linked to its label(s) (each key its own link, SPEC §8)
            Node::Ref {
                kind: kind @ (RefKind::VRef | RefKind::VPageRef),
                keys,
                text,
            } => self.vpageref(*kind == RefKind::VRef, keys, text.as_deref()),
            Node::Ref { kind, keys, text } => self.reference(*kind, keys, text.as_deref()),
            Node::Cite { cmd, keys, notes } => {
                // each name, year or number is linked to its entry (`cite_part`)
                self.cite(cmd, keys, notes);
            }
            Node::Footnote {
                mark,
                body,
                minipage,
            } => self.footnote(mark, body, *minipage),
            Node::FootnoteMark(m) => self.fn_mark_only(m),
            Node::Link { target, body } => {
                // `\url` without hyperref is only typewriter text (SPEC §8)
                if self.doc.settings.hyperref {
                    let kind = if target.starts_with('#') {
                        super::links::LinkKind::Internal
                    } else {
                        super::links::LinkKind::Url
                    };
                    self.link_open(target, kind);
                    self.group(body);
                    self.link_close(kind);
                } else {
                    self.group(body);
                }
            }
            Node::Url(u) => self.url(u, None),
            Node::UrlRm(u) => self.url(u, Some("rm")),
            Node::Anchor(a) => self.anchor(a),
            Node::Sync(off) => self.sync_pending = Some(*off),
            Node::Label(k) => self.anchor(&format!("L:{k}")),
            Node::Image { path, opts } => self.image_node(path, opts),
            Node::HSpace { len, .. } => {
                let g = self.glue_of(&len.0);
                if self.cur_par().is_some() || !self.in_vertical() {
                    self.push_node(LNode::glue(g));
                } else {
                    // \hspace at the start of a paragraph starts it
                    self.push_node(LNode::glue(g));
                }
            }
            Node::HFill(order) => {
                let g = Glue {
                    stretch: Scaled::pt(1),
                    stretch_order: match order {
                        1 => Order::Fil,
                        3 => Order::Fil,
                        _ => Order::Fill,
                    },
                    shrink: if *order == 3 {
                        Scaled::pt(1)
                    } else {
                        Scaled::ZERO
                    },
                    shrink_order: if *order == 3 {
                        Order::Fil
                    } else {
                        Order::Normal
                    },
                    ..Glue::ZERO
                };
                self.push_node(LNode::glue(g));
            }
            Node::Kern(len) => {
                let w = self.dimen_of(&len.0);
                if len.0.ends_with("em") && (len.0 == "1em" || len.0 == "2em" || len.0 == "0.5em") {
                    self.push_node(LNode::glue(Glue::fixed(w)));
                } else {
                    self.push_node(LNode::kern(w));
                }
            }
            Node::LineBreak { space, star } => {
                self.line_break(space.as_ref().map(|s| s.0.as_str()), *star);
            }
            Node::Penalty(p) => {
                if self.cur_par().is_some() {
                    self.push_node(LNode::Penalty(*p));
                } else if *p <= -10_000 {
                    // \linebreak in vertical mode: ignored
                }
            }
            Node::PageBreak(p) => {
                if self.is_main() {
                    if self.cur_par().is_none() {
                        self.vpush(LNode::Penalty(*p));
                    } else {
                        // `\pagebreak[n]` in a paragraph: `\vadjust{\penalty..}`, a break
                        // after the line it ends up in (SPEC §6.3)
                        self.vadjust(vec![LNode::Penalty(*p)]);
                    }
                }
            }
            Node::SkipBreak { penalty, len } => {
                // `\par\ifdim\lastskip<len \removelastskip\penalty p\vskip len\fi`
                self.par_end();
                let g = self.glue_of(&len.0);
                let c = self.ctx();
                if c.mp_top {
                    return;
                }
                let last =
                    super::last_non_anchor(&c.v.items).and_then(|k| match c.v.items.get(k) {
                        Some(VItem::N(LNode::Glue(l))) => Some((k, l.spec.width)),
                        _ => None,
                    });
                if last.is_some_and(|(_, w)| w >= g.width) {
                    return;
                }
                if let Some((k, _)) = last {
                    c.v.items.remove(k);
                }
                if self.is_main() {
                    self.vpush(LNode::Penalty(*penalty));
                }
                // `\smallskip` is `\vspace\smallskipamount`: `\vskip\z@skip` after it, so
                // a second `\..break` sees no last skip
                self.vskip(g);
                self.vskip(Glue::ZERO);
            }
            Node::Box { kind, body } => self.box_node(kind, body),
            // `\hrule` (empty width, SPEC §4.5): a rule in the vertical list
            Node::Rule {
                raise: None,
                width,
                height,
            } if width.0.is_empty() => {
                self.par_end();
                let h = self.dimen_of(&height.0);
                let w = self.line_width();
                self.vpush(LNode::Rule(Rule {
                    width: Some(w),
                    height: Some(h),
                    depth: Some(Scaled::ZERO),
                }));
            }
            Node::Rule {
                raise,
                width,
                height,
            } => self.rule(raise.as_ref().map(|r| r.0.as_str()), &width.0, &height.0),
            Node::NoIndent => self.noindent(),
            Node::LeaveVMode => {
                if self.cur_par().is_none() {
                    self.ensure_par();
                }
            }
            Node::Indent => {
                if self.cur_par().is_some() {
                    let w = self.register("parindent").map_or(Scaled::ZERO, |g| g.width);
                    self.push_node(LNode::empty_hbox(w));
                } else {
                    self.ensure_par();
                }
            }
            Node::ParBreak => {
                let had_par = self.cur_par().is_some();
                self.par_end();
                self.resume_after_display = false;
                if let Some(c) = self.ctx.last_mut() {
                    c.endpe = false;
                    if !had_par && !c.nobreak {
                        c.no_indent_next = false;
                    }
                }
            }
            Node::SetLength { name, value, add } => self.set_length(name, &value.0, *add),
            Node::Language(l) => {
                self.set_language(l);
                let lang = self.st().lang;
                let (a, b) = self.hyphen_mins();
                if let Some(p) = self.cur_par() {
                    p.items
                        .push(HItem::Node(LNode::Whatsit(Box::new(Whatsit::Language {
                            lang,
                            left_min: a,
                            right_min: b,
                        }))));
                }
            }
            Node::Mark { left, right } => {
                let l = match left {
                    Some(l) => {
                        self.cur_left_mark.clone_from(l);
                        l.clone()
                    }
                    None => self.cur_left_mark.clone(),
                };
                let m = LNode::Mark(Box::new(folio_layout::Mark {
                    class: 0,
                    text: format!("{l}\u{1f}{right}"),
                }));
                if self.cur_par().is_some() {
                    self.push_node(m);
                } else {
                    self.vpush(m);
                }
            }
            Node::Listing(l) => self.listing(l),
            Node::Verbatim {
                text,
                listing,
                inline,
            } => {
                if *inline && *listing {
                    self.lst_chars(text);
                } else if *inline {
                    self.verb(text);
                } else {
                    self.verbatim_block(text, *listing);
                }
            }
            // ---- blocks
            Node::Heading(h) => self.heading(
                h.level,
                h.number.as_deref(),
                &h.title,
                &h.mark,
                &h.anchor,
                h.appendix,
                h.star,
            ),
            Node::VSpace { len, star } => {
                let g = self.glue_of(&len.0);
                if self.cur_par().is_some() {
                    // \vspace in a paragraph: `\vadjust{\vskip #1 \vskip\z@skip}`, after
                    // the line it ends up in; the zero skip keeps a following \addvspace
                    // (a heading's, a list's) from absorbing it
                    // `\@bsphack`..`\@esphack`: after a space, `\nobreak\hskip\z@skip` and
                    // the space after it is ignored (no second breakpoint): a break at
                    // the space before it puts the adjustment in the next line, so the
                    // skip comes after that line
                    let space = self
                        .cur_par()
                        .is_some_and(|p| matches!(p.items.last(), Some(HItem::Space(_))));
                    // revtex's `\@vspace@ltx`: `\vadjust{\@restorepar\nobreak\vskip..}`
                    let mut adj = Vec::with_capacity(3);
                    if self.doc.class.name == "revtex4-2" {
                        adj.push(LNode::Penalty(10_000));
                    }
                    adj.extend([LNode::glue(g), LNode::glue(Glue::ZERO)]);
                    self.vadjust(adj);
                    if space {
                        // the space after it is ignored (`float_anchor_start`)
                        self.push_node(LNode::Penalty(10_000));
                        self.push_node(LNode::glue(Glue::ZERO));
                    }
                } else if *star {
                    self.vspace_star(g);
                } else {
                    self.addvspace_or_skip(g);
                    // LaTeX's \@vspace: `\vskip #1 \vskip\z@skip`, so that a following
                    // \addvspace does not absorb it
                    self.vskip(Glue::ZERO);
                }
            }
            Node::VSkip { len, add } => {
                let g = self.glue_of(&len.0);
                if self.cur_par().is_some() {
                    self.pending_vspace.push(g);
                } else if *add {
                    self.addvspace(g);
                } else {
                    self.vskip(g);
                }
            }
            Node::VFill => {
                self.par_end();
                self.vskip(Glue::fill());
            }
            Node::List {
                kind,
                depth,
                items,
                opts,
            } => self.list(*kind, *depth, items, opts),
            Node::Float {
                kind,
                placement,
                body,
                wide,
            } => self.float(*kind, placement, body, *wide),
            Node::Caption(c) => self.caption(c),
            Node::Tabular(t) => self.tabular(t),
            Node::DisplayMath(m) => self.display_math(m),
            Node::Env { kind, body } => self.env(*kind, body),
            Node::Theorem(t) => self.theorem(t),
            Node::TcBox(b) => self.tcbox(b),
            Node::Wrap(w) => self.wrap_float(w),
            Node::NiceFrac { num, den } => self.nicefrac(num, den),
            Node::TitleBlock(t) => self.title(t),
            Node::Abstract(b) => self.abstract_env(b),
            Node::ListOf(c) => self.list_of(c),
            Node::Bibliography(items) => self.bibliography(items),
            Node::Index => self.print_index(),
            Node::NewPage => {
                self.flush_runin();
                self.par_end();
                self.newpage_ends_nobreak();
                if self.is_main() {
                    self.newpage_depth_skip();
                    self.vskip(Glue::fil());
                    self.vpush(LNode::Penalty(-10_000));
                }
            }
            Node::ClearPage { double } => {
                self.flush_runin();
                self.par_end();
                self.newpage_ends_nobreak();
                if self.is_main() && !self.clear_off() {
                    self.clear_page(*double && self.doc.class.twoside);
                }
            }
            Node::ClearTo { odd } => {
                self.par_end();
                if self.is_main() && !self.clear_off() {
                    self.vitem(VItem::Clear(if *odd { 1 } else { 3 }));
                    self.set_ctx_prev_depth(Some(Scaled::ZERO));
                }
            }
            Node::FloatBarrier => {
                self.par_end();
                if self.is_main() {
                    self.vitem(VItem::FloatBarrier);
                }
            }
            Node::PageStyle { style, this_page } => self.page_marker(PageMarker::PageStyle {
                style: style.clone(),
                this_page: *this_page,
            }),
            Node::PageNumbering(s) => self.page_marker(PageMarker::PageNumbering(s.clone())),
            Node::SetPage(n) => self.page_marker(PageMarker::SetPage(*n)),
            Node::EnlargePage(l) => {
                let d = self.dimen_of(&l.0);
                if self.is_main() {
                    self.par_end();
                    self.vitem(VItem::Enlarge(d));
                }
            }
            Node::Geometry(g) => {
                self.par_end();
                let geom = match g {
                    Some(s) => {
                        // \newgeometry keeps the paper options of the preamble
                        let mut kv: Vec<(String, String)> = self
                            .doc
                            .settings
                            .geometry
                            .iter()
                            .filter(|(k, _)| {
                                // \newgeometry keeps the paper and head/foot sizes
                                k.ends_with("paper")
                                    || matches!(
                                        k.as_str(),
                                        "paper"
                                            | "landscape"
                                            | "headheight"
                                            | "headsep"
                                            | "footskip"
                                    )
                            })
                            .cloned()
                            .collect();
                        kv.extend(crate::keyval::pairs(s));
                        self.apply_geometry(&kv)
                    }
                    None => self.base_geom.clone(),
                };
                self.geom = geom.clone();
                let w = self.column_width();
                if let Some(c) = self.ctx.first_mut() {
                    c.width = w;
                }
                if self.is_main() {
                    self.vitem(VItem::Geometry(Box::new(geom)));
                }
            }
            Node::Columns { n, top } => self.columns(*n, top),
            Node::ColumnGrid(n) => self.column_grid(*n),
            Node::MultiCols { n, pre, body, star } => self.multicols(*n, pre, body, *star),
            Node::Beamer(b) => self.beamer_node(b),
            Node::MarginNote { left, body } => self.margin_note(left.as_deref(), body),
            Node::Picture(p) => self.picture(p),
            Node::Tikz(p) => self.tikz_picture(p),
            Node::XyMatrix(m) => self.xy_matrix(m),
            Node::HangIndent(l) => {
                let hang = self.dimen_of(&l.0);
                self.par_override = Some(ParOverride {
                    inter_line: 0,
                    raggedright: false,
                    hang: Some(hang),
                });
            }
            Node::IfNarrower(c) => {
                let w = self.hbox_of(&c.probe).width;
                let max = self.dimen_of(&c.max.0);
                self.nodes(if w < max { &c.narrow } else { &c.wide });
            }
            Node::ColumnBreak => {
                if self.in_multicol > 0 {
                    // \columnbreak: \penalty-\@M (after the current line in a paragraph)
                    if self.cur_par().is_some() {
                        self.vadjust(vec![LNode::Penalty(-10_000)]);
                    } else {
                        self.vpush(LNode::Penalty(-10_000));
                    }
                }
            }
        }
    }

    /// `multicols` (SPEC §6.3 item 5): the text before it in full width, then the body
    /// as one vertical list of `(\linewidth − (n−1)\columnsep) / n`, which the page
    /// builder splits into columns (balanced unless `multicols*`), between
    /// `\multicolsep` skips.
    fn multicols(&mut self, n: u8, pre: &[Node], body: &[Node], star: bool) {
        self.par_end();
        self.nodes(pre);
        self.par_end();
        if !self.is_main() || n < 2 {
            if n >= 2 {
                self.warn_once("multicols", "`multicols` is typeset in one column".into());
            }
            self.nodes(body);
            self.par_end();
            return;
        }
        let n = n.min(10);
        let lw = self.line_width();
        let sep = self
            .register("columnsep")
            .map_or(Scaled::pt(10), |g| g.width);
        let colw = Scaled((lw - sep.mul_int(i32::from(n) - 1)).0 / i32::from(n));
        let msep = Glue::new(Scaled::pt(12), Scaled::pt(4), Scaled::pt(3));
        self.addvspace(msep);
        // the body continues the paragraph state (\@afterheading after `[\section]`)
        let (no_indent, club, nobreak) = self.ctx.last().map_or((false, false, false), |c| {
            (c.no_indent_next, c.club_next, c.nobreak)
        });
        self.in_multicol += 1;
        let outer_topskip = self.multicol_topskip.take();
        let mut c = super::Ctx::new(super::CtxKind::VBox, colw, Scaled::ZERO);
        c.no_indent_next = no_indent;
        c.club_next = club;
        c.nobreak = nobreak;
        self.ctx.push(c);
        self.push_state();
        // multicol: \tolerance\multicoltolerance (9999), \pretolerance -1,
        // \emergencystretch 4pt per column
        let l = &mut self.st_mut().lengths;
        l.insert("#tolerance".into(), Glue::fixed(Scaled(9999)));
        l.insert("#pretolerance".into(), Glue::fixed(Scaled(-1)));
        self.st_mut().sloppy = None;
        self.st_mut().lengths.insert(
            "#emergencystretch".into(),
            Glue::fixed(Scaled::pt(4).mul_int(i32::from(n))),
        );
        self.nodes(body);
        self.par_end();
        self.pop_state();
        self.in_multicol -= 1;
        let first_top_skip = std::mem::replace(&mut self.multicol_topskip, outer_topskip);
        let list: NodeList = self
            .ctx
            .pop()
            .map(|c| c.v.items)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|i| match i {
                VItem::N(n) => Some(n),
                _ => None,
            })
            .collect();
        if let Some(c) = self.ctx.last_mut() {
            c.no_indent_next = false;
            c.club_next = false;
            c.nobreak = false;
        }
        self.vitem(VItem::MultiCol(Box::new(super::MultiColItem {
            n,
            colw,
            sep,
            width: lw,
            list,
            balance: !star,
            first_top_skip,
        })));
        self.addvspace(msep);
        if let Some(c) = self.ctx.last_mut() {
            c.endpe = true;
        }
    }

    /// `\onecolumn` / `\twocolumn[top]` (SPEC §6.3 item 5): a cleared page, then
    /// the new column width; the optional material is set in a `\vbox` of
    /// `\textwidth` with `\@parboxrestore` and ends with `\vskip-\dbltextfloatsep`
    /// (`\@topnewpage`).
    fn columns(&mut self, n: u8, top: &[Node]) {
        self.par_end();
        if !self.is_main() {
            return;
        }
        let n = n.clamp(1, 2);
        self.cols = n;
        let w = self.column_width();
        if let Some(c) = self.ctx.first_mut() {
            c.width = w;
        }
        let tb = if n == 2 && !top.is_empty() {
            let tw = self.geom.text_width;
            Some(self.top_matter(tw, |e| e.nodes(top)))
        } else {
            None
        };
        self.vitem(VItem::Columns(n, tb));
    }

    /// revtex's `\onecolumngrid`/`\twocolumngrid` (ltxgrid, SPEC §6.3 item 5): the
    /// paragraph ends and the column width changes; the page loop sets the page so far
    /// above the new grid (`VItem::Grid`).
    fn column_grid(&mut self, n: u8) {
        self.par_end();
        if !self.is_main() {
            return;
        }
        let n = n.clamp(1, 2);
        if n == self.cols {
            return;
        }
        self.cols = n;
        let w = self.column_width();
        if let Some(c) = self.ctx.first_mut() {
            c.width = w;
        }
        self.vitem(VItem::Grid(n));
    }

    /// The box of `\@topnewpage`: material of width `w` set by `f`, then
    /// `\vskip-\dbltextfloatsep`.
    pub(crate) fn top_matter(&mut self, w: Scaled, f: impl FnOnce(&mut Self)) -> BoxNode {
        let c = super::Ctx::new(super::CtxKind::VBox, w, Scaled::ZERO);
        self.ctx.push(c);
        self.push_state();
        self.st_mut()
            .lengths
            .insert("parindent".into(), Glue::fixed(Scaled::ZERO));
        self.st_mut().lengths.insert("parskip".into(), Glue::ZERO);
        self.parbox_restore();
        f(self);
        self.par_end();
        self.pop_state();
        let mut list: Vec<LNode> = self
            .ctx
            .pop()
            .map(|c| c.v.items)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|i| match i {
                VItem::N(n) => Some(n),
                _ => None,
            })
            .collect();
        let dts = self.register("dbltextfloatsep").unwrap_or(Glue::new(
            Scaled::pt(20),
            Scaled::pt(2),
            Scaled::pt(4),
        ));
        list.push(LNode::glue(neg(dts)));
        let mut b = vbox_nat(list);
        b.width = w;
        b
    }

    /// `\clearpage` (`\cleardoublepage` if `double`): its `\vbox{}` leaves
    /// `\prevdepth` at 0pt (SPEC §6.2).
    pub(crate) fn clear_page(&mut self, double: bool) {
        self.vitem(VItem::Clear(u8::from(double)));
        self.set_ctx_prev_depth(Some(Scaled::ZERO));
    }

    /// `\marginpar` / `\marginnote` (SPEC §5.4): the note is a `\parbox[t]` of
    /// `\marginparwidth` whose first baseline is the baseline of the line it is in (or
    /// the last line before it), `\marginparsep` right of the text (left of it with
    /// `\reversemarginpar`, or on even pages of a two-sided document: decided from the
    /// page of the previous pass for a note with a `left` text, after pagination
    /// otherwise, ADR-0018). It is set in the vertical list after that line as a
    /// box of no height, so it takes no room; notes that would overlap are not moved.
    fn margin_note(&mut self, left: Option<&[Node]>, body: &[Node]) {
        // in two columns the side depends on the column, known only when it is shipped
        // (DEVIATIONS D-030): the note is left out
        if !self.is_main() || self.cols == 2 {
            return;
        }
        let anchor = format!("@mp{}", self.margin_notes);
        self.margin_notes += 1;
        let reverse = self.doc.settings.names.contains_key("@reversemarginpar");
        // the tufte classes' `asymmetric` layout: the margin is on the right of every page
        let switch = self.doc.class.family != crate::tree::ClassFamily::Tufte;
        // the page decides the side only in a two-sided layout; when the text is the
        // same on both sides the side changes no geometry and is set after pagination
        // (ADR-0018), else the page of the previous pass is read (SPEC §7)
        let by_page = self.doc.class.twoside && switch;
        let defer = by_page && left.is_none();
        let page_even = || {
            self.page_of(&anchor)
                .and_then(|p| p.parse::<i64>().ok())
                .is_some_and(|p| p % 2 == 0)
        };
        let on_left = reverse != (by_page && !defer && page_even());
        let width = self
            .register("marginparwidth")
            .map_or(Scaled::pt(57), |g| g.width);
        let sep = self
            .register("marginparsep")
            .map_or(Scaled::pt(11), |g| g.width);
        let text = match (on_left, left) {
            (true, Some(l)) => l,
            _ => body,
        };
        self.push_state();
        self.font_decl(FontDecl::Normal);
        let list = self.vlist_of(text, width, true);
        self.pop_state();
        let list: NodeList = list
            .into_iter()
            .skip_while(|n| matches!(n, LNode::Glue(_) | LNode::Penalty(_)))
            .collect();
        let first_h = list
            .iter()
            .find_map(|n| match n {
                LNode::HList(b) | LNode::VList(b) => Some(b.height),
                _ => None,
            })
            .unwrap_or(Scaled::ZERO);
        let mut note = super::vbox_nat(list);
        note.width = width;
        let tw = self.line_width();
        let dx = if on_left { -(width + sep) } else { tw + sep };
        let row = if defer {
            let k = self.deferred.len();
            self.deferred.push(super::Deferred::MarginSide {
                anchor: anchor.clone(),
                reverse,
                left: -(width + sep),
                right: tw + sep,
            });
            let m = self.marker(PageMarker::Deferred(k));
            super::hbox_nat(vec![m, LNode::kern(dx), note.into_vlist()])
        } else {
            super::hbox_nat(vec![LNode::kern(dx), note.into_vlist()])
        };
        let ins = folio_layout::Insert {
            class: super::pages::MARGIN,
            list: vec![row.into_hlist()],
            height: first_h,
            depth: Scaled::ZERO,
            split_top_skip: Glue::ZERO,
            float_cost: 0,
        };
        self.anchor(&anchor);
        if self.cur_par().is_some() {
            self.push_node(LNode::Insert(Box::new(ins)));
        } else {
            let d = self.ctx_prev_depth().unwrap_or(Scaled::ZERO);
            self.vpush(super::margin_box(ins, d));
        }
    }

    /// `\vspace*{g}` in vertical mode (LaTeX's `\@vspacer`): an invisible rule that keeps
    /// the space at a page top, `\nobreak`, the skip and `\vskip\z@skip`; `\prevdepth`
    /// is what it was before the rule.
    pub(crate) fn vspace_star(&mut self, g: Glue) {
        let pd = self.ctx_prev_depth();
        self.vpush(LNode::Rule(Rule {
            width: Some(Scaled::ZERO),
            height: Some(Scaled::ZERO),
            depth: Some(Scaled::ZERO),
        }));
        self.vpush(LNode::Penalty(10_000));
        self.vskip(g);
        self.vskip(Glue::ZERO);
        self.set_ctx_prev_depth(pd);
    }

    /// `\let\clearpage\relax` is in effect (in the current group).
    fn clear_off(&self) -> bool {
        self.register("#noclear")
            .is_some_and(|g| g.width > Scaled::ZERO)
    }

    pub(crate) fn is_main(&self) -> bool {
        matches!(self.ctx.last().map(|c| &c.kind), Some(super::CtxKind::Main))
    }

    /// Vertical mode: no paragraph open, and not the empty paragraph TeX resumes after a
    /// display (`resume_after_display`, horizontal mode until the next `\par`).
    pub(crate) fn in_vertical(&self) -> bool {
        self.ctx.last().is_some_and(|c| c.par.is_none()) && !self.resume_after_display
    }

    pub(crate) fn page_marker(&mut self, m: PageMarker) {
        let w = self.marker(m);
        if self.cur_par().is_some() {
            self.push_node(w);
        } else {
            self.vpush(w);
        }
    }

    fn addvspace_or_skip(&mut self, g: Glue) {
        self.vskip(g);
    }

    fn line_break(&mut self, space: Option<&str>, star: bool) {
        let centercr = self.st().lengths.contains_key("#centercr");
        if self.st().align != ParDecl::Justified || self.in_vertical() || centercr {
            // \@centercr: \par, then cancel the next \parskip
            if self.in_vertical() {
                return;
            }
            self.par_end();
            let ps = self.register("parskip").unwrap_or(Glue::ZERO);
            self.vskip(Glue {
                width: -ps.width,
                stretch: -ps.stretch,
                shrink: -ps.shrink,
                ..ps
            });
            if let Some(s) = space {
                let g = self.glue_of(s);
                self.vskip(g);
            }
            if let Some(c) = self.ctx.last_mut() {
                c.no_indent_next = false;
            }
            return;
        }
        if self.in_hbox() {
            return;
        }
        if let Some(p) = self.cur_par() {
            while matches!(p.items.last(), Some(HItem::Space(_))) {
                p.items.pop();
            }
        }
        // \@gnewline: \unskip \vadjust{\vskip #1} \nobreak \hfil \break; `\\*` adds
        // \vadjust{\penalty\@M}
        if star {
            self.vadjust(vec![LNode::Penalty(10_000)]);
        }
        if let Some(s) = space {
            let g = self.glue_of(s);
            self.vadjust(vec![LNode::glue(g)]);
        }
        self.push_node(LNode::Penalty(10_000));
        self.push_node(LNode::glue(fil()));
        self.push_node(LNode::Penalty(-10_000));
    }

    /// TeX's `\vadjust{..}` in a paragraph: `list` goes to the vertical list after the
    /// line this point ends up in (an insertion of class `VADJUST` that migrates out of
    /// the line, unpacked by `par_end`).
    pub(crate) fn vadjust(&mut self, list: Vec<LNode>) {
        self.push_node(LNode::Insert(Box::new(folio_layout::Insert {
            class: super::pages::VADJUST,
            list,
            height: Scaled::ZERO,
            depth: Scaled::ZERO,
            split_top_skip: Glue::ZERO,
            float_cost: 0,
        })));
    }

    // ------------------------------------------------------------ headings

    #[allow(clippy::too_many_lines, clippy::too_many_arguments)]
    fn heading(
        &mut self,
        level: i32,
        number: Option<&str>,
        title: &[Node],
        mark: &str,
        anchor: &str,
        appendix: bool,
        star: bool,
    ) {
        // `\if@noskipsec \leavevmode \fi \par`: a run-in heading without text yet is a
        // line of its own (and the next heading's before-skip applies)
        if self.cur_par().is_none() && self.ctx.last().is_some_and(|c| c.runin.is_some()) {
            self.ensure_par();
        }
        let is_book = self.doc.class.has_chapters();
        if level <= 0 && (is_book || level == -1) {
            self.chapter_head(level, number, title, mark, anchor, appendix, true);
            return;
        }
        let style = self
            .doc
            .settings
            .section_styles
            .get(&level)
            .cloned()
            .unwrap_or_else(|| {
                let mut s = class::section_style(level);
                if level >= 5 {
                    // `\subparagraph`: `\@startsection{subparagraph}{5}{\parindent}..`
                    s.indent = class::par_indent(self.doc.class.size, self.doc.class.twocolumn);
                }
                s
            });
        // titlesec's or KOMA-Script's format of this level (D-300)
        let fmt = self.doc.settings.heading_formats.get(&level).cloned();
        self.par_end();
        // \@startsection: \addpenalty\@secpenalty \addvspace{beforeskip}
        self.push_state();
        self.font_decl(FontDecl::Normal);
        self.font_decl(FontDecl::Size(Size::Normal));
        // titlesec turns the skips into lengths when it is loaded, in the preamble's font:
        // Computer Modern's x-height (0.430555em) at the normal size, whatever text font
        // the document selects later (D-300)
        let ex = if self.doc.settings.packages.contains_key("titlesec") {
            Scaled(self.size_sp()).xn_over_d(430_555, 1_000_000)
        } else {
            self.ex()
        };
        // the run-in afterskip (`-1em`) is read in the surrounding font, not the title's
        let em_normal = self.em();
        self.pop_state();
        let unit = if style.abs { Scaled::pt(1) } else { ex };
        // thousandths of `u` as TeX scans `3.5ex` or `22.762pt`
        let times = |u: Scaled, t: i32| {
            let frac = format!("{:03}", (t % 1000).abs());
            crate::dims::apply_factor(u, t < 0, (t / 1000).abs(), &frac)
        };
        let exg = |t: (i32, i32, i32), exact: Option<Scaled>| {
            // an exact natural width comes with stretch and shrink in ex
            let u = if exact.is_some() { ex } else { unit };
            Glue::new(
                exact.unwrap_or_else(|| times(unit, t.0)),
                times(u, t.1),
                times(u, t.2),
            )
        };
        let number = if style.no_number { None } else { number };
        let upper_title;
        let title = if style.upper {
            upper_title = crate::tree::uppercase_nodes(title);
            &upper_title[..]
        } else {
            title
        };
        // a class's `\@seccntformat` (SPEC §5.8 "Redefinitions") replaces the number's
        // suffix and space at every level
        let (suffix, num_sep) = match &self.doc.settings.kernel.seccnt {
            Some((suf, sep)) => (suf.clone(), *sep),
            None => (
                style.num_suffix.clone(),
                if style.num_sep > 0 {
                    style.num_sep
                } else {
                    1000
                },
            ),
        };
        let num_text = number.map(|n| format!("{n}{suffix}"));
        let number = num_text.as_deref();
        let nobreak = self.ctx.last().is_some_and(|c| c.nobreak);
        // parskip.sty patches \@startsection and \@xsect: both skips less \parskip
        let parskip_adj = self.parskip_pkg();
        let spacing = fmt.as_ref().and_then(|f| f.spacing.clone());
        if !nobreak {
            self.addpenalty(-300);
            let before = match &spacing {
                Some((_, b, _)) => self.glue_of(&b.0),
                None => exg(style.before, style.natural_sp.map(|n| n.0)),
            };
            self.addvspace(add(before, neg(parskip_adj)));
        }
        // the anchor goes into the heading (as hyperref's), not before it: a whatsit
        // in the vertical list would make the glue after it a legal page break
        if style.run_in {
            self.anchor(anchor);
        }
        // marks for running heads: \sectionmark / \subsectionmark
        let ps = self.doc.settings.page_style.clone();
        let is_book = self.doc.class.has_chapters();
        let both_level = if is_book { 0 } else { 1 };
        // (`myheadings` keeps the marks the document set: its \sectionmark is empty)
        // (IEEEtran's headings never redefine the kernel's `\sectionmark`, `\@gobble`:
        // its running heads are the document's `\markboth`)
        let mut heading_mark: Option<Node> = None;
        let gobbled = self.doc.class.name == "IEEEtran";
        if matches!(ps.as_str(), "headings" | "fancy") && level <= both_level + 1 && !gobbled {
            let koma = self.doc.class.family.koma().is_some();
            let num = number
                .map(|n| {
                    if koma {
                        // KOMA-Script's \sectionmarkformat: `\thesection\autodot\enskip`
                        format!("{n}\u{2002}")
                    } else if self.doc.class.family == crate::tree::ClassFamily::Ams {
                        // `\sectionrunhead`: `#2. ` (the number already has its period)
                        format!("{}.\u{a0}", n.trim_end_matches('.'))
                    } else if is_book {
                        format!("{n}.\u{a0}")
                    } else {
                        format!("{n}\u{2003}")
                    }
                })
                .unwrap_or_default();
            let t = format!("{num}{mark}");
            // the standard classes and memoir uppercase their marks; KOMA-Script doesn't
            let t = if koma { t } else { t.to_uppercase() };
            if level == both_level {
                heading_mark = Some(Node::Mark {
                    left: Some(t),
                    right: String::new(),
                });
            } else if ps == "headings" || is_book {
                heading_mark = Some(Node::Mark {
                    left: None,
                    right: t,
                });
            }
        }
        // `\@sect` puts `\sectionmark` after the title's paragraph (before `\@xsect`'s
        // `\nobreak`): a mark before the title box would make the glue after it a legal
        // page break (a page ending with the heading's beforeskip)
        if style.run_in {
            if let Some(m) = heading_mark.take() {
                self.node(&m);
            }
        }
        self.push_state();
        self.font_decl(FontDecl::Normal);
        self.font_decl(FontDecl::Size(style.size));
        if style.bold {
            self.font_decl(FontDecl::Series(Series::Bold));
        }
        if style.small_caps {
            self.font_decl(FontDecl::Shape(crate::tree::Shape::SmallCaps));
        }
        if style.italic {
            self.font_decl(FontDecl::Shape(crate::tree::Shape::Italic));
        }
        if style.sans {
            self.font_decl(FontDecl::Family(crate::tree::Family::Sans));
        }
        if let Some(f) = &fmt {
            if f.reset {
                self.font_decl(FontDecl::Normal);
            }
            self.nodes(&f.format);
        }
        let head_color = style
            .color
            .as_deref()
            .and_then(|n| self.doc.settings.colors.eval(n).ok());
        if let Some(c) = head_color.filter(|_| !style.run_in) {
            self.color_decl(&crate::tree::ColorDecl::Text(c));
        }
        if style.centered && !style.run_in {
            self.node(&Node::Par(ParDecl::Centering));
        }
        if style.run_in {
            // run-in heading: the title starts the next paragraph
            let mut items: Vec<HItem> = Vec::new();
            self.ctx.push(super::Ctx::new(
                super::CtxKind::HBox,
                self.line_width(),
                Scaled::ZERO,
            ));
            self.ctx_last().par = Some(super::inline::Par::new(false));
            // the style's `\color` colours the run-in title, set in its own box here
            let colored = head_color.is_some();
            if let Some(c) = head_color {
                self.color_decl(&crate::tree::ColorDecl::Text(c));
            }
            // `\hskip #3`: the heading's indent (the paragraph's own indent box is
            // removed by `\everypar`)
            if style.indent != Scaled::ZERO {
                self.push_node(LNode::glue(Glue::fixed(style.indent)));
            }
            if let Some(n) = number {
                self.text(n);
                let q = self.em().xn_over_d(num_sep, 1000);
                self.push_node(LNode::glue(Glue::fixed(q)));
            }
            self.nodes(title);
            if self.doc.class.name == "IEEEtran" {
                // `\@IEEEsectpunct`: `:\ \,` (compsoc conferences `.\ `)
                let cc = ["compsoc", "conference"]
                    .iter()
                    .all(|k| self.doc.class.options.iter().any(|o| o == k));
                self.text(if cc { "." } else { ":" });
                let f = self.font();
                self.push_item(HItem::CtrlSpace(f));
                if !cc {
                    let thin = self.em().xn_over_d(1, 6);
                    self.push_node(LNode::kern(thin));
                }
            }
            if style.run_in_punct
                && !crate::tree::plain_text(title)
                    .trim_end()
                    .ends_with(['.', '?', '!', ':'])
            {
                self.text(".");
            }
            let em = em_normal;
            if colored {
                // the title's colour ends in its box
                self.end_group_colors(1);
                let st = self.st_mut();
                st.color.pushes = st.color.pushes.saturating_sub(1);
            }
            if let Some(c) = self.ctx.pop() {
                if let Some(p) = c.par {
                    items = p.items;
                }
            }
            // `\@xsect`'s `\unskip`: a space at the end of a starred title goes (an
            // unstarred one ends with its mark and contents-line whatsits)
            while star && matches!(items.last(), Some(HItem::Space(_))) {
                items.pop();
            }
            let space = em.xn_over_d(style.run_in_space.unwrap_or(1000), 1000);
            items.push(HItem::Node(LNode::glue(Glue::fixed(space))));
            self.pop_state();
            if let Some(c) = self.ctx.last_mut() {
                c.runin = Some(items);
                c.no_indent_next = true;
                c.nobreak = true;
                // `\@xsect` runs `\@afterheading` for a run-in title too: the
                // paragraph it starts gets `\clubpenalty` 10000
                c.club_next = true;
            }
            return;
        }
        // \@hangfrom{\hskip indent \@svsec}{\interlinepenalty\@M title\@@par}
        let mut numbox_w = Scaled::ZERO;
        let mut numbox = None;
        let shape = fmt.as_ref().map_or("", |f| f.shape.as_str()).to_string();
        let number = if fmt.as_ref().is_some_and(|f| f.reset && !f.label) {
            None
        } else {
            number
        };
        let margin = fmt.as_ref().and_then(|f| {
            f.margin_number.clone().or_else(|| {
                (f.shape == "leftmargin").then(|| {
                    f.sep
                        .clone()
                        .unwrap_or_else(|| crate::tree::LengthExpr("1em".into()))
                })
            })
        });
        if let Some(n) = number {
            let q = match fmt.as_ref().and_then(|f| f.sep.as_ref()) {
                Some(sep) if margin.is_none() => self.glue_of(&sep.0).width,
                _ => self.em().xn_over_d(num_sep, 1000),
            };
            self.push_state();
            if let Some(f) = &fmt {
                self.nodes(&f.number_format);
            }
            let mut b = self.hlist_of(&[Node::Text(n.to_string())]);
            self.pop_state();
            if let Some(m) = &margin {
                // the number in a zero-width box ending `m` before the title
                let sep = self.glue_of(&m.0).width;
                let w = hbox_nat(b.clone()).width;
                b.insert(0, LNode::kern(Scaled(-(w.0 + sep.0))));
                b.push(LNode::kern(sep));
                let mut bx = hbox_nat(b);
                bx.width = Scaled::ZERO;
                numbox = Some(bx);
            } else {
                b.push(LNode::glue(Glue::fixed(q)));
                // the box starts with `\hskip #3` (a glue even at 0pt), so the number
                // does not protrude (microtype, SPEC §6.2)
                b.insert(0, LNode::glue(Glue::ZERO));
                let bx = hbox_nat(b);
                if shape != "block" && shape != "display" {
                    numbox_w = bx.width;
                }
                numbox = Some(bx);
            }
        }
        if let Some(c) = self.ctx.last_mut() {
            c.no_indent_next = true;
        }
        self.ensure_par();
        self.anchor(anchor);
        if let Some((left, _, _)) = &spacing {
            let l = self.glue_of(&left.0).width;
            if l != Scaled::ZERO {
                self.push_node(LNode::kern(l));
            }
        }
        if let Some(b) = numbox {
            self.push_node(b.into_hlist());
            if shape == "display" {
                // the number on a line of its own, `sep` above the title
                self.par_override = Some(ParOverride {
                    inter_line: 10_000,
                    raggedright: style.raggedright,
                    hang: None,
                });
                self.par_end();
                self.vpush(LNode::Penalty(10_000));
                if let Some(sep) = fmt.as_ref().and_then(|f| f.sep.clone()) {
                    let g = self.glue_of(&sep.0);
                    self.vskip(g);
                }
                if let Some(c) = self.ctx.last_mut() {
                    c.no_indent_next = true;
                }
                self.ensure_par();
            }
        }
        if let Some(f) = &fmt {
            self.nodes(&f.before);
        }
        if fmt.as_ref().is_some_and(|f| f.upper) {
            self.nodes(&crate::tree::uppercase_nodes(title));
        } else {
            self.nodes(title);
        }
        if let Some(f) = &fmt {
            self.nodes(&f.after);
        }
        self.par_override = Some(ParOverride {
            inter_line: 10_000,
            raggedright: style.raggedright,
            hang: Some(numbox_w),
        });
        self.par_end();
        self.pop_state();
        if let Some(m) = heading_mark {
            self.node(&m);
        }
        // \nobreak \vskip afterskip \@afterheading
        self.vpush(LNode::Penalty(10_000));
        let after = match &spacing {
            Some((_, _, a)) => self.glue_of(&a.0),
            None => exg(style.after, style.natural_sp.map(|n| n.1)),
        };
        self.vskip(add(after, neg(parskip_adj)));
        if let Some(c) = self.ctx.last_mut() {
            c.nobreak = true;
            c.no_indent_next = !style.indent_after;
            c.club_next = true;
        }
    }

    pub(crate) fn ctx_last(&mut self) -> &mut super::Ctx {
        let n = self.ctx.len() - 1;
        &mut self.ctx[n]
    }

    #[allow(clippy::too_many_arguments)]
    fn chapter_head(
        &mut self,
        level: i32,
        number: Option<&str>,
        title: &[Node],
        mark: &str,
        anchor: &str,
        appendix: bool,
        heading: bool,
    ) {
        self.par_end();
        // a document's \part and \chapter in two columns (SPEC §6.3 item 5): \part is
        // set in one column (`\onecolumn` .. `\twocolumn`), the chapter head is the
        // full-width box above both columns (`\@topnewpage[\@makechapterhead]`, no
        // \@afterheading)
        let two = heading
            && self.cols == 2
            && self.is_main()
            && matches!(
                self.doc.class.family,
                crate::tree::ClassFamily::Standard | crate::tree::ClassFamily::Koma(_)
            );
        if two && level == -1 {
            self.columns(1, &[]);
            self.chapter_head(level, number, title, mark, anchor, appendix, true);
            self.columns(2, &[]);
            return;
        }
        let double = self.doc.class.openright && !self.clear_single;
        self.clear_single = false;
        if self.is_main() && !self.clear_off() {
            self.clear_page(double && self.doc.class.twoside);
        }
        self.page_marker(PageMarker::PageStyle {
            style: "plain".into(),
            this_page: true,
        });
        self.page_marker(PageMarker::NoTopFloats);
        self.anchor(anchor);
        if level == -1 {
            // \part: \null\vfil, centred "Part I" \\ title, \vfil\newpage; \null is an
            // empty \hbox (\topskip above it, interline glue below), not a rule
            let bs = self.baselineskip();
            self.append_box(hbox_nat(Vec::new()), bs);
            self.vskip(Glue::fil());
            self.push_state();
            self.node(&Node::Par(ParDecl::Centering));
            self.font_decl(FontDecl::Normal);
            if let Some(n) = number {
                self.font_decl(FontDecl::Size(Size::Huge1));
                self.font_decl(FontDecl::Series(Series::Bold));
                self.noindent();
                self.text_with_spaces(&format!("Part {n}"));
                self.par_end();
                self.vskip(Glue::fixed(Scaled::pt(20)));
            }
            self.font_decl(FontDecl::Size(Size::Huge2));
            self.font_decl(FontDecl::Series(Series::Bold));
            self.noindent();
            self.nodes(title);
            self.par_end();
            self.pop_state();
            // \@endpart: \vfil\newpage (whose \vskip-\prevdepth comes before its \vfil)
            self.vskip(Glue::fil());
            self.newpage_depth_skip();
            self.vskip(Glue::fil());
            self.vpush(LNode::Penalty(-10_000));
            if self.doc.class.twoside && self.doc.class.openright {
                // \@endpart: in a two-sided openright document (book's default) the back
                // of the part page is empty
                self.vitem(VItem::Clear(2));
            }
            let _ = mark;
            return;
        }
        self.chapter_marks(number, mark, appendix);
        if two {
            let tw = self.geom.text_width;
            let b = self.top_matter(tw, |e| e.chapter_title(number, title, appendix));
            self.vitem(VItem::Columns(2, Some(b)));
            // the first paragraph is indented (pdflatex: the `\@afterheading` after
            // `\@topnewpage` does not take), and `\newpage` ended a pending heading's
            // `\if@nobreak` state
            if let Some(c) = self.ctx.last_mut() {
                c.no_indent_next = false;
                c.nobreak = false;
            }
            return;
        }
        self.chapter_title(number, title, appendix);
    }

    /// The marks of `\chapter` (`\chaptermark`, `\@mkboth` of a starred head).
    fn chapter_marks(&mut self, number: Option<&str>, mark: &str, appendix: bool) {
        let ps = self.doc.settings.page_style.clone();
        if let Some(k) = self.doc.class.family.koma() {
            if !k.chapter_prefix {
                if matches!(ps.as_str(), "headings" | "fancy" | "scrheadings") {
                    let num = number.map(|n| format!("{n}\u{2002}")).unwrap_or_default();
                    self.node(&Node::Mark {
                        left: Some(format!("{num}{mark}")),
                        right: String::new(),
                    });
                }
                return;
            }
        }
        if matches!(ps.as_str(), "headings" | "fancy") {
            let ams = self.doc.class.family == crate::tree::ClassFamily::Ams;
            let num = number.map(|n| {
                if ams {
                    // amsbook's `\chaptermark`: `\chapterrunhead{}{n}`, no name
                    return format!("{}.\u{a0}", n.trim_end_matches('.'));
                }
                let name = if appendix { "Appendix" } else { "Chapter" };
                format!("{name} {n}.\u{a0}").to_uppercase()
            });
            let t = format!("{}{}", num.unwrap_or_default(), mark.to_uppercase());
            self.node(&Node::Mark {
                left: Some(t),
                right: String::new(),
            });
        }
    }

    /// `\@makechapterhead` / `\@makeschapterhead`: the head itself, from the space above
    /// to the space below (no page break, marks or anchor).
    fn chapter_title(&mut self, number: Option<&str>, title: &[Node], appendix: bool) {
        if let Some(k) = self.doc.class.family.koma().copied() {
            if !k.chapter_prefix {
                self.koma_chapter_head(number, title, &k);
                return;
            }
        }
        if self.doc.class.family == crate::tree::ClassFamily::Tufte {
            self.tufte_chapter_title(title);
            return;
        }
        if self.doc.class.family == crate::tree::ClassFamily::Ams {
            self.ams_chapter_title(number, title, appendix);
            return;
        }
        if let Some(t) = self
            .doc
            .settings
            .titlesec_chapter
            .clone()
            .filter(|t| !t.sep.is_empty())
        {
            self.titlesec_chapter_title(&t, number, title, appendix);
            return;
        }
        // \vspace*{50\p@}
        self.vspace_star(Glue::fixed(Scaled::pt(50)));
        self.push_state();
        self.font_decl(FontDecl::Normal);
        self.st_mut().lengths.insert("parindent".into(), Glue::ZERO);
        self.st_mut().align = ParDecl::RaggedRight;
        if let Some(n) = number {
            self.font_decl(FontDecl::Size(Size::Huge1));
            self.font_decl(FontDecl::Series(Series::Bold));
            self.noindent();
            let name = if appendix { "Appendix" } else { "Chapter" };
            self.text(name);
            self.space();
            self.text(n);
            self.par_end();
            self.vpush(LNode::Penalty(10_000));
            self.vskip(Glue::fixed(Scaled::pt(20)));
        }
        self.font_decl(FontDecl::Size(Size::Huge2));
        self.font_decl(FontDecl::Series(Series::Bold));
        self.noindent();
        self.nodes(title);
        self.par_override = Some(ParOverride {
            inter_line: 10_000,
            raggedright: true,
            hang: None,
        });
        self.par_end();
        self.pop_state();
        self.vpush(LNode::Penalty(10_000));
        self.vskip(Glue::fixed(Scaled::pt(40)));
        if let Some(c) = self.ctx.last_mut() {
            c.nobreak = true;
            c.no_indent_next = true;
            c.club_next = true;
        }
    }

    /// titlesec's `display` chapter head (SPEC §5.8): `\vspace*{before}` (50pt), in
    /// `format`: the label (`\chaptertitlename\ \thechapter`) as a paragraph,
    /// `\nobreak\vspace{sep}`, then the title in `format` and the `before` code, ragged
    /// right; `after` (40pt) below. A starred chapter has no label and no `sep`.
    fn titlesec_chapter_title(
        &mut self,
        t: &crate::tree::TitlesecChapter,
        number: Option<&str>,
        title: &[Node],
        appendix: bool,
    ) {
        let (before, after) = match &t.spacing {
            Some((b, a)) => (self.glue_of(&b.0), self.glue_of(&a.0)),
            None => (Glue::fixed(Scaled::pt(50)), Glue::fixed(Scaled::pt(40))),
        };
        self.vspace_star(before);
        self.push_state();
        self.font_decl(FontDecl::Normal);
        self.st_mut().lengths.insert("parindent".into(), Glue::ZERO);
        self.st_mut().align = ParDecl::RaggedRight;
        self.nodes(&t.format);
        if let Some(n) = number {
            self.noindent();
            if t.label_name {
                self.text(if appendix { "Appendix" } else { "Chapter" });
                self.space();
            }
            self.text(n);
            self.titlesec_strut();
            self.par_end();
            self.vpush(LNode::Penalty(10_000));
            let sep = self.glue_of(&t.sep);
            self.vskip(sep);
        }
        self.nodes(&t.title);
        self.noindent();
        self.nodes(title);
        // `\kern\z@\ttl@strut\@@par`
        self.titlesec_strut();
        self.par_override = Some(ParOverride {
            inter_line: 10_000,
            raggedright: true,
            hang: None,
        });
        self.par_end();
        self.pop_state();
        self.vpush(LNode::Penalty(10_000));
        self.vskip(after);
        if let Some(c) = self.ctx.last_mut() {
            c.nobreak = true;
            c.no_indent_next = true;
            c.club_next = true;
        }
    }

    /// titlesec's `\ttl@strut` (`\strut`: .7 and .3 of the font's `\baselineskip`) at
    /// the end of a heading's line.
    fn titlesec_strut(&mut self) {
        let bs = self.baselineskip().width;
        self.push_node(LNode::Rule(Rule {
            width: Some(Scaled::ZERO),
            height: Some(bs.xn_over_d(7, 10)),
            depth: Some(bs.xn_over_d(3, 10)),
        }));
    }

    /// amsbook's `\@makechapterhead` (SPEC §5.7): `\global\topskip 7.5pc`, the title
    /// centred in `\fontsize{\@xivpt}{18}\bfseries`, "CHAPTER n" (`\normalsize
    /// \mdseries`, `\uppercase\chaptername\enspace\thechapter`) centred 3pc above the
    /// title's baseline, then `\vskip(34pt − \normalbaselineskip)`. The chapter starts a
    /// page, so the 7.5pc top skip is a `\vspace*` under the page's own `\topskip`.
    fn ams_chapter_title(&mut self, number: Option<&str>, title: &[Node], appendix: bool) {
        let top = self
            .register("topskip")
            .map_or(Scaled::pt(i32::from(self.doc.class.size)), |x| x.width);
        let nbs = class::size_table(self.doc.class.size)[Size::Normal.index()].1;
        let head = Scaled::pt(90);
        let three_pc = Scaled::pt(36);
        let title_bs = Scaled::pt(18);
        // `\normalbaselineskip` of the size in effect (every size command sets it):
        // 12pt in the text, 10pt under a `\footnotesize` contents
        let cur_bs = self.baselineskip().width;
        self.push_state();
        self.font_decl(FontDecl::Normal);
        self.st_mut().lengths.insert("parindent".into(), Glue::ZERO);
        self.st_mut().align = ParDecl::Centering;
        if let Some(n) = number {
            // the empty box at `\topskip`, then the "CHAPTER n" line (baseline 3pc above
            // the title's) and the title (baseline at 7.5pc)
            self.vspace_star(Glue::fixed(head - three_pc - top - nbs));
            self.noindent();
            let name = if appendix { "APPENDIX" } else { "CHAPTER" };
            self.text(name);
            let en = self.em().div_int(2);
            self.push_node(LNode::kern(en));
            self.text(n);
            self.par_end();
            self.vpush(LNode::Penalty(10_000));
            self.vskip(Glue::fixed(three_pc - title_bs));
        } else if self.in_multicol > 0
            && self.ctx.last().is_some_and(|c| {
                !c.v.items
                    .iter()
                    .any(|i| matches!(i, VItem::N(LNode::HList(_) | LNode::VList(_))))
            })
        {
            // at the start of a `multicols` body (`\tableofcontents` in multicols): the
            // `\topskip` of 7.5pc applies to the columns multicol splits off
            self.multicol_topskip = Some(head);
        } else {
            self.vspace_star(Glue::fixed(head - top - title_bs));
        }
        self.font_decl(FontDecl::Exact {
            size: Scaled::from_decimal(14, "4").0,
            skip: title_bs.0,
        });
        self.font_decl(FontDecl::Series(Series::Bold));
        self.noindent();
        self.nodes(title);
        self.par_override = Some(ParOverride {
            inter_line: 10_000,
            raggedright: false,
            hang: None,
        });
        self.par_end();
        self.pop_state();
        self.vpush(LNode::Penalty(10_000));
        self.vskip(Glue::fixed(Scaled::pt(34) - cur_bs));
        if let Some(c) = self.ctx.last_mut() {
            c.nobreak = true;
            c.no_indent_next = true;
            c.club_next = true;
        }
    }

    /// The tufte classes' titlesec chapter head (SPEC §5.7, `packages/tufte.rs`): 50pt
    /// above (`\titlespacing*`), the unnumbered title in `\huge\itshape`, 40pt below.
    fn tufte_chapter_title(&mut self, title: &[Node]) {
        self.vspace_star(Glue::fixed(Scaled::pt(50)));
        self.push_state();
        self.font_decl(FontDecl::Normal);
        self.st_mut().lengths.insert("parindent".into(), Glue::ZERO);
        self.st_mut().align = ParDecl::RaggedRight;
        self.font_decl(FontDecl::Size(Size::Huge1));
        self.font_decl(FontDecl::Shape(crate::tree::Shape::Italic));
        self.noindent();
        self.nodes(title);
        self.par_override = Some(ParOverride {
            inter_line: 10_000,
            raggedright: true,
            hang: None,
        });
        self.par_end();
        self.pop_state();
        self.vpush(LNode::Penalty(10_000));
        self.vskip(Glue::fixed(Scaled::pt(40)));
        if let Some(c) = self.ctx.last_mut() {
            c.nobreak = true;
            c.no_indent_next = true;
            c.club_next = true;
        }
    }

    /// KOMA-Script's `\@makechapterhead` without `chapterprefix` (SPEC §5.7): the
    /// number (`\thechapter\autodot\enskip`) hanging before the title, one block in
    /// `\huge\sffamily\bfseries`, 2.3 `\baselineskip` above (3.3 less the `\vbox{}` KOMA
    /// pulls up by one), 1.725 below.
    fn koma_chapter_head(
        &mut self,
        number: Option<&str>,
        title: &[Node],
        k: &crate::tree::KomaLayout,
    ) {
        let bs = class::size_table(self.doc.class.size)[Size::Normal.index()].1;
        // \chapterheadstartvskip: a \vbox{} pulled up by a \baselineskip, then the
        // 3.3\baselineskip
        self.vspace_star(Glue::fixed(bs.xn_over_d(33, 10) - bs));
        self.push_state();
        self.font_decl(FontDecl::Normal);
        self.font_decl(FontDecl::Size(Size::Huge1));
        self.font_decl(FontDecl::Family(crate::tree::Family::Sans));
        self.font_decl(FontDecl::Series(Series::Bold));
        self.st_mut().lengths.insert("parindent".into(), Glue::ZERO);
        let mut numbox_w = Scaled::ZERO;
        let mut numbox = None;
        if let Some(n) = number {
            let dot = if k.enddot { "." } else { "" };
            let mut b = self.hlist_of(&[Node::Text(format!("{n}{dot}"))]);
            let en = self.em().div_int(2);
            b.push(LNode::glue(Glue::fixed(en)));
            let bx = hbox_nat(b);
            numbox_w = bx.width;
            numbox = Some(bx);
        }
        self.noindent();
        self.ensure_par();
        if let Some(b) = numbox {
            self.push_node(b.into_hlist());
        }
        self.nodes(title);
        self.par_override = Some(ParOverride {
            inter_line: 10_000,
            raggedright: true,
            hang: Some(numbox_w),
        });
        self.par_end();
        self.pop_state();
        self.vpush(LNode::Penalty(10_000));
        self.vskip(Glue::new(
            bs.xn_over_d(1725, 1000),
            bs.xn_over_d(115, 1000),
            bs.xn_over_d(192, 1000),
        ));
        if let Some(c) = self.ctx.last_mut() {
            c.nobreak = true;
            c.no_indent_next = true;
            c.club_next = true;
        }
    }

    // ------------------------------------------------------------ lists

    /// `\if@noskipsec \leavevmode \fi` (`\newpage`, `\end{document}`): a run-in
    /// heading still waiting for its text becomes a line of its own.
    pub(crate) fn flush_runin(&mut self) {
        if self.cur_par().is_none() && self.ctx.last().is_some_and(|c| c.runin.is_some()) {
            self.ensure_par();
        }
    }

    /// `\newpage`'s `\if@nobreak \@nobreakfalse \everypar{}\fi`: after a heading with
    /// no text yet, the next paragraph is indented again.
    fn newpage_ends_nobreak(&mut self) {
        if let Some(c) = self.ctx.last_mut() {
            if c.nobreak {
                c.nobreak = false;
                c.no_indent_next = false;
            }
        }
    }

    /// LaTeX's `\list` + `\@trivlist` begin: returns the `\@topsepadd` for the end.
    fn trivlist_begin(&mut self, topsep: Glue, partopsep: Glue) -> Glue {
        // `\if@noskipsec \leavevmode \fi`: a run-in heading still waiting for its text
        // becomes a line of its own (the list starts in horizontal mode)
        if self.cur_par().is_none() && self.ctx.last().is_some_and(|c| c.runin.is_some()) {
            self.ensure_par();
        }
        let in_v = self.in_vertical();
        let mut tsadd = topsep;
        if in_v {
            tsadd = add(tsadd, partopsep);
        } else {
            self.par_end();
        }
        tsadd
    }

    /// The first `\item` of a trivlist (theorem, `center`, `quote`, verbatim):
    /// `\addpenalty\@beginparpenalty \addvspace{skip}`, or right after a heading
    /// (`\if@nobreak`) `\@nbitem`, which adds `\@outerparskip − \parskip` and so leaves
    /// the heading's after-skip alone (the trivlist's own `\parskip` adjustment follows).
    fn trivlist_top(&mut self, skip: Glue) {
        if self.ctx.last().is_some_and(|c| c.nobreak) {
            return;
        }
        self.addpenalty(self.list_penalty("#beginparpenalty"));
        self.addvspace(skip);
    }

    /// `\endtrivlist`'s `\parskip` correction, before the state of the list is left:
    /// when the list ends with a positive skip (a nested list's, a display's), that skip
    /// becomes `\lastskip + \parskip − \@outerparskip` (the list's `\parsep` against the
    /// `\parskip` outside it), so its stretch and shrink can differ from the larger of
    /// the two skips that `\addvspace` keeps (SPEC §5.8).
    fn endtrivlist_parskip(&mut self, inner: Glue, outer: Glue) {
        if inner == outer {
            return;
        }
        let c = self.ctx();
        let Some(k) = super::last_non_anchor(&c.v.items) else {
            return;
        };
        if let Some(VItem::N(LNode::Glue(last))) = c.v.items.get_mut(k) {
            if last.spec.width > Scaled::ZERO {
                last.spec = add(add(last.spec, inner), neg(outer));
            }
        }
    }

    /// `\@beginparpenalty`, `\@endparpenalty` or `\@itempenalty` (`#beginparpenalty`,
    /// ..): the kernel's `\@lowpenalty` (`-51`), a class's own (`IEEEtran`: 0).
    fn list_penalty(&self, name: &str) -> i32 {
        self.st().lengths.get(name).map_or(-51, |g| g.width.0)
    }

    fn trivlist_end(&mut self, tsadd: Glue) {
        self.par_end();
        self.addpenalty(self.list_penalty("#endparpenalty"));
        self.addvspace(tsadd);
        if let Some(c) = self.ctx.last_mut() {
            c.endpe = true;
        }
    }

    #[allow(clippy::too_many_lines)]
    fn list(&mut self, kind: ListKind, depth: (u8, u8), items: &[Item], opts: &ListOpts) {
        if opts.inline {
            // enumerate*: labels and items inline
            for (i, it) in items.iter().enumerate() {
                if i > 0 {
                    self.space();
                }
                self.group(&it.label);
                let f = self.font();
                self.push_item(HItem::Space(f));
                self.group(&it.body);
            }
            return;
        }
        let total_depth = depth.1;
        let lp = self.list_params_of_list(total_depth);
        let em = {
            self.push_state();
            self.font_decl(FontDecl::Size(Size::Normal));
            let e = self.em();
            self.pop_state();
            e
        };
        let mut topsep = lp.top_sep;
        let mut parsep = lp.par_sep;
        let mut itemsep = lp.item_sep;
        let mut partopsep = lp.par_top_sep;
        if opts.no_item_sep {
            parsep = Glue::ZERO;
            itemsep = Glue::ZERO;
        }
        if opts.no_sep {
            topsep = Glue::ZERO;
            partopsep = Glue::ZERO;
        }
        if let Some(s) = &opts.item_sep {
            itemsep = self.glue_of(s);
        }
        if let Some(s) = &opts.top_sep {
            topsep = self.glue_of(s);
        }
        // IEEEtran's own itemize/enumerate/description (its "IED lists")
        let ied = self.doc.class.name == "IEEEtran" && *opts == ListOpts::default();
        let ied_compsoc = ied && self.doc.class.options.iter().any(|o| o == "compsoc");
        if ied {
            // \IEEEiedtopsep; \partopsep, \parsep, \itemsep 0ex
            topsep = if ied_compsoc {
                Glue::new(Scaled::pt(6), Scaled::pt(3), Scaled::pt(3))
            } else {
                Glue::new(Scaled::pt(2), Scaled::pt(1), Scaled::pt(1))
            };
            partopsep = Glue::ZERO;
            parsep = Glue::ZERO;
            itemsep = Glue::ZERO;
        }
        let labelsep = match &opts.label_sep {
            Some(s) => self.dimen_of(s),
            // \IEEEiednormlabelsep: 0.6em (compsoc 1.2em)
            None if ied => em.xn_over_d(if ied_compsoc { 12 } else { 6 }, 10),
            // `\labelsep`: the class's or the document's value, else the kernel's .5em
            None => self.register("labelsep").map_or(em.div_int(2), |g| g.width),
        };
        let mut leftmargin = self
            .list_left_margin(total_depth)
            .unwrap_or_else(|| em.xn_over_d(lp.left_margin_em, 1000));
        // label boxes (typeset first, for leftmargin=*)
        let mut label_font: Vec<Node> = Vec::new();
        if kind == ListKind::Description && ied {
            // \@IEEEiedmakelabel: `\normalfont #1`
            label_font.push(Node::Font(FontDecl::Normal));
        } else if kind == ListKind::Description {
            label_font.push(Node::Font(FontDecl::Normal));
            if opts.label_font.is_empty() {
                label_font.push(Node::Font(FontDecl::Series(Series::Bold)));
            } else {
                for d in &opts.label_font {
                    label_font.push(Node::Font(*d));
                }
            }
        }
        // revtex's `\descriptionlabel`: `\bfseries #1\unskip:`
        let colon = kind == ListKind::Description && self.doc.class.name == "revtex4-2";
        let labels: Vec<folio_layout::BoxNode> = items
            .iter()
            .map(|it| {
                let mut v = label_font.clone();
                v.extend(it.label.iter().cloned());
                if colon {
                    while matches!(v.last(), Some(Node::Space)) {
                        v.pop();
                    }
                    v.push(Node::Text(":".into()));
                }
                self.hbox_of(&v)
            })
            .collect();
        let mut labelwidth = leftmargin - labelsep;
        if ied {
            // \settowidth{\labelwidth}{..}: the level's bullet, `9)`, `Hello`; then
            // \IEEEcalcleftmargin{\IEEElabelindent}: \parindent times the level's
            // \IEEElabelindentfactor (1, .75, then 0) + \labelwidth + \labelsep
            labelwidth = match kind {
                ListKind::Itemize => items
                    .iter()
                    .position(|it| !it.explicit)
                    .and_then(|i| labels.get(i))
                    .or(labels.first())
                    .map_or(Scaled::ZERO, |b| b.width),
                ListKind::Enumerate | ListKind::Description => {
                    let probe = if kind == ListKind::Enumerate {
                        "9)"
                    } else {
                        "Hello"
                    };
                    self.hbox_of(&[Node::Font(FontDecl::Normal), Node::Text(probe.into())])
                        .width
                }
            };
            // (\IEEEilabelindent.. are the class's `\parindent`, 1em, set at load)
            let indent = em;
            let factor = match total_depth {
                1 => 100,
                2 => 75,
                _ => 0,
            };
            leftmargin = indent.xn_over_d(factor, 100) + labelwidth + labelsep;
        }
        if let Some(lm) = &opts.left_margin {
            if lm.trim() == "*" {
                let widest = labels.iter().map(|b| b.width).max().unwrap_or(Scaled::ZERO);
                labelwidth = widest;
                leftmargin = widest + labelsep;
            } else if let Some(v) = Some(self.dimen_of(lm)) {
                leftmargin = v;
                // never negative: a `trivlist` (`\leftmargin\z@`) has `\labelwidth\z@`,
                // so an empty `\item[]` label takes no room
                labelwidth = (leftmargin - labelsep).max(Scaled::ZERO);
            }
        }
        let mut itemindent = Scaled::ZERO;
        if kind == ListKind::Description && !ied {
            labelwidth = Scaled::ZERO;
            itemindent = -leftmargin;
        }
        // `\if@inlabel`: the list starts an item whose label is still waiting (`\item
        // \begin{enumerate}`): `\@noparitem` puts that label on the first item's line
        // and `\@noparlist` adds no skip above or below the list (SPEC §5.3)
        let outer_label = if self.cur_par().is_none() {
            self.ctx.last_mut().and_then(|c| c.label.take())
        } else {
            None
        };
        let tsadd = self.trivlist_begin(topsep, partopsep);
        let outer_parskip = self.register("parskip").unwrap_or(Glue::ZERO);
        let first_topsep = add(tsadd, outer_parskip);
        self.push_state();
        self.st_mut().lengths.insert("parskip".into(), parsep);
        self.st_mut().lengths.insert("parindent".into(), Glue::ZERO);
        self.st_mut().align = ParDecl::Justified;
        let rightmargin = opts
            .right_margin
            .as_ref()
            .map_or(Scaled::ZERO, |r| self.dimen_of(r));
        let (old_w, old_l) = {
            let c = self.ctx_last();
            let r = (c.width, c.left);
            c.width -= leftmargin + rightmargin;
            c.left += leftmargin;
            c.list_depth += 1;
            r
        };
        // the extra margin of the item in progress (`Item::indent`)
        let mut extra = Scaled::ZERO;
        for (i, it) in items.iter().enumerate() {
            self.par_end();
            let indent = it
                .indent
                .as_ref()
                .map_or(Scaled::ZERO, |l| self.dimen_of(&l.0));
            {
                let c = self.ctx_last();
                c.left += indent - extra;
                c.width -= indent - extra;
            }
            extra = indent;
            let nobreak = self.ctx.last().is_some_and(|c| c.nobreak);
            if i == 0 && outer_label.is_some() {
                // \@donoparitem: `\vskip-\lastskip \vskip(\lastskip + \@outerparskip
                // - \parskip)`
                self.adjust_lastskip(add(outer_parskip, neg(parsep)));
            } else if i == 0 {
                if nobreak {
                    // \@nbitem: \addvspace{\@outerparskip - \parskip}
                    self.addvspace(add(outer_parskip, neg(parsep)));
                } else {
                    self.addpenalty(self.list_penalty("#beginparpenalty"));
                    if !opts.no_top {
                        self.addvspace(first_topsep);
                    }
                    self.addvspace(neg(parsep));
                }
            } else {
                self.addpenalty(self.list_penalty("#itempenalty"));
                self.addvspace(itemsep);
            }
            // \@labels: \hskip\itemindent \hskip-\labelwidth \hskip-\labelsep
            //           \hbox to\labelwidth{\hfil label} \hskip\labelsep
            let lb = labels[i].clone();
            let label_box = if ied {
                // \makebox[\labelwidth][l] (description) or [r]: a wider label sticks
                // out of its box
                let hss = LNode::glue(Glue {
                    stretch: Scaled::pt(1),
                    stretch_order: folio_layout::Order::Fil,
                    shrink: Scaled::pt(1),
                    shrink_order: folio_layout::Order::Fil,
                    ..Glue::ZERO
                });
                if kind == ListKind::Description {
                    hbox_to(vec![lb.into_hlist(), hss], labelwidth)
                } else {
                    hbox_to(vec![hss, lb.into_hlist()], labelwidth)
                }
            } else if kind == ListKind::Description {
                // \descriptionlabel: \hspace\labelsep label
                let mut l = vec![LNode::glue(Glue::fixed(labelsep))];
                l.push(lb.into_hlist());
                hbox_nat(l)
            } else if lb.width > labelwidth {
                lb
            } else {
                hbox_to(vec![LNode::glue(fil()), lb.into_hlist()], labelwidth)
            };
            let mut row = Vec::new();
            if i == 0 {
                if let Some(outer) = outer_label.clone() {
                    // `\hbox{\hskip-\leftmargin \unhbox\@labels \hskip\leftmargin}`
                    row.push(LNode::glue(Glue::fixed(-leftmargin)));
                    row.push(outer);
                    row.push(LNode::glue(Glue::fixed(leftmargin)));
                }
            }
            row.extend([
                LNode::glue(Glue::fixed(itemindent - extra)),
                LNode::glue(Glue::fixed(-labelwidth)),
                LNode::glue(Glue::fixed(-labelsep)),
                label_box.into_hlist(),
                LNode::glue(Glue::fixed(labelsep + extra)),
            ]);
            let lbox = hbox_nat(row);
            if let Some(c) = self.ctx.last_mut() {
                c.label = Some(lbox.into_hlist());
                c.nobreak = false;
                c.endpe = false;
            }
            if opts.next_line && kind == ListKind::Description {
                // style=nextline: the label is on its own line
                self.ensure_par();
                self.push_node(LNode::Penalty(10_000));
                self.push_node(LNode::glue(fil()));
                self.push_node(LNode::Penalty(-10_000));
            }
            let body_has_content = !it.body.is_empty();
            if !body_has_content {
                self.ensure_par();
            }
            self.nodes(&it.body);
            if self.ctx.last().is_some_and(|c| c.label.is_some()) {
                // an item without text still shows its label
                self.ensure_par();
            }
        }
        self.par_end();
        {
            let c = self.ctx_last();
            c.width = old_w;
            c.left = old_l;
            c.list_depth -= 1;
        }
        if outer_label.is_some() {
            // `\if@noparlist`: no `\parskip` correction and no `\@endparenv`
            self.pop_state();
            self.par_end();
            return;
        }
        self.endtrivlist_parskip(parsep, outer_parskip);
        self.pop_state();
        self.trivlist_end(tsadd);
    }

    /// `\@tempskipa\lastskip \vskip-\lastskip \advance\@tempskipa d \vskip\@tempskipa`:
    /// the last skip of the vertical list grows by `d` (a new skip `d` when the list does
    /// not end with one).
    fn adjust_lastskip(&mut self, d: Glue) {
        if d == Glue::ZERO {
            return;
        }
        let c = self.ctx();
        if c.mp_top {
            return;
        }
        let k = super::last_non_anchor(&c.v.items);
        if let Some(VItem::N(LNode::Glue(last))) = k.and_then(|k| c.v.items.get_mut(k)) {
            last.spec = add(last.spec, d);
            return;
        }
        c.v.items.push(VItem::N(LNode::glue(d)));
    }

    // ------------------------------------------------------------ environments

    pub(crate) fn env(&mut self, kind: EnvKind, body: &[Node]) {
        let depth = self.ctx.last().map_or(0, |c| c.list_depth) + 1;
        // quote/quotation/verse are `\list`s: `\@listi` (reset to the class's `\@listI`
        // by `\normalsize`) sets their skips; center/flush* are trivlists with the
        // current values
        let mut lp = if matches!(kind, EnvKind::Quote | EnvKind::Quotation | EnvKind::Verse) {
            self.list_params_of_list(depth)
        } else {
            self.list_params_at(depth)
        };
        let trivlist = matches!(
            kind,
            EnvKind::Center | EnvKind::FlushLeft | EnvKind::FlushRight
        );
        if trivlist && depth == 1 && self.doc.class.name == "IEEEtran" {
            // a trivlist outside lists takes the class's own `\topsep` (IEEEtran:
            // 0.5\baselineskip, `\partopsep` 0pt); only `\@listi` sets the lists' 2pt
            // (the class's `\baselineskip` when it set this: no `\linespread`)
            let b = class::sized(
                self.doc.class.size,
                Size::Normal,
                &self.doc.settings.size_overrides,
            )
            .1;
            lp.top_sep = Glue::fixed(b.div_int(2));
            lp.par_top_sep = Glue::ZERO;
        }
        let tsadd = self.trivlist_begin(lp.top_sep, lp.par_top_sep);
        let outer_parskip = self.register("parskip").unwrap_or(Glue::ZERO);
        // right after a heading the first `\item` is `\@nbitem`: `\@outerparskip −
        // \parskip` instead of the top skip and `\addvspace{-\parskip}`
        let nbitem = self.ctx.last().is_some_and(|c| c.nobreak);
        self.trivlist_top(add(tsadd, outer_parskip));
        self.push_state();
        let em = self.em();
        let (old_w, old_l) = {
            let c = self.ctx_last();
            (c.width, c.left)
        };
        match kind {
            EnvKind::Center => self.node(&Node::Par(ParDecl::Centering)),
            EnvKind::FlushLeft => self.node(&Node::Par(ParDecl::RaggedRight)),
            EnvKind::FlushRight => self.node(&Node::Par(ParDecl::RaggedLeft)),
            EnvKind::Quote | EnvKind::Quotation | EnvKind::Verse => {
                let lm = self
                    .list_left_margin(depth)
                    .unwrap_or_else(|| em.xn_over_d(lp.left_margin_em, 1000));
                // verse: `\itemindent -1.5em \listparindent\itemindent \rightmargin
                // \leftmargin \advance\leftmargin 1.5em` (a wrapped line hangs 1.5em)
                let hang = if kind == EnvKind::Verse {
                    em.xn_over_d(15, 10)
                } else {
                    Scaled::ZERO
                };
                let c = self.ctx_last();
                c.width -= lm.mul_int(2) + hang;
                c.left += lm + hang;
                c.list_depth += 1;
                // quotation: `\parsep\z@\@plus\p@`; quote and verse keep the level's
                let parsep = if kind == EnvKind::Quotation {
                    Glue::new(Scaled::ZERO, Scaled::pt(1), Scaled::ZERO)
                } else {
                    lp.par_sep
                };
                self.st_mut().lengths.insert("parskip".into(), parsep);
                if kind == EnvKind::Verse {
                    // `\let\\\@centercr`: `\\` ends the paragraph (each verse line
                    // is a paragraph, with its club and widow penalties)
                    self.st_mut()
                        .lengths
                        .insert("#centercr".into(), Glue::fixed(Scaled(1)));
                }
                if kind == EnvKind::Quotation {
                    self.st_mut()
                        .lengths
                        .insert("parindent".into(), Glue::fixed(em.xn_over_d(15, 10)));
                } else if kind == EnvKind::Verse {
                    self.st_mut()
                        .lengths
                        .insert("parindent".into(), Glue::fixed(-hang));
                } else {
                    self.st_mut().lengths.insert("parindent".into(), Glue::ZERO);
                }
                if nbitem {
                    self.addvspace(add(outer_parskip, neg(parsep)));
                } else {
                    self.addvspace(neg(parsep));
                }
            }
        }
        if matches!(
            kind,
            EnvKind::Center | EnvKind::FlushLeft | EnvKind::FlushRight
        ) {
            // \trivlist \item\relax: \parskip is the outer one minus itself (after a
            // heading `\@nbitem` adds `\@outerparskip − \parskip`, nothing)
            let ps = self.register("parskip").unwrap_or(Glue::ZERO);
            if !nbitem {
                self.addvspace(neg(ps));
            }
            if let Some(c) = self.ctx.last_mut() {
                c.no_indent_next = true;
            }
        }
        self.nodes(body);
        self.par_end();
        if matches!(kind, EnvKind::Quote | EnvKind::Quotation | EnvKind::Verse) {
            let c = self.ctx_last();
            c.width = old_w;
            c.left = old_l;
            c.list_depth -= 1;
            let inner = self.register("parskip").unwrap_or(Glue::ZERO);
            self.endtrivlist_parskip(inner, outer_parskip);
        }
        self.pop_state();
        self.trivlist_end(tsadd);
    }

    fn theorem(&mut self, t: &Theorem) {
        let depth = self.ctx.last().map_or(0, |c| c.list_depth) + 1;
        let lp = self.list_params_at(depth);
        let ams = self.doc.settings.packages.contains_key("amsthm")
            || matches!(self.doc.class.name.as_str(), "amsart" | "amsbook");
        // the kernel's \@begintheorem (no amsthm): `\trivlist \item[\hskip\labelsep
        // {\bfseries #1\ #2}]\itshape`, which starts in the current mode (no \partopsep
        // after text); amsthm's \@thm and proof begin with \par
        let kernel = !ams && t.style != "proof";
        let ieee = kernel && self.doc.class.name == "IEEEtran";
        let compsoc = ieee && self.doc.class.options.iter().any(|o| o == "compsoc");
        if !kernel {
            self.par_end();
        }
        let outer_parskip = self.register("parskip").unwrap_or(Glue::ZERO);
        // \trivlist: \@topsep = \topsep (+ \partopsep in vertical mode) + \parskip, and
        // \@topsepadd for the end without the \parskip; amsthm's \@thm then sets both to
        // \thm@preskip and \thm@postskip (`\topsep`), and its proof uses
        // `\topsep 6pt plus 6pt` (SPEC §5.8); IEEEtran's theorems set \topsep to 0pt
        // (compsoc: 0.2 of the normal \baselineskip plus 0.26 minus 0.05)
        let unity = if ieee {
            self.push_state();
            self.font_decl(FontDecl::Size(Size::Normal));
            let b = self.baselineskip().width;
            self.pop_state();
            b
        } else {
            Scaled::ZERO
        };
        let ieee_skip = |a: i32, b: i32, c: i32| {
            Glue::new(
                unity.xn_over_d(a, 100),
                unity.xn_over_d(b, 100),
                unity.xn_over_d(c, 100),
            )
        };
        let (pre, tsadd) = if ieee {
            let ts = if compsoc {
                ieee_skip(20, 26, 5)
            } else {
                Glue::ZERO
            };
            let tsadd = self.trivlist_begin(ts, lp.par_top_sep);
            (add(tsadd, outer_parskip), tsadd)
        } else if t.style == "proof" {
            let ts = Glue::new(Scaled::pt(6), Scaled::pt(6), Scaled::ZERO);
            let tsadd = self.trivlist_begin(ts, lp.par_top_sep);
            (add(tsadd, outer_parskip), tsadd)
        } else if let (true, Some(cs)) = (ams, &t.custom) {
            // `\newtheoremstyle`: its space above and below, empty for `\topsep`
            let _ = self.trivlist_begin(lp.top_sep, lp.par_top_sep);
            let skip = |s: &str, b: &mut Self| {
                if s.trim().is_empty() {
                    lp.top_sep
                } else {
                    b.glue_of(s)
                }
            };
            (skip(&cs.above, self), skip(&cs.below, self))
        } else if ams {
            let _ = self.trivlist_begin(lp.top_sep, lp.par_top_sep);
            // the remark style's \thm@preskip and \thm@postskip are 0.5\topsep
            let ts = if t.style == "remark" {
                let h = |x: Scaled| x.div_int(2);
                Glue::new(
                    h(lp.top_sep.width),
                    h(lp.top_sep.stretch),
                    h(lp.top_sep.shrink),
                )
            } else {
                lp.top_sep
            };
            (ts, ts)
        } else {
            let tsadd = self.trivlist_begin(lp.top_sep, lp.par_top_sep);
            (add(tsadd, outer_parskip), tsadd)
        };
        // right after a heading the first `\item` is `\@nbitem` (`\@outerparskip −
        // \parskip`, nothing for a trivlist), not `\addvspace{-\parskip}`
        let nbitem = self.ctx.last().is_some_and(|c| c.nobreak);
        self.trivlist_top(pre);
        // amsthm's proof is `\item[\hskip\labelsep\itshape Proof.]`: no indentation
        // (amsbook's own proof indents it)
        let proof_indent = t.style == "proof" && self.doc.class.name == "amsbook";
        if let Some(c) = self.ctx.last_mut() {
            c.no_indent_next = !proof_indent;
        }
        self.push_state();
        let ps = self.register("parskip").unwrap_or(Glue::ZERO);
        if !nbitem {
            self.addvspace(neg(ps));
        }
        self.ensure_par();
        if t.style == "proof" {
            // \proofname. in italics, indented by \parindent
            self.push_state();
            self.font_decl(FontDecl::Shape(Shape::Italic));
            self.text_with_spaces(&t.head);
            self.text(".");
            self.pop_state();
            if proof_indent {
                let f = self.font();
                self.push_item(HItem::Space(f));
                let em = self.em();
                self.push_node(LNode::glue(
                    Glue::fixed(em.div_int(2)).with_stretch(Scaled::ZERO),
                ));
            } else {
                // `\hskip\labelsep` after the label (.5em of the normal size)
                self.push_state();
                self.font_decl(FontDecl::Size(Size::Normal));
                let e = self.em();
                self.pop_state();
                self.push_node(LNode::glue(Glue::fixed(e.div_int(2))));
            }
        } else if ieee {
            // IEEEtran: `\item[]\textit{\indent #1\ #2:} ` (compsoc: `\textit{\bfseries
            // \noindent #1\ #2.} ` and \hangindent\parindent), the body upright
            self.push_state();
            self.font_decl(FontDecl::Shape(Shape::Italic));
            if compsoc {
                self.font_decl(FontDecl::Series(Series::Bold));
                let pi = self.register("parindent").unwrap_or(Glue::ZERO).width;
                self.par_override = Some(ParOverride {
                    inter_line: 0,
                    raggedright: false,
                    hang: Some(pi),
                });
            } else {
                let pi = self.register("parindent").unwrap_or(Glue::ZERO).width;
                self.push_node(LNode::empty_hbox(pi));
            }
            self.text_with_spaces(&t.head);
            if let Some(note) = &t.note {
                self.space();
                self.text("(");
                self.nodes(note);
                self.text(")");
            }
            self.text(if compsoc { "." } else { ":" });
            self.pop_state();
            self.space();
        } else if kernel {
            // `{\bfseries #1\ #2\ (#3)}` (elsarticle and llncs: with a period), then
            // \labelsep (.5em of the class's normal size)
            // the head is the `\item` label: a box, its spaces do not stretch
            let mut v = vec![
                Node::Font(FontDecl::Series(Series::Bold)),
                Node::Text(t.head.clone()),
            ];
            if let Some(note) = &t.note {
                v.push(Node::Space);
                v.push(Node::Text("(".into()));
                v.extend(note.iter().cloned());
                v.push(Node::Text(")".into()));
            }
            if matches!(self.doc.class.name.as_str(), "elsarticle" | "llncs") {
                v.push(Node::Text(".".into()));
            }
            let head = self.hbox_of(&v);
            self.push_node(head.into_hlist());
            let labelsep = {
                self.push_state();
                self.font_decl(FontDecl::Size(Size::Normal));
                let e = self.em();
                self.pop_state();
                e.div_int(2)
            };
            self.push_node(LNode::glue(Glue::fixed(labelsep)));
            self.font_decl(FontDecl::Shape(Shape::Italic));
        } else if let Some(cs) = &t.custom {
            // a `\newtheoremstyle` head: `\thm@indent`, the body font, then
            // `{\the\thm@headfont #1 #2 (#3)}\thm@headpunct \hskip\thm@headsep`
            for d in &cs.body_font {
                self.font_decl(*d);
            }
            if !cs.indent.trim().is_empty() {
                let w = self.dimen_of(&cs.indent);
                self.push_node(LNode::empty_hbox(w));
            }
            self.push_state();
            for d in &cs.head_font {
                self.font_decl(*d);
            }
            self.text_with_spaces(&t.head);
            if let Some(note) = &t.note {
                self.space();
                self.push_state();
                self.font_decl(FontDecl::Series(Series::Medium));
                self.font_decl(FontDecl::Shape(Shape::Upright));
                self.text("(");
                self.nodes(note);
                self.text(")");
                self.pop_state();
            }
            if !cs.punct.is_empty() {
                self.text(&cs.punct);
            }
            self.pop_state();
            let sep = cs.head_sep.trim();
            if sep == "\\newline" {
                self.line_break(None, false);
            } else if sep.is_empty() || sep == "\\space" || sep == "\\ " {
                // `\fontdimen2\font` of the body font: its interword space, fixed
                let f = self.font();
                let w = self.fonts.get(f).space();
                self.push_node(LNode::glue(Glue::fixed(w)));
            } else {
                let g = self.glue_of(sep);
                self.push_node(LNode::glue(g));
            }
        } else {
            // amsthm's head is `\unhbox\@labels`: its spaces stretch with the line
            self.push_state();
            match t.style.as_str() {
                "remark" => self.font_decl(FontDecl::Shape(Shape::Italic)),
                _ => self.font_decl(FontDecl::Series(Series::Bold)),
            }
            self.text_with_spaces(&t.head);
            if let Some(note) = &t.note {
                self.space();
                self.push_state();
                self.font_decl(FontDecl::Series(Series::Medium));
                self.text("(");
                self.nodes(note);
                self.text(")");
                self.pop_state();
            }
            self.text(".");
            self.pop_state();
            // \thm@headsep 5pt plus 1pt minus 1pt (the remark style: .5em)
            let sep = if t.style == "remark" {
                self.push_state();
                self.font_decl(FontDecl::Size(Size::Normal));
                let e = self.em();
                self.pop_state();
                Glue::fixed(e.div_int(2))
            } else {
                Glue::new(Scaled::pt(5), Scaled::pt(1), Scaled::pt(1))
            };
            self.push_node(LNode::glue(sep));
            if t.style == "plain" {
                self.font_decl(FontDecl::Shape(Shape::Italic));
            }
        }
        // a blank line right after `\begin{thm}` is a `\par` in vertical mode, before
        // the run-in head's paragraph starts (`\@inlabel`): the body still runs in
        // after the head (SPEC §5.8)
        let lead = t
            .body
            .iter()
            .take_while(|n| matches!(n, Node::Space | Node::ParBreak))
            .count();
        self.nodes(&t.body[lead..]);
        if t.style == "proof" {
            // \qed: \leavevmode\unskip\penalty9999 \hbox{}\nobreak\hfill\quad
            // \hbox{\qedsymbol} (\openbox): the last word and the symbol share a line
            // unless a break at the 9999 penalty is better
            self.ensure_par();
            if let Some(p) = self.cur_par() {
                if matches!(p.items.last(), Some(HItem::Space(_))) {
                    p.items.pop();
                }
            }
            self.push_node(LNode::Penalty(9999));
            self.push_node(hbox_nat(Vec::new()).into_hlist());
            self.push_node(LNode::Penalty(10_000));
            self.push_node(LNode::glue(Glue {
                stretch: Scaled::pt(1),
                stretch_order: Order::Fill,
                ..Glue::ZERO
            }));
            let em = self.em();
            self.push_node(LNode::glue(Glue::fixed(em)));
            // newtxmath and newpxmath make `\openbox` their `\textsquare`: glyph 131 of
            // U/ntxsym or U/npxsym at the current size
            let sym = match crate::math::math_setup(self.doc).map(|s| s.name) {
                Some(n) if n.starts_with("newpx") => Some("npxsym"),
                Some(n) if n.starts_with("newtx") => Some("ntxsym"),
                _ => None,
            };
            let size = self.size_sp();
            let sym_font = sym.and_then(|fam| self.nfss_font("U", fam, "m", "n", size));
            self.qed_symbol(sym_font, em);
        }
        self.par_end();
        self.pop_state();
        self.trivlist_end(tsadd);
        if !kernel {
            // amsthm's `\@endtheorem` and proof end with `\@endpefalse`: the next
            // paragraph is indented
            if let Some(c) = self.ctx.last_mut() {
                c.endpe = false;
            }
        }
        if compsoc {
            // compsoc's \@endtheorem: \endtrivlist \vskip 0.25\baselineskip plus ..
            self.vskip(ieee_skip(25, 26, 5));
        }
    }

    /// amsthm's `\qedsymbol`: the glyph `sym` (newtxmath/newpxmath's `\openbox`) or
    /// `\openbox`, `\hbox to.77778em{\hfil\vrule\vbox to.675em{\hrule width.6em\vfil
    /// \hrule}\vrule\hfil}`.
    fn qed_symbol(&mut self, sym: Option<folio_layout::FontId>, em: Scaled) {
        if let Some(f) = sym {
            self.push_item(HItem::Char(f, 131));
            return;
        }
        {
            let side = em.xn_over_d(6, 10);
            let ht = em.xn_over_d(675, 1000);
            let r = class::pt("0.4");
            let inner = vbox_nat(vec![
                LNode::Rule(Rule {
                    width: Some(side),
                    height: Some(r),
                    depth: Some(Scaled::ZERO),
                }),
                LNode::glue(Glue::fixed(ht - r.mul_int(2))),
                LNode::Rule(Rule {
                    width: Some(side),
                    height: Some(r),
                    depth: Some(Scaled::ZERO),
                }),
            ]);
            let b = hbox_to(
                vec![
                    LNode::glue(fil()),
                    LNode::Rule(Rule {
                        width: Some(r),
                        height: None,
                        depth: None,
                    }),
                    inner.into_vlist(),
                    LNode::Rule(Rule {
                        width: Some(r),
                        height: None,
                        depth: None,
                    }),
                    LNode::glue(fil()),
                ],
                em.xn_over_d(77778, 100_000),
            );
            self.push_node(b.into_hlist());
        }
    }

    // ------------------------------------------------------------ title, abstract

    fn title(&mut self, t: &TitleData) {
        self.par_end();
        if self.class_title(t) {
            return;
        }
        if self.cols == 2 && !self.doc.class.titlepage && self.is_main() {
            // \maketitle in two columns: \twocolumn[\@maketitle] (SPEC §6.3 item 5)
            let tw = self.geom.text_width;
            let b = self.top_matter(tw, |e| e.title_block(t, true));
            self.vitem(VItem::Columns(2, Some(b)));
            return;
        }
        self.title_block(t, false);
    }

    /// `\@maketitle` (`top`: inside `\@topnewpage`, where `\@topnum` is not reset).
    fn title_block(&mut self, t: &TitleData, top: bool) {
        let titlepage = self.doc.class.titlepage;
        self.push_state();
        if titlepage {
            if self.is_main() {
                self.vitem(VItem::Clear(0));
            }
            self.page_marker(PageMarker::PageStyle {
                style: "empty".into(),
                this_page: true,
            });
            self.page_marker(PageMarker::SetPage(1));
            self.vpush(LNode::empty_hbox(Scaled::ZERO).hbox_as_null());
            self.vskip(Glue::fil());
            self.vskip(Glue::fixed(Scaled::pt(60)));
        } else {
            if !top {
                self.page_marker(PageMarker::NoTopFloats);
            }
            // \null \vskip 2em
            self.append_box(folio_layout::BoxNode::default(), Glue::ZERO);
            let em = {
                self.push_state();
                self.font_decl(FontDecl::Size(Size::Normal));
                let e = self.em();
                self.pop_state();
                e
            };
            self.vskip(Glue::fixed(em.mul_int(2)));
        }
        self.node(&Node::Par(ParDecl::Centering));
        if let Some(c) = self.ctx.last_mut() {
            c.no_indent_next = true;
        }
        let lp = class::list_params(self.doc.class.size, 1);
        let ps = self.register("parskip").unwrap_or(Glue::ZERO);
        // center environment
        if !titlepage {
            self.addvspace(add(lp.top_sep, ps));
            self.addvspace(neg(ps));
        }
        self.push_state();
        self.font_decl(FontDecl::Size(Size::Large3));
        if let Some(tt) = &t.title {
            self.noindent();
            self.nodes(tt);
        }
        self.par_end();
        self.pop_state();
        let em_n = {
            self.push_state();
            self.font_decl(FontDecl::Size(Size::Normal));
            let e = self.em();
            self.pop_state();
            e
        };
        self.vskip(Glue::fixed(if titlepage {
            em_n.mul_int(3)
        } else {
            em_n.xn_over_d(15, 10)
        }));
        self.push_state();
        self.font_decl(FontDecl::Size(Size::Large1));
        // authors: tabular[t]{c} boxes side by side; a \thanks note leaves the box (the
        // mark stays, the text goes to the foot of the page, as \@maketitle's
        // \footnotemark/\footnotetext)
        self.noindent();
        let mut notes = Vec::new();
        for (i, a) in t.authors.iter().enumerate() {
            if i > 0 {
                let em = self.em();
                self.push_node(LNode::glue(Glue::new(em, Scaled::ZERO, Scaled::ZERO)));
            }
            let a: Vec<Node> = a
                .iter()
                .map(|n| match n {
                    Node::Footnote { mark, body, .. } => {
                        notes.push((mark.clone(), body.clone()));
                        Node::FootnoteMark(mark.clone())
                    }
                    other => other.clone(),
                })
                .collect();
            let b = self.tabular_c(&a);
            let tab = self
                .register("tabcolsep")
                .map_or(Scaled::pt(6), |g| g.width);
            let row = hbox_nat(vec![LNode::kern(tab), b, LNode::kern(tab)]);
            self.push_node(row.into_hlist());
        }
        for (mark, body) in &notes {
            self.footnotes += 1;
            self.footnote_insert(mark, body, false, None);
        }
        self.par_end();
        self.pop_state();
        self.vskip(Glue::fixed(if titlepage {
            em_n.xn_over_d(15, 10)
        } else {
            em_n
        }));
        self.push_state();
        self.font_decl(FontDecl::Size(Size::Large1));
        self.noindent();
        if let Some(d) = &t.date {
            self.nodes(d);
        } else {
            let s = crate::build::today(&self.st().lang_name.clone(), self.doc.settings.today);
            self.text_with_spaces(&s);
        }
        self.par_end();
        self.pop_state();
        if titlepage {
            self.vskip(Glue::fil());
            self.vpush(LNode::Penalty(-10_000));
            if !self.doc.class.twoside {
                self.page_marker(PageMarker::SetPage(1));
            }
        } else {
            // end of center (`\@topsepadd`: it began in vertical mode, so with
            // `\partopsep`) + \vskip 1.5em
            self.addvspace(add(lp.top_sep, lp.par_top_sep));
            self.vskip(Glue::fixed(em_n.xn_over_d(15, 10)));
            self.page_marker(PageMarker::PageStyle {
                style: "plain".into(),
                this_page: true,
            });
        }
        self.pop_state();
        // \thanks footnotes
        if let Some(c) = self.ctx.last_mut() {
            c.no_indent_next = false;
        }
    }

    /// `\begin{tabular}[t]{c}..\end{tabular}` of an author (`\@maketitle`): its rows at
    /// the `\\`s, centred in the widest, each at least a strut (`\arraystretch` 1:
    /// 0.7 and 0.3 `\baselineskip`) tall with no interline glue, `\\[len]` deepening
    /// its row; a `\vtop` (the baseline is the first row's). SPEC §5.7.
    fn tabular_c(&mut self, nodes: &[Node]) -> LNode {
        let mut rows: Vec<(Vec<Node>, Option<crate::tree::LengthExpr>)> = vec![(Vec::new(), None)];
        for n in nodes {
            match n {
                Node::LineBreak { space, .. } => {
                    if let Some(r) = rows.last_mut() {
                        r.1.clone_from(space);
                    }
                    rows.push((Vec::new(), None));
                }
                other => {
                    if let Some(r) = rows.last_mut() {
                        r.0.push(other.clone());
                    }
                }
            }
        }
        // a `\\` at the end adds no row
        if rows.len() > 1
            && rows
                .last()
                .is_some_and(|r| r.0.iter().all(|n| matches!(n, Node::Space)))
        {
            rows.pop();
        }
        if rows.len() == 1 {
            return self.hbox_of(&rows[0].0).into_hlist();
        }
        let bs = self.baselineskip().width;
        let (sh, sd) = (bs.xn_over_d(7, 10), bs.xn_over_d(3, 10));
        let boxes: Vec<(folio_layout::BoxNode, Scaled)> = rows
            .iter()
            .map(|(r, extra)| {
                let e = extra.as_ref().map_or(Scaled::ZERO, |l| self.dimen_of(&l.0));
                (self.hbox_of(r), e)
            })
            .collect();
        let w = boxes
            .iter()
            .map(|(b, _)| b.width)
            .max()
            .unwrap_or(Scaled::ZERO);
        let mut list = Vec::new();
        for (b, extra) in boxes {
            let (h, d) = (b.height.max(sh), b.depth.max(sd) + extra.max(Scaled::ZERO));
            let mut r = hbox_to(
                vec![LNode::glue(fil_ss()), b.into_hlist(), LNode::glue(fil_ss())],
                w,
            );
            r.height = h;
            r.depth = d;
            list.push(r.into_hlist());
        }
        let mut v = folio_layout::BoxNode {
            list,
            ..folio_layout::BoxNode::default()
        };
        let (mut first_h, mut total) = (None, Scaled::ZERO);
        for n in &v.list {
            if let LNode::HList(x) = n {
                first_h.get_or_insert(x.height);
                total += x.height + x.depth;
            }
        }
        let first_h = first_h.unwrap_or(Scaled::ZERO);
        v.width = w;
        v.height = first_h;
        v.depth = total - first_h;
        v.into_vlist()
    }

    fn abstract_env(&mut self, body: &[Node]) {
        self.par_end();
        if self.class_abstract(body) {
            return;
        }
        if self.doc.class.titlepage {
            // report: own page, "Abstract" centred in bold
            if self.is_main() {
                self.vitem(VItem::Clear(0));
            }
            self.page_marker(PageMarker::PageStyle {
                style: "empty".into(),
                this_page: true,
            });
            self.page_marker(PageMarker::SetPage(1));
            self.vpush(LNode::empty_hbox(Scaled::ZERO).hbox_as_null());
            self.vskip(Glue::fil());
            self.push_state();
            self.node(&Node::Par(ParDecl::Centering));
            self.font_decl(FontDecl::Series(Series::Bold));
            self.noindent();
            self.text("Abstract");
            self.par_end();
            self.pop_state();
            self.env(EnvKind::Quotation, body);
            self.vskip(Glue::fil());
            self.vpush(LNode::Penalty(-10_000));
            if !self.doc.class.twoside {
                self.page_marker(PageMarker::SetPage(1));
            }
            return;
        }
        if self.cols == 2 {
            // article in two columns: \section*{\abstractname} and the text
            self.heading(
                1,
                None,
                &[Node::Text("Abstract".into())],
                "",
                "",
                false,
                true,
            );
            self.nodes(body);
            return;
        }
        // article: \small \begin{center}\bfseries\abstractname\vspace{-.5em}\vspace{\z@}\end{center}\quotation
        self.push_state();
        self.font_decl(FontDecl::Size(Size::Small));
        let em = self.em();
        self.env(
            EnvKind::Center,
            &[
                Node::Font(FontDecl::Series(Series::Bold)),
                Node::Text("Abstract".into()),
            ],
        );
        // \vspace{-.5em} inside the center env comes before its end skip; approximate
        self.vskip(Glue::fixed(-em.div_int(2)));
        self.env(EnvKind::Quotation, body);
        self.pop_state();
    }

    // ------------------------------------------------------------ TOC, LOF, LOT

    #[allow(clippy::too_many_lines)]
    fn list_of(&mut self, call: &crate::tree::ListCall) {
        let doc = self.doc;
        let which = call.list;
        let is_book = doc.class.has_chapters();
        // \contentsname, \listfigurename, \listtablename at the call (SPEC §5.4)
        let default = match which {
            ListOf::Contents => "Contents",
            ListOf::Figures => "List of Figures",
            ListOf::Tables => "List of Tables",
            ListOf::Listings => "List of Listings",
        };
        let title = call.title.as_deref().unwrap_or(default);
        let title_nodes = vec![Node::Text(title.into())];
        let anchor = format!("@listof{which:?}");
        let mark = title.to_uppercase();
        if !call.heading {
            // `\@starttoc`: the caller set the heading
        } else if is_book {
            self.chapter_head(0, None, &title_nodes, &mark, &anchor, false, false);
        } else {
            self.heading(1, None, &title_nodes, &mark, &anchor, false, true);
            if matches!(doc.settings.page_style.as_str(), "headings" | "fancy") {
                self.node(&Node::Mark {
                    left: Some(mark.clone()),
                    right: mark.clone(),
                });
            }
        }
        let em = {
            self.push_state();
            self.font_decl(FontDecl::Size(Size::Normal));
            let e = self.em();
            self.pop_state();
            e
        };
        // `\@pnumwidth`, `\@tocrmarg` and `\l@x` as `\@dottedtocline{l}{indent}{numwidth}`
        // as a class redefines them (SPEC §5.8 "Redefinitions"), at \normalsize
        let kernel_len = |e: &mut Self, name: &str| -> Option<Scaled> {
            let v = e.doc.settings.names.get(name)?.clone();
            e.push_state();
            e.font_decl(FontDecl::Size(Size::Normal));
            let d = e.try_glue_of(&v).map(|g| g.width);
            e.pop_state();
            d
        };
        if doc.class.family == crate::tree::ClassFamily::Ams && which == ListOf::Contents {
            self.ams_contents(call.depth);
            return;
        }
        let pnum = kernel_len(self, "@pnumwidth").unwrap_or_else(|| em.xn_over_d(155, 100));
        let tocrmarg = kernel_len(self, "@tocrmarg").unwrap_or_else(|| em.xn_over_d(255, 100));
        let mut dotted: std::collections::BTreeMap<String, (Scaled, Scaled)> =
            std::collections::BTreeMap::new();
        for (k, (i, w)) in doc.settings.kernel.toc_lines.clone() {
            self.push_state();
            self.font_decl(FontDecl::Size(Size::Normal));
            let v = (self.try_glue_of(&i), self.try_glue_of(&w));
            self.pop_state();
            if let (Some(i), Some(w)) = v {
                dotted.insert(k, (i.width, w.width));
            }
        }
        let mut last_chapter: Option<usize> = None;
        for (idx, e) in doc.toc.iter().enumerate() {
            if e.list != which {
                if which != ListOf::Contents && e.list == ListOf::Contents && e.level == 0 {
                    last_chapter = Some(idx);
                }
                continue;
            }
            if which != ListOf::Contents && is_book {
                // \addtocontents{lof}{\protect\addvspace{10\p@}} at each chapter
                if last_chapter.is_some() {
                    self.par_end();
                    self.addvspace(Glue::fixed(Scaled::pt(10)));
                    last_chapter = None;
                }
            }
            // \c@tocdepth when the list is read (figures and tables: level 1)
            if i64::from(e.level) > call.depth {
                continue;
            }
            self.par_end();
            let top_level = if is_book { 0 } else { 1 };
            let entry = match which {
                ListOf::Figures => "figure",
                ListOf::Tables => "table",
                ListOf::Listings => "lstlisting",
                ListOf::Contents => match e.level {
                    -1 => "part",
                    0 => "chapter",
                    1 => "section",
                    2 => "subsection",
                    3 => "subsubsection",
                    4 => "paragraph",
                    _ => "subparagraph",
                },
            };
            let line = dotted.get(entry).copied();
            if which == ListOf::Contents && e.level <= top_level && line.is_none() {
                // \l@chapter / \l@section
                if e.level == -1 {
                    // \l@part: \addpenalty{-\@highpenalty}
                    self.addpenalty(-301);
                    self.addvspace(Glue::new(
                        em.mul_int(2) + em.div_int(4),
                        Scaled::pt(1),
                        Scaled::ZERO,
                    ));
                } else {
                    self.addpenalty(if is_book { -301 } else { -300 });
                    let g = Glue::new(em, Scaled::pt(1), Scaled::ZERO);
                    if doc.class.family == crate::tree::ClassFamily::Memoir {
                        // memoir's \l@chapter: \vskip\cftbeforechapterskip
                        self.vskip(g);
                    } else {
                        self.addvspace(g);
                    }
                }
                self.push_state();
                self.st_mut().lengths.insert("parindent".into(), Glue::ZERO);
                let numw = if e.level == -1 {
                    em.mul_int(3)
                } else {
                    em.xn_over_d(15, 10)
                };
                self.st_mut()
                    .lengths
                    .insert("rightskip".into(), Glue::fixed(pnum));
                if let Some(c) = self.ctx.last_mut() {
                    c.no_indent_next = true;
                }
                self.ensure_par();
                self.font_decl(FontDecl::Series(Series::Bold));
                if e.level == -1 {
                    self.font_decl(FontDecl::Size(Size::Large1));
                }
                // hyperref's `linktoc=section`: the number and title link to the heading
                let (link, page_link) = self.toc_links();
                if link {
                    self.link_open(&format!("#{}", e.anchor), super::links::LinkKind::Internal);
                }
                if !e.number.is_empty() {
                    let nb = self.hlist_of(&[Node::Text(e.number.clone())]);
                    let mut l = nb;
                    l.push(LNode::glue(fil()));
                    self.push_node(hbox_to(l, numw).into_hlist());
                }
                self.nodes(&e.title);
                if link {
                    self.link_close(super::links::LinkKind::Internal);
                }
                self.push_node(LNode::Penalty(10_000));
                self.push_node(LNode::glue(fil()));
                self.push_node(LNode::Penalty(10_000));
                let pb = self.toc_page_number(&e.anchor, page_link);
                let mut l = vec![LNode::glue(
                    Glue::new(Scaled::ZERO, Scaled::pt(1), Scaled::pt(1)).fil_ss(),
                )];
                l.extend(pb);
                self.push_node(hbox_to(l, pnum).into_hlist());
                self.par_override = Some(ParOverride {
                    inter_line: 0,
                    raggedright: false,
                    hang: None,
                });
                self.par_end_with_fill(-pnum);
                self.pop_state();
                if is_book && e.level <= 0 {
                    // \penalty\@highpenalty after a chapter/part line
                    self.vpush(LNode::Penalty(301));
                }
                continue;
            }
            // \@dottedtocline{level}{indent}{numwidth}
            let (indent, numw) = match (is_book, which, e.level) {
                _ if line.is_some() => line.unwrap_or_default(),
                (_, ListOf::Figures | ListOf::Tables | ListOf::Listings, _) => {
                    (em.xn_over_d(15, 10), em.xn_over_d(23, 10))
                }
                (true, _, 1) => (em.xn_over_d(15, 10), em.xn_over_d(23, 10)),
                (true, _, 2) => (em.xn_over_d(38, 10), em.xn_over_d(32, 10)),
                (true, _, _) => (em.mul_int(7), em.xn_over_d(41, 10)),
                (false, _, 2) => (em.xn_over_d(15, 10), em.xn_over_d(23, 10)),
                (false, _, 3) => (em.xn_over_d(38, 10), em.xn_over_d(32, 10)),
                (false, _, 4) => (em.mul_int(7), em.xn_over_d(41, 10)),
                _ => (em.mul_int(10), em.xn_over_d(5, 1)),
            };
            self.vskip(Glue::new(Scaled::ZERO, class::pt("0.2"), Scaled::ZERO));
            self.push_state();
            self.st_mut()
                .lengths
                .insert("leftskip".into(), Glue::fixed(indent + numw));
            self.st_mut()
                .lengths
                .insert("rightskip".into(), Glue::fixed(tocrmarg));
            self.st_mut()
                .lengths
                .insert("parindent".into(), Glue::fixed(indent));
            if let Some(c) = self.ctx.last_mut() {
                c.no_indent_next = true;
            }
            self.ensure_par();
            // \null\nobreak\hskip -\leftskip {#4}
            self.push_node(LNode::empty_hbox(Scaled::ZERO));
            self.push_node(LNode::Penalty(10_000));
            self.push_node(LNode::glue(Glue::fixed(-(indent + numw) + indent)));
            let (link, page_link) = self.toc_links();
            if link {
                self.link_open(&format!("#{}", e.anchor), super::links::LinkKind::Internal);
            }
            if e.number.is_empty() {
                self.push_node(LNode::glue(Glue::fixed(numw)));
            } else {
                let nb = self.hlist_of(&[Node::Text(e.number.clone())]);
                let mut l = nb;
                l.push(LNode::glue(fil()));
                self.push_node(hbox_to(l, numw).into_hlist());
            }
            self.nodes(&e.title);
            if link {
                self.link_close(super::links::LinkKind::Internal);
            }
            self.push_node(LNode::Penalty(10_000));
            // dot leaders: \leaders\hbox{$\m@th\mkern4.5mu\hbox{.}\mkern4.5mu$}\hfill
            self.leaders_marker();
            self.push_node(LNode::Penalty(10_000));
            let pb = self.toc_page_number(&e.anchor, page_link);
            let mut l = vec![LNode::glue(fil())];
            l.extend(pb);
            self.push_node(hbox_to(l, pnum).into_hlist());
            self.par_override = Some(ParOverride {
                inter_line: 10_000,
                raggedright: false,
                hang: None,
            });
            self.par_end_with_fill(-tocrmarg);
            self.pop_state();
        }
        self.par_end();
    }

    /// The contents of amsart/amsbook (SPEC §5.4): each line is the class's
    /// `\@tocline{level}{skip}{indent}{hang}{font}{label title}{page}`: `\addpenalty
    /// \@secpenalty\addvspace{skip}`, `\leftskip` indent + hang, the label
    /// (`\tocsection`'s `Chapter 1.\quad`, `1.2.\quad`) hung by the hang, no hyphenation,
    /// no leaders, `\rightskip\@pnumwidth plus4em` and the page number in a box of
    /// `\@pnumwidth` (1.6em). Where the hang is empty (part, chapter, section) it is
    /// `\r@tocindentN`: the widest label of that level in the document, measured in the
    /// normal font as `\@tocwriteb` does at each heading (pdflatex reads it from the
    /// previous run's `.aux`; folio knows every heading).
    fn ams_contents(&mut self, depth: i64) {
        let doc = self.doc;
        // `\tocsection`/`\tocappendix`: `#1 #2.` (the name only for parts and chapters)
        let label = |e: &crate::tree::TocEntry| -> Option<String> {
            if e.number.is_empty() {
                return None;
            }
            Some(match e.level {
                -1 => format!("Part {}.", e.number),
                0 if e.number.chars().all(|c| c.is_ascii_uppercase()) => {
                    format!("Appendix {}.", e.number)
                }
                0 => format!("Chapter {}.", e.number),
                _ => format!("{}.", e.number),
            })
        };
        // `\r@tocindentN`: the widest `label\quad` of each level, in the normal font
        let mut widest: std::collections::BTreeMap<i32, Scaled> = std::collections::BTreeMap::new();
        self.push_state();
        self.font_decl(FontDecl::Normal);
        self.font_decl(FontDecl::Size(Size::Normal));
        let quad = self.em();
        for e in &doc.toc {
            if e.list != ListOf::Contents || i64::from(e.level) > depth {
                continue;
            }
            if let Some(l) = label(e) {
                let w = self.hbox_of(&[Node::Text(l)]).width + quad;
                let m = widest.entry(e.level).or_insert(Scaled::ZERO);
                *m = (*m).max(w);
            }
        }
        self.pop_state();
        let pc = Scaled::pt(12);
        for e in &doc.toc {
            if e.list != ListOf::Contents || i64::from(e.level) > depth {
                continue;
            }
            // \l@part, \l@chapter, \l@section, \l@subsection, \l@subsubsection
            let (skip, indent, hang, bold) = match e.level {
                -1 => (
                    Glue::new(Scaled::pt(12), Scaled::pt(2), Scaled::ZERO),
                    Scaled::ZERO,
                    None,
                    true,
                ),
                0 => (
                    Glue::new(Scaled::pt(8), Scaled::pt(1), Scaled::ZERO),
                    Scaled::ZERO,
                    None,
                    false,
                ),
                1 => (Glue::ZERO, pc, None, false),
                2 => (Glue::ZERO, pc, Some(pc.mul_int(5)), false),
                _ => (Glue::ZERO, pc, Some(pc.mul_int(7)), false),
            };
            let hang =
                hang.unwrap_or_else(|| widest.get(&e.level).copied().unwrap_or(Scaled::ZERO));
            self.par_end();
            self.addpenalty(-300);
            self.addvspace(skip);
            self.push_state();
            let em = self.em();
            let pnum = em.xn_over_d(16, 10);
            let l = &mut self.st_mut().lengths;
            l.insert("parindent".into(), Glue::ZERO);
            l.insert("leftskip".into(), Glue::fixed(indent + hang));
            l.insert(
                "rightskip".into(),
                Glue::new(pnum, em.mul_int(4), Scaled::ZERO),
            );
            l.insert("#hyphenpenalty".into(), Glue::fixed(Scaled(10_000)));
            if let Some(c) = self.ctx.last_mut() {
                c.no_indent_next = true;
            }
            self.ensure_par();
            if bold {
                self.font_decl(FontDecl::Series(Series::Bold));
            }
            self.push_node(LNode::glue(Glue::fixed(-hang)));
            let (link, page_link) = self.toc_links();
            if link {
                self.link_open(&format!("#{}", e.anchor), super::links::LinkKind::Internal);
            }
            if let Some(l) = label(e) {
                self.nodes(&[Node::Text(l)]);
                let q = self.em();
                self.push_node(LNode::glue(Glue::fixed(q)));
            }
            self.nodes(&e.title);
            if link {
                self.link_close(super::links::LinkKind::Internal);
            }
            self.push_node(LNode::Penalty(10_000));
            self.push_node(LNode::glue(fil()));
            // \hbox to\@pnumwidth{\hss{\mdseries #7}}
            self.push_state();
            self.font_decl(FontDecl::Series(Series::Medium));
            let pb = self.toc_page_number(&e.anchor, page_link);
            self.pop_state();
            let mut l = vec![LNode::glue(
                Glue::new(Scaled::ZERO, Scaled::pt(1), Scaled::pt(1)).fil_ss(),
            )];
            l.extend(pb);
            self.push_node(hbox_to(l, pnum).into_hlist());
            self.par_end_with_fill(-pnum);
            self.pop_state();
            self.vpush(LNode::Penalty(10_000));
        }
        // `\@starttoc` ends with `\newpage` (in `multicols` the columns end there
        // unbalanced)
        if self.in_multicol > 0 {
            self.par_end();
            self.vskip(Glue::fil());
            self.vpush(LNode::Penalty(-10_000));
        } else {
            self.node(&Node::NewPage);
        }
    }

    /// Which parts of a contents line link to the heading (hyperref's `linktoc`, SPEC
    /// §7.1): `(number and title, page number)`; `linktoc=section` (the default),
    /// `page` or `linktocpage`, `all`, `none`.
    fn toc_links(&self) -> (bool, bool) {
        if !self.doc.settings.hyperref {
            return (false, false);
        }
        let info = &self.doc.settings.pdf_info;
        let get = |k: &str| {
            info.iter()
                .find(|(key, _)| key.trim().trim_start_matches(',').trim() == k)
                .map(|(_, v)| v.trim().to_string())
        };
        if get("linktocpage").is_some_and(|v| matches!(v.as_str(), "" | "true")) {
            return (false, true);
        }
        match get("linktoc").as_deref() {
            Some("page") => (false, true),
            Some("all") => (true, true),
            Some("none") => (false, false),
            _ => (true, false),
        }
    }

    /// A contents line's page number, a link to the heading when `link`.
    fn toc_page_number(&mut self, anchor: &str, link: bool) -> NodeList {
        // the number sits in a box of `\@pnumwidth`: it is typeset after pagination
        // (ADR-0018), so the contents read no page value (SPEC §7)
        let k = self.deferred.len();
        self.deferred.push(super::Deferred::Page {
            anchor: anchor.to_string(),
            link,
            state: self.st().clone(),
        });
        vec![self.marker(PageMarker::Deferred(k))]
    }

    /// A leaders placeholder: glue that the line post-processing fills with dots.
    fn leaders_marker(&mut self) {
        // record the dot box width (4.5mu + "." + 4.5mu) for the post-pass
        let f = self.font();
        let fnt = self.fonts.get(f);
        let dot_w = fnt.char(46).map_or(Scaled::ZERO, |m| m.width);
        let mu = fnt.quad().div_int(18);
        let w = dot_w + mu.xn_over_d(9, 1);
        let id = self.marker_id(PageMarker::Leaders);
        self.leader_box = Some((f, w, mu.xn_over_d(45, 10), id));
        self.push_node(LNode::Whatsit(Box::new(Whatsit::Marker(id))));
        self.push_node(LNode::glue(Glue {
            stretch: Scaled::pt(1),
            stretch_order: Order::Fill,
            ..Glue::ZERO
        }));
    }

    /// Ends a paragraph with `\parfillskip` = `fill` (as TOC lines do), and replaces
    /// leaders markers with dots.
    fn par_end_with_fill(&mut self, fill: Scaled) {
        self.pending_parfill = Some(Glue::fixed(fill));
        self.par_end();
        self.pending_parfill = None;
        if let Some((f, w, _pad, id)) = self.leader_box.take() {
            // the last line box: replace leaders glue by dots aligned to multiples of w
            let n = self.ctx.len() - 1;
            let fonts = &self.fonts;
            for it in self.ctx[n].v.items.iter_mut().rev() {
                if let VItem::N(LNode::HList(b)) = it {
                    fill_leaders(Arc::make_mut(b), f, w, id, fonts);
                    break;
                }
            }
        }
    }

    // ------------------------------------------------------------ floats

    fn float(&mut self, kind: FloatKind, placement: &str, body: &[Node], wide: bool) {
        // \@xfloat: \hsize\columnwidth; \@xdblfloat: \textwidth (floats.md §F.9)
        let wide = wide && self.cols == 2;
        let width = if wide {
            self.geom.text_width
        } else {
            self.column_width()
        };
        let here = placement.contains('H');
        self.push_state();
        self.font_decl(FontDecl::Normal);
        // \@floatboxreset: \reset@font\normalsize; llncs's is `\small`
        let size = if self.doc.settings.class_style.module == Some("llncs") {
            Size::Small
        } else {
            Size::Normal
        };
        self.font_decl(FontDecl::Size(size));
        // amsart's `\@floatboxreset` (which acmart and aamas inherit) adds `\centering`
        self.st_mut().align = if matches!(
            self.doc.settings.class_style.module,
            Some("acmart" | "aamas")
        ) {
            ParDecl::Centering
        } else {
            ParDecl::Justified
        };
        let list = self.float_vlist(body, width);
        self.pop_state();
        // \@xfloat: \color@vbox\normalcolor (SPEC §5.9)
        let list = if self.doc.settings.colors.loaded {
            super::color::normal_color(list)
        } else {
            list
        };
        let mut b = vbox_nat(list);
        b.width = width;
        // hyperref with the caption package (hypcap): a link to the float goes to its
        // top, not to the caption (SPEC §8)
        let pk = &self.doc.settings.packages;
        if self.doc.settings.hyperref
            && (pk.contains_key("caption") || pk.contains_key("subcaption"))
        {
            let mut names = Vec::new();
            float_dests(&b.list, &mut names);
            for name in names.into_iter().rev() {
                b.list.insert(
                    0,
                    LNode::Whatsit(Box::new(folio_layout::Whatsit::Dest { name })),
                );
            }
        }
        if here || !self.is_main() {
            // [H] (float.sty's \float@endH): \vskip\intextsep \box \vskip\intextsep in
            // the text; the box gets interline glue like any box (SPEC §6.3 item 2)
            self.par_end();
            // the class's \intextsep (size12.clo: 14pt plus 4pt minus 4pt)
            let sep = super::pages::FloatParams::from_engine(self).in_text_sep;
            self.vskip(sep);
            let bs = self.baselineskip();
            self.append_node(b.into_vlist(), bs);
            self.vskip(sep);
            return;
        }
        let spec = if placement.is_empty() {
            if wide {
                "tp"
            } else {
                "tbp"
            }
        } else {
            placement
        };
        let letters: String = spec.chars().filter(char::is_ascii_alphabetic).collect();
        let letters = if letters.is_empty() {
            "tbp".to_string()
        } else {
            letters
        };
        let fb = FloatBox {
            kind: match kind {
                FloatKind::Figure => 0,
                FloatKind::Table => 1,
                FloatKind::Listing => 2,
                FloatKind::Algorithm => 3,
            },
            vbox: b,
            wide,
            h: letters.contains('h') && !wide,
            // a double-column float cannot go here: `h` acts as `t` (pdflatex puts a
            // `figure*[!h]` at the top of the next page)
            // (and, with stfloats, `b`; folio does not place it at the bottom, SPEC §5.8)
            t: letters.contains('t')
                || (wide
                    && (letters.contains('h')
                        || (letters.contains('b')
                            && self.doc.settings.packages.contains_key("stfloats")))),
            b: letters.contains('b'),
            p: letters.contains('p'),
            bang: spec.contains('!'),
            in_par: self.cur_par().is_some(),
        };
        self.floats.push(fb);
        let id = self.floats.len() - 1;
        if self.cur_par().is_some() {
            // a float in a paragraph is placed after the line where it ends (its
            // anchor migrates out of that line, floats.md §F.11.2), else after the
            // paragraph
            self.pending_floats.push(id);
            let after_space = self
                .cur_par()
                .is_some_and(|p| matches!(p.items.last(), Some(HItem::Space(_))));
            self.push_node(LNode::Insert(Box::new(folio_layout::Insert {
                class: super::pages::FLOAT_ANCHOR,
                list: Vec::new(),
                height: Scaled::ZERO,
                depth: Scaled::ZERO,
                split_top_skip: Glue::ZERO,
                float_cost: i32::try_from(id).unwrap_or(i32::MAX),
            })));
            if after_space {
                // \@Esphack: \nobreak\hskip\z@skip (the next word can be hyphenated)
                self.push_node(LNode::Penalty(10_000));
                self.push_node(LNode::glue(Glue::ZERO));
            }
        } else {
            self.vitem(VItem::Float(id));
        }
    }

    pub(crate) fn caption(&mut self, c: &Caption) {
        // \@makecaption: \vskip\abovecaptionskip \sbox{label: text} centred if it fits
        self.par_end();
        let mut above = self
            .register("abovecaptionskip")
            .unwrap_or(Glue::fixed(Scaled::pt(10)));
        let mut below = self.register("belowcaptionskip").unwrap_or(Glue::ZERO);
        // caption package (SPEC §5.8): \captionsetup keys, and position=auto puts the
        // skip between the caption and the float body
        let copts = self.caption_opts(c.kind, c.sub);
        if let Some(g) = copts.skip {
            above = g;
        }
        if copts.top {
            std::mem::swap(&mut above, &mut below);
        }
        self.push_state();
        for d in &copts.font {
            self.font_decl(*d);
        }
        // caption.sty's \caption@makecaption: a zero rule between the caption and the
        // float body, next to the skip on that side (so no interline glue), and a box with
        // \strut-high first and \strut-deep last line (SPEC §5.8)
        // a subcaption is caption.sty's too (subcaption loads it): its `skip` (6pt) and
        // struts, so a `[b]` subfigure's last baseline is the caption's strut depth above
        // the box bottom (SPEC §5.8)
        let pkg = self.doc.settings.packages.contains_key("caption") || c.sub;
        self.vskip(above);
        if pkg && !copts.top {
            self.set_ctx_prev_depth(None);
        }
        let strut = |e: &mut Self| {
            let bs = e.baselineskip().width;
            LNode::Rule(Rule {
                width: Some(Scaled::ZERO),
                height: Some(bs.xn_over_d(7, 10)),
                depth: Some(bs.xn_over_d(3, 10)),
            })
        };
        // the class's \@makecaption (SPEC §5.7): size, label font and separator
        use crate::classes::CaptionKind as K;
        let ck = if c.sub || pkg {
            K::Article
        } else {
            self.doc.settings.class_style.caption
        };
        let is_table = matches!(c.kind, crate::tree::FloatKind::Table);
        match ck {
            K::Ieee | K::Els => self.font_decl(FontDecl::Size(Size::Footnote)),
            K::Acm | K::Llncs | K::Revtex => self.font_decl(FontDecl::Size(Size::Small)),
            K::Article => {}
        }
        if ck == K::Ieee && is_table && !c.label.is_empty() {
            // IEEEtran: `TABLE I` and the text in small capitals, centred, over the table
            self.centered_caption_line(&[Node::Text(c.label.to_uppercase())]);
            self.push_state();
            self.font_decl(FontDecl::Shape(crate::tree::Shape::SmallCaps));
            self.centered_caption_line(&c.text);
            self.pop_state();
            let half = self.baselineskip().width.div_int(2);
            self.addvspace(Glue::fixed(half));
            self.pop_state();
            self.vskip(below);
            return;
        }
        // caption.sty ends the caption's paragraph inside `textfont`: a size there sets
        // the lines' `\baselineskip` (pdflatex probe: `textfont=small` lines 11pt apart
        // at 10pt)
        let outer_size = self.st().size;
        let text_size = copts.text_font.iter().rev().find_map(|d| match d {
            FontDecl::Size(sz) => Some(*sz),
            _ => None,
        });
        if pkg && !c.sub {
            if let Some(sz) = text_size {
                self.font_decl(FontDecl::Size(sz));
            }
        }
        let mut nodes = Vec::new();
        if !c.label.is_empty() {
            let label = Node::Text(c.label.clone());
            let lab = match ck {
                K::Llncs => Node::Group(vec![
                    Node::Font(FontDecl::Series(Series::Bold)),
                    label,
                    Node::Text(".".into()),
                ]),
                K::Acm => Node::Group(vec![
                    Node::Font(FontDecl::Series(Series::Bold)),
                    Node::Font(FontDecl::Family(crate::tree::Family::Sans)),
                    label,
                    Node::Text(":".into()),
                ]),
                K::Ieee | K::Revtex => Node::Group(vec![label, Node::Text(".".into())]),
                K::Article | K::Els => {
                    // caption package: the label and its separator in `labelfont`
                    // (pdflatex probe: `Table 1.` in one font); the label keeps the
                    // caption's own size when `textfont` sets the paragraph's below
                    let mut v: Vec<Node> = Vec::new();
                    if pkg
                        && !copts
                            .label_font
                            .iter()
                            .any(|d| matches!(d, FontDecl::Size(_)))
                    {
                        if let Some(sz) = text_size {
                            if sz != outer_size {
                                v.push(Node::Font(FontDecl::Size(outer_size)));
                            }
                        }
                    }
                    v.extend(copts.label_font.iter().map(|d| Node::Font(*d)));
                    if let Some(c) = copts.label_color {
                        v.push(Node::Color(crate::tree::ColorDecl::Text(c)));
                    }
                    v.push(label);
                    if !c.sub {
                        v.push(Node::Text(copts.label_sep.unwrap_or(":").into()));
                    }
                    Node::Group(v)
                }
            };
            nodes.push(lab);
            if ck == K::Ieee {
                nodes.push(Node::Tie);
                nodes.push(Node::Tie);
            } else {
                nodes.push(Node::Space);
            }
        }
        if copts.text_font.is_empty() && copts.text_color.is_none() {
            nodes.extend(c.text.iter().cloned());
        } else {
            let mut v: Vec<Node> = copts.text_font.iter().map(|d| Node::Font(*d)).collect();
            if let Some(col) = copts.text_color {
                v.push(Node::Color(crate::tree::ColorDecl::Text(col)));
            }
            v.extend(c.text.iter().cloned());
            nodes.push(Node::Group(v));
        }
        if c.sub {
            self.push_state();
            self.font_decl(FontDecl::Size(Size::Small));
        }
        let b = self.hbox_of(&nodes);
        let w = self.line_width();
        if b.width <= w {
            let mut l = vec![LNode::glue(fil()), b.into_hlist(), LNode::glue(fil())];
            if pkg {
                l.push(strut(self));
            }
            let row = hbox_to(l, w);
            if let Some(c) = self.ctx.last_mut() {
                c.no_indent_next = true;
            }
            self.ensure_par();
            self.push_node(row.into_hlist());
            self.par_end();
        } else {
            if let Some(c) = self.ctx.last_mut() {
                c.no_indent_next = true;
            }
            self.push_state();
            self.st_mut().align = ParDecl::Justified;
            // caption.sty's struts: the strut's height before the text, its depth
            // after it (pdflatex `\showbox`: `\rule(7.69997+*)` .. `\rule(0.0+3.30003)`),
            // so the lines between keep their `\baselineskip`
            let half_strut = |e: &mut Self, top: bool| {
                let mut r = strut(e);
                if let LNode::Rule(rule) = &mut r {
                    if top {
                        rule.depth = Some(Scaled::ZERO);
                    } else {
                        rule.height = Some(Scaled::ZERO);
                    }
                }
                r
            };
            if pkg {
                self.ensure_par();
                let s = half_strut(self, true);
                self.push_node(s);
            }
            self.nodes(&nodes);
            if pkg {
                let s = half_strut(self, false);
                self.push_node(s);
            }
            self.par_end();
            self.pop_state();
        }
        if c.sub {
            self.pop_state();
        }
        self.pop_state();
        // a bottom subcaption ends its block: no glue after it, so a `[b]` subfigure
        // keeps the strut's depth
        if !c.sub || copts.top {
            self.vskip(below);
        }
        if pkg && copts.top {
            self.set_ctx_prev_depth(None);
        }
    }

    /// One centred line of a caption.
    fn centered_caption_line(&mut self, nodes: &[Node]) {
        let b = self.hbox_of(nodes);
        let w = self.line_width();
        let row = hbox_to(
            vec![LNode::glue(fil()), b.into_hlist(), LNode::glue(fil())],
            w,
        );
        if let Some(c) = self.ctx.last_mut() {
            c.no_indent_next = true;
        }
        self.ensure_par();
        self.push_node(row.into_hlist());
        self.par_end();
    }

    // ------------------------------------------------------------ verbatim

    fn verbatim_block(&mut self, text: &str, listing: bool) {
        // \@verbatim: \trivlist \item\relax, \parskip\z@, \ttfamily, obeylines/obeyspaces
        let size = self.doc.class.size;
        let depth = self.ctx.last().map_or(0, |c| c.list_depth) + 1;
        let lp = class::list_params(size, depth);
        let tsadd = self.trivlist_begin(lp.top_sep, lp.par_top_sep);
        let outer_parskip = self.register("parskip").unwrap_or(Glue::ZERO);
        self.trivlist_top(add(tsadd, outer_parskip));
        self.push_state();
        self.st_mut().lengths.insert("parskip".into(), Glue::ZERO);
        self.st_mut().lengths.insert("parindent".into(), Glue::ZERO);
        self.font_decl(FontDecl::Family(crate::tree::Family::Mono));
        if listing {
            self.font_decl(FontDecl::Size(Size::Small));
        }
        let text = text.strip_prefix('\n').unwrap_or(text);
        let text = text.strip_suffix('\n').unwrap_or(text);
        for (i, line) in text.split('\n').enumerate() {
            if listing {
                let _ = i;
            }
            if let Some(c) = self.ctx.last_mut() {
                c.no_indent_next = true;
            }
            self.ensure_par();
            if line.is_empty() {
                self.push_node(LNode::empty_hbox(Scaled::ZERO));
            }
            let expanded = line.replace('\t', "        ");
            self.verb(&expanded);
            self.push_node(LNode::Penalty(10_000));
            self.push_node(LNode::glue(fil()));
            self.par_override = Some(ParOverride {
                inter_line: 0,
                raggedright: false,
                hang: None,
            });
            // \@verbatim: \parfillskip\@flushglue (a stretchable typewriter space, as
            // Inconsolata's, must not stretch the line)
            self.pending_parfill = Some(fil());
            self.par_end();
            self.pending_parfill = None;
        }
        self.pop_state();
        self.trivlist_end(tsadd);
    }

    // ------------------------------------------------------------ display math

    fn display_math(&mut self, m: &MathEnv) {
        let in_par = self.cur_par().is_some();
        // a display right after a display: TeX is still in the (empty) paragraph after the
        // first one, which is dropped (TeX §1145)
        let resumed = !in_par && std::mem::take(&mut self.resume_after_display);
        if !in_par && !resumed {
            // display math in vertical mode starts an (empty) paragraph, as TeX does: its
            // line (the indentation box) comes before the display (SPEC §6.1)
            if let Some(c) = self.ctx.last_mut() {
                c.no_indent_next = false;
            }
            // LaTeX's own \[ (amsmath makes it equation*): \ifvmode \nointerlineskip
            // \makebox[.6\linewidth]{}\fi $$
            let kernel_bracket =
                matches!(m.name.as_str(), "\\[" | "displaymath") && !self.ams_displays();
            if kernel_bracket {
                self.set_ctx_prev_depth(None);
            }
            self.ensure_par();
            if kernel_bracket {
                let w = self.line_width().xn_over_d(6, 10);
                if let Some(p) = self.cur_par() {
                    p.items.push(HItem::Node(LNode::empty_hbox(w)));
                }
            }
        }
        // hyperref: the anchors of the equations numbered here (`equation.<n>`), in the
        // paragraph before the display, where no page break can come between them; when
        // that paragraph is empty, in the vertical list followed by `\penalty10000`, which
        // adds no breakpoint
        let mut eq_dests: Vec<String> = Vec::new();
        if self.doc.settings.hyperref {
            let mut targets: Vec<String> = Vec::new();
            for n in m.numbers.iter().flatten() {
                targets.extend(
                    self.doc
                        .labels
                        .values()
                        .filter(|l| {
                            l.counter == "equation" && &l.value == n && !l.target.is_empty()
                        })
                        .map(|l| l.target.clone()),
                );
            }
            targets.sort();
            targets.dedup();
            eq_dests = targets;
        }
        // \predisplaysize: the natural width of the last line + 2em (TeX §1146)
        let em = self.em();
        // TeX §1145: only a paragraph with nothing in it (`\noindent$$`) is dropped
        let empty = resumed
            || self.cur_par().is_some_and(|p| {
                p.items
                    .iter()
                    .all(|i| matches!(i, HItem::Node(LNode::Whatsit(_))))
            });
        let dest = |name: String| LNode::Whatsit(Box::new(Whatsit::Dest { name }));
        if empty {
            self.par_end_keep_empty();
            for t in eq_dests {
                self.vpush(dest(t));
                self.vpush(LNode::Penalty(10_000));
            }
        } else {
            if let Some(p) = self.cur_par() {
                // before trailing spaces, which the paragraph end still removes
                let mut at = p.items.len();
                while at > 0
                    && matches!(
                        p.items[at - 1],
                        HItem::Space(_) | HItem::Sf(_) | HItem::Node(LNode::Glue(_))
                    )
                {
                    at -= 1;
                }
                for t in eq_dests.into_iter().rev() {
                    p.items.insert(at, HItem::Node(dest(t)));
                }
            }
            self.par_end_keep_empty();
        }
        let pre = if empty {
            -Scaled::MAX_DIMEN
        } else {
            self.last_line_width()
                .map_or(-Scaled::MAX_DIMEN, |w| w + em.mul_int(2))
        };
        if !self.display_math_fm(m, pre) {
            self.placeholder_display(m);
        }
        if let Some(c) = self.ctx.last_mut() {
            c.no_indent_next = true;
        }
        // the paragraph continues after the display without indentation
        self.resume_after_display = true;
    }

    /// amsmath (or a package or class that loads it) defines the displays, so `\[` is
    /// `equation*`.
    fn ams_displays(&self) -> bool {
        let pk = &self.doc.settings.packages;
        ["amsmath", "mathtools", "empheq"]
            .iter()
            .any(|p| pk.contains_key(*p))
            || matches!(self.doc.class.name.as_str(), "amsart" | "amsbook")
    }

    fn last_line_width(&self) -> Option<Scaled> {
        let c = self.ctx.last()?;
        for it in c.v.items.iter().rev() {
            if let VItem::N(LNode::HList(b)) = it {
                // natural width up to the last box/char (TeX ignores the final glue)
                let mut list = b.list.clone();
                while matches!(list.last(), Some(LNode::Glue(_) | LNode::Penalty(_))) {
                    list.pop();
                }
                let shift = b.shift;
                let w = hbox_nat(list).width;
                return Some(w + shift);
            }
        }
        None
    }

    fn placeholder_display(&mut self, m: &MathEnv) {
        let size = self.doc.class.size;
        let (above, below) = match size {
            11 => (
                Glue::new(class::pt("11"), Scaled::pt(3), Scaled::pt(6)),
                Glue::new(class::pt("11"), Scaled::pt(3), Scaled::pt(6)),
            ),
            12 => (
                Glue::new(class::pt("12"), Scaled::pt(3), Scaled::pt(7)),
                Glue::new(class::pt("12"), Scaled::pt(3), Scaled::pt(7)),
            ),
            _ => (
                Glue::new(Scaled::pt(10), Scaled::pt(2), Scaled::pt(5)),
                Glue::new(Scaled::pt(10), Scaled::pt(2), Scaled::pt(5)),
            ),
        };
        self.vpush(LNode::Penalty(10_000));
        self.vskip(above);
        let rows = self.placeholder_display_rows(m);
        let width = self.line_width();
        let left = self.left_margin();
        let jot = Scaled::pt(3);
        for (i, (row, num)) in rows.into_iter().enumerate() {
            if i > 0 {
                self.vpush(LNode::Penalty(10_000));
                self.vskip(Glue::fixed(jot));
            }
            let mut line = vec![
                LNode::kern(left),
                LNode::glue(fil()),
                row.into_hlist(),
                LNode::glue(fil()),
            ];
            if let Some(n) = num {
                let nb = self.hbox_of(&[Node::Text(format!("({n})"))]);
                line.push(nb.into_hlist());
            }
            let b = hbox_to(line, width + left);
            self.ctx_last().v.prev_depth = None;
            self.vpush(b.into_hlist());
        }
        self.vpush(LNode::Penalty(0));
        self.vskip(below);
        self.ctx_last().v.prev_depth = None;
    }

    /// Ends the paragraph before a display: its second-to-last line's penalty has
    /// `\displaywidowpenalty` in place of `\widowpenalty`.
    fn par_end_keep_empty(&mut self) {
        let Some(c) = self.ctx.last_mut() else { return };
        let empty = c.par.as_ref().is_some_and(|p| {
            p.items
                .iter()
                .all(|i| matches!(i, HItem::Node(LNode::Whatsit(_))))
        });
        if empty {
            // a paragraph with nothing in it before a display (`\noindent$$`, TeX
            // §1145) contributes only its \parskip
            c.par = None;
            return;
        }
        self.before_display = true;
        self.par_end();
        self.before_display = false;
    }

    // ------------------------------------------------------------ index

    /// `\printindex`: the entries as makeindex's default style writes them, in
    /// `theindex` (a two-column page; typeset in the first column).
    fn print_index(&mut self) {
        #[derive(Default)]
        struct Ent {
            disp: Vec<Node>,
            pages: Vec<(String, Option<String>, String)>,
            see: Vec<(String, String)>,
            subs: std::collections::BTreeMap<(String, String), Ent>,
        }
        let doc = self.doc;
        if doc.index.is_empty() {
            return;
        }
        let mut root: std::collections::BTreeMap<(String, String), Ent> = Default::default();
        for e in &doc.index {
            let page = self.page_of(&e.anchor).unwrap_or_default();
            let mut map = &mut root;
            let n = e.levels.len();
            for (i, (sort, disp)) in e.levels.iter().enumerate() {
                let key = (sort.to_lowercase(), sort.clone());
                let ent = map.entry(key).or_default();
                if ent.disp.is_empty() {
                    ent.disp.clone_from(disp);
                }
                if i + 1 == n {
                    if let (Some(k), Some(t)) = (&e.encap, &e.see) {
                        if !ent.see.iter().any(|(_, x)| x == t) {
                            ent.see.push((k.clone(), t.clone()));
                        }
                    } else {
                        let p = (page.clone(), e.encap.clone(), e.anchor.clone());
                        if !ent.pages.iter().any(|(q, ..)| *q == p.0) {
                            ent.pages.push(p);
                        }
                    }
                }
                map = &mut ent.subs;
            }
        }
        let title = vec![Node::Text("Index".into())];
        self.par_end();
        self.push_state();
        // theindex sets `\columnsep 35\p@` after `\twocolumn`, so the columns keep the
        // class's (`\@outputdblcol` puts `\hfil` between them)
        let two_col = self.is_main();
        let restore_one = two_col && self.cols < 2;
        let old_w = self.ctx_last().width;
        if two_col {
            // \twocolumn[\@makeschapterhead{\indexname}] (book, report), else
            // \twocolumn[\section*{\indexname}] (SPEC §7)
            let tw = self.geom.text_width;
            let chapters = self.doc.class.has_chapters();
            let head = self.top_matter(tw, |e| {
                if chapters {
                    e.chapter_title(None, &title, false);
                } else {
                    e.heading(1, None, &title, "INDEX", "@index", false, true);
                }
            });
            self.cols = 2;
            let w = self.column_width();
            if let Some(c) = self.ctx.first_mut() {
                c.width = w;
            }
            self.vitem(VItem::Columns(2, Some(head)));
            self.page_marker(PageMarker::PageStyle {
                style: "plain".into(),
                this_page: true,
            });
            self.anchor("@index");
            if chapters {
                self.chapter_marks(None, "INDEX", false);
            } else if matches!(self.doc.settings.page_style.as_str(), "headings" | "fancy") {
                self.node(&Node::Mark {
                    left: Some("INDEX".into()),
                    right: "INDEX".into(),
                });
            }
        } else {
            self.clear_single = true;
            self.chapter_head(0, None, &title, "INDEX", "@index", false, false);
            let colsep = self
                .register("columnsep")
                .map_or(Scaled::pt(10), |g| g.width);
            self.ctx_last().width = (old_w - colsep).div_int(2);
        }
        self.st_mut().lengths.insert("parindent".into(), Glue::ZERO);
        self.st_mut().lengths.insert(
            "parskip".into(),
            Glue::new(Scaled::ZERO, class::pt("0.3"), Scaled::ZERO),
        );
        let hang = Scaled::pt(40);
        let mut last_initial: Option<char> = None;
        // hyperref's `hyperindex` (default true): each page number is a `\hyperlink`
        // to its page, coloured as an internal link (SPEC §7, §8)
        let linked = self.doc.settings.hyperref
            && self
                .doc
                .settings
                .pdf_info
                .get("hyperindex")
                .is_none_or(|v| matches!(v.trim(), "" | "true"));
        fn emit(e: &mut Engine<'_>, ent: &Ent, indent: Scaled, hang: Scaled, linked: bool) {
            if let Some(c) = e.ctx.last_mut() {
                c.no_indent_next = true;
            }
            e.ensure_par();
            if indent > Scaled::ZERO {
                e.push_node(LNode::glue(Glue::fixed(indent)));
            }
            e.nodes(&ent.disp);
            for (p, encap, anchor) in &ent.pages {
                e.text(",");
                e.space();
                if linked {
                    e.link_open(&format!("#{anchor}"), super::links::LinkKind::Internal);
                }
                match encap.as_deref() {
                    Some("textbf") => {
                        e.push_state();
                        e.font_decl(FontDecl::Series(Series::Bold));
                        e.text(p);
                        e.pop_state();
                    }
                    Some("textit" | "emph") => {
                        e.push_state();
                        e.font_decl(FontDecl::Shape(Shape::Italic));
                        e.text(p);
                        e.pop_state();
                    }
                    _ => e.text(p),
                }
                if linked {
                    e.link_close(super::links::LinkKind::Internal);
                }
            }
            for (kind, target) in &ent.see {
                e.text(",");
                e.space();
                e.push_state();
                e.font_decl(FontDecl::Shape(Shape::Italic));
                e.text(if kind == "seealso" { "see also" } else { "see" });
                e.pop_state();
                e.space();
                e.text_with_spaces(target);
            }
            e.par_override = Some(ParOverride {
                inter_line: 0,
                raggedright: false,
                hang: Some(hang),
            });
            e.par_end();
            for sub in ent.subs.values() {
                emit(e, sub, indent + Scaled::pt(20), hang, linked);
            }
        }
        for ((low, _), ent) in &root {
            let initial = low.chars().next();
            if last_initial.is_some() && initial != last_initial {
                // \indexspace
                self.par_end();
                self.vskip(Glue::new(Scaled::pt(10), Scaled::pt(5), Scaled::pt(3)));
            }
            last_initial = initial;
            emit(self, ent, Scaled::ZERO, hang, linked);
        }
        if restore_one {
            // \if@restonecol\onecolumn\else\clearpage\fi
            self.columns(1, &[]);
        } else if two_col {
            self.par_end();
            self.clear_page(false);
        } else {
            self.ctx_last().width = old_w;
        }
        self.pop_state();
    }

    // ------------------------------------------------------------ bibliography
}

fn add(a: Glue, b: Glue) -> Glue {
    Glue {
        width: a.width + b.width,
        stretch: a.stretch + b.stretch,
        shrink: a.shrink + b.shrink,
        ..a
    }
}

fn neg(a: Glue) -> Glue {
    Glue {
        width: -a.width,
        stretch: -a.stretch,
        shrink: -a.shrink,
        ..a
    }
}

trait GlueExt {
    fn with_stretch(self, s: Scaled) -> Glue;
    fn fil_ss(self) -> Glue;
}

impl GlueExt for Glue {
    fn with_stretch(mut self, s: Scaled) -> Glue {
        self.stretch = s;
        self
    }
    fn fil_ss(self) -> Glue {
        Glue {
            width: Scaled::ZERO,
            stretch: Scaled::pt(1),
            stretch_order: Order::Fil,
            shrink: Scaled::pt(1),
            shrink_order: Order::Fil,
        }
    }
}

trait NullBox {
    fn hbox_as_null(self) -> LNode;
}

impl NullBox for LNode {
    fn hbox_as_null(self) -> LNode {
        self
    }
}

/// Replaces the leaders marker in a packed line with dot boxes aligned to multiples of
/// `w` from the line's left edge (TeX's aligned leaders, §626).
fn fill_leaders(
    line: &mut folio_layout::BoxNode,
    f: folio_layout::FontId,
    w: Scaled,
    leaders: folio_layout::MarkerId,
    fonts: &folio_layout::FontStore,
) {
    let Some(pos) = line.list.iter().position(
        |n| matches!(n, LNode::Whatsit(x) if matches!(&**x, Whatsit::Marker(id) if *id == leaders)),
    ) else {
        return;
    };
    if w <= Scaled::ZERO || pos + 1 >= line.list.len() {
        return;
    }
    // position of the glue: sum of widths before it (with the line's glue setting)
    let gs = line.glue_set;
    let mut x = Scaled::ZERO;
    for n in &line.list[..pos] {
        x += match n {
            LNode::Glue(g) => gs.set_width(&g.spec),
            other => other.width(),
        };
    }
    let LNode::Glue(g) = &line.list[pos + 1] else {
        return;
    };
    let gw = gs.set_width(&g.spec);
    // aligned leaders: first box starts at the next multiple of w
    let start = Scaled(((x.0 + w.0 - 1).div_euclid(w.0)) * w.0);
    let end = x + gw;
    let n = if end > start {
        (end - start).0 / w.0
    } else {
        0
    };
    let dot = fonts.get(f).char(46).map(|m| folio_layout::Glyph {
        font: f,
        ch: 46,
        width: m.width,
        height: m.height,
        depth: m.depth,
    });
    let Some(dot) = dot else { return };
    let pad = (w - dot.width).div_int(2);
    let mut repl: NodeList = Vec::new();
    repl.push(LNode::kern(start - x));
    for _ in 0..n {
        let b = hbox_to(
            vec![
                LNode::kern(pad),
                LNode::Glyph(dot),
                LNode::glue(Glue::fil()),
            ],
            w,
        );
        repl.push(b.into_hlist());
    }
    let used = (start - x) + Scaled(w.0 * n);
    repl.push(LNode::kern(gw - used));
    line.list.splice(pos..=pos + 1, repl);
    let _ = GlueKind::Normal;
}

impl Engine<'_> {
    /// A preamble setting of `name` (`\setlength` or register syntax), last one wins.
    pub(crate) fn preamble_length(&mut self, name: &str) -> Option<Glue> {
        let v = self
            .doc
            .settings
            .lengths
            .iter()
            .rev()
            .find(|(n, _, add)| n == name && !add)
            .map(|(_, v, _)| v.0.clone())?;
        Some(self.glue_of(&v))
    }

    /// The document's `\parskip` when parskip.sty adjusts for it (v2: a non-zero
    /// `\parskip`), else zero (§5.8).
    pub(crate) fn parskip_pkg(&self) -> Glue {
        if !self.doc.settings.parskip {
            return Glue::ZERO;
        }
        let ps = self.stack[0]
            .lengths
            .get("parskip")
            .copied()
            .unwrap_or(Glue::ZERO);
        if ps.width > Scaled::ZERO {
            ps
        } else {
            Glue::ZERO
        }
    }

    /// The list parameters of `depth`: the class's, with a class or package's preamble
    /// `\topsep`, `\itemsep`, `\parsep`, `\partopsep` at the first level (§5.8).
    /// The parameters a `\list` at `depth` sets through `\@list<depth>`: at the first
    /// level these are the class's `\@listI` (its module's list skips, or a document's
    /// `\def\@listI`), not the `\topsep`/`\itemsep`/`\parsep` assigned in the preamble
    /// (a style's `\itemsep 2pt`), which the class's `\normalsize` (`\let\@listi\@listI`)
    /// resets; unless `\normalsize` was redefined without that (neurips, iclr), when
    /// they and the style's `\def\@listi` stay (SPEC §5.8). Trivlists (theorems,
    /// `center`) use [`Self::list_params_at`]: the current, global values.
    pub(crate) fn list_params_of_list(&mut self, depth: u8) -> class::ListParams {
        // the standard classes and the native class modules end `\normalsize` with
        // `\let\@listi\@listI`; other classes (beamer, the book families) keep the
        // preamble's skips as before
        let keeps = self.doc.settings.normalsize_keeps_listi || !self.standard_lists();
        self.list_skips(depth, keeps)
    }

    /// The class is a standard one or has a native module: its `\normalsize` resets
    /// `\@listi` to its `\@listI` (SPEC §5.8).
    pub(crate) fn standard_lists(&self) -> bool {
        matches!(
            self.doc.class.name.as_str(),
            "article" | "report" | "book" | "extarticle" | "extreport" | "extbook"
        ) || self.doc.settings.class_style.module.is_some()
    }

    /// [`Self::list_params_of_list`]; `keeps`: the preamble's first-level skips stay.
    /// natbib computes `\bibsep` from `\@listi` when it is loaded, which the styles
    /// that keep them load before assigning them: its default is the class's `\@listI`.
    pub(crate) fn list_skips(&mut self, depth: u8, keeps: bool) -> class::ListParams {
        if depth != 1 || keeps {
            let mut lp = self.list_params_at(depth);
            if depth == 1 {
                self.apply_list_def(&mut lp, "@listi");
            }
            return lp;
        }
        let saved = self.doc.settings.parskip;
        let mut lp = class::list_params(self.doc.class.size, 1);
        self.ams_list_params(&mut lp, 1);
        self.apply_list_def(&mut lp, "@listI");
        if saved {
            let ps = self.parskip_pkg();
            if ps.width > Scaled::ZERO {
                lp.top_sep = Glue::ZERO;
                lp.item_sep = Glue::ZERO;
                lp.par_top_sep = Glue::ZERO;
                lp.par_sep = ps;
            }
        }
        if let Some(g) = self.preamble_length("partopsep") {
            // \partopsep is not set by \@listI
            lp.par_top_sep = g;
        }
        lp
    }

    /// The `\topsep`/`\parsep`/`\itemsep`/`\partopsep` of a `\def\<list>{..}` (or a
    /// class module's `\@listI`) over `lp`.
    fn apply_list_def(&mut self, lp: &mut class::ListParams, list: &str) {
        for n in ["topsep", "parsep", "itemsep", "partopsep"] {
            let key = format!("{list}:{n}");
            let Some(v) = self
                .doc
                .settings
                .lengths
                .iter()
                .rev()
                .find(|(k, _, _)| *k == key)
                .map(|(_, v, _)| v.0.clone())
            else {
                continue;
            };
            let g = match v.strip_prefix('\\') {
                Some("topsep") => lp.top_sep,
                Some("parsep") => lp.par_sep,
                Some("itemsep") => lp.item_sep,
                Some(_) => lp.par_top_sep,
                None => self.glue_of(&v),
            };
            match n {
                "topsep" => lp.top_sep = g,
                "parsep" => lp.par_sep = g,
                "itemsep" => lp.item_sep = g,
                _ => lp.par_top_sep = g,
            }
        }
    }

    /// amsart/amsbook's lists (SPEC §5.7): `\@listI` has `\topsep\listisep`
    /// (`\smallskipamount`, a quarter of `.7\baselineskip plus .7\baselineskip`) and
    /// zero `\parsep`/`\itemsep`, `\@listii` and deeper zero skips; `\partopsep` is 0pt.
    fn ams_list_params(&self, lp: &mut class::ListParams, depth: u8) {
        if self.doc.class.family != crate::tree::ClassFamily::Ams {
            return;
        }
        lp.par_sep = Glue::ZERO;
        lp.item_sep = Glue::ZERO;
        lp.par_top_sep = Glue::ZERO;
        lp.top_sep = if depth == 1 {
            class::ams_skips(self.doc.class.size).0
        } else {
            Glue::ZERO
        };
    }

    pub(crate) fn list_params_at(&mut self, depth: u8) -> class::ListParams {
        let roman = ["", "i", "ii", "iii", "iv", "v", "vi"];
        let key = |n: &str| format!("@list{}:{n}", roman.get(usize::from(depth)).unwrap_or(&""));
        let has_def = depth >= 2
            && self
                .doc
                .settings
                .lengths
                .iter()
                .any(|(n, _, _)| n.starts_with(&key("")));
        if has_def {
            // a package's \@listii..: its assignments over the enclosing level's values
            let mut lp = self.list_params_at(depth - 1);
            lp.left_margin_em = class::list_params(self.doc.class.size, depth).left_margin_em;
            let mut vals: Vec<(String, String)> = Vec::new();
            for n in ["topsep", "parsep", "itemsep", "partopsep"] {
                if let Some(v) = self
                    .doc
                    .settings
                    .lengths
                    .iter()
                    .rev()
                    .find(|(k, _, _)| *k == key(n))
                    .map(|(_, v, _)| v.0.clone())
                {
                    vals.push((n.to_string(), v));
                }
            }
            let set = |lp: &mut class::ListParams, n: &str, g: Glue| match n {
                "topsep" => lp.top_sep = g,
                "parsep" => lp.par_sep = g,
                "itemsep" => lp.item_sep = g,
                _ => lp.par_top_sep = g,
            };
            for (n, v) in &vals {
                if !v.starts_with('\\') {
                    let g = self.glue_of(v);
                    set(&mut lp, n, g);
                }
            }
            for (n, v) in &vals {
                if let Some(r) = v.strip_prefix('\\') {
                    let g = match r {
                        "topsep" => lp.top_sep,
                        "parsep" => lp.par_sep,
                        "itemsep" => lp.item_sep,
                        _ => lp.par_top_sep,
                    };
                    set(&mut lp, n, g);
                }
            }
            return lp;
        }
        let mut lp = class::list_params(self.doc.class.size, depth);
        self.ams_list_params(&mut lp, depth);
        if self.doc.settings.parskip && depth <= 3 {
            // parskip.sty (v2, a non-zero \parskip): \@listi..\@listiii set \topsep and
            // \itemsep to 0pt, \parsep to \parskip; \partopsep is 0pt
            let ps = self.parskip_pkg();
            if ps.width > Scaled::ZERO {
                lp.top_sep = Glue::ZERO;
                lp.item_sep = Glue::ZERO;
                lp.par_top_sep = Glue::ZERO;
                lp.par_sep = ps;
            }
        }
        if depth == 1 {
            if let Some(g) = self.preamble_length("topsep") {
                lp.top_sep = g;
            }
            if let Some(g) = self.preamble_length("itemsep") {
                lp.item_sep = g;
            }
            if let Some(g) = self.preamble_length("parsep") {
                lp.par_sep = g;
            }
            if let Some(g) = self.preamble_length("partopsep") {
                lp.par_top_sep = g;
            }
        }
        lp
    }

    /// `\leftmargini`.. set in the preamble (§5.8), else the standard classes' values
    /// that depend on `twocolumn`: `\leftmargini` 2em (one column: 2.5em),
    /// `\leftmarginv` and `\leftmarginvi` .5em (1em).
    pub(crate) fn list_left_margin(&mut self, depth: u8) -> Option<Scaled> {
        if let Some(v) = self.preamble_left_margin(depth) {
            return Some(v);
        }
        if self.doc.class.name == "IEEEtran" {
            // IEEEtran's \leftmargini.. (quote, verse and other `\list`s; its IED
            // lists compute their own): 2em, 1em, 1.5em, 1.5em, 1em, 1em
            let tenths = match depth {
                1 => 20,
                3 | 4 => 15,
                _ => 10,
            };
            self.push_state();
            self.font_decl(FontDecl::Size(Size::Normal));
            let em = self.em();
            self.pop_state();
            return Some(em.xn_over_d(tenths, 10));
        }
        let standard = matches!(
            self.doc.class.name.as_str(),
            "article" | "report" | "book" | "extarticle" | "extreport" | "extbook"
        ) && self.doc.class.family == crate::tree::ClassFamily::Standard;
        if !(standard && self.doc.class.twocolumn) {
            return None;
        }
        let tenths = match depth {
            1 => 20,
            5 | 6 => 5,
            _ => return None,
        };
        self.push_state();
        self.font_decl(FontDecl::Size(Size::Normal));
        let em = self.em();
        self.pop_state();
        Some(em.xn_over_d(tenths, 10))
    }

    fn preamble_left_margin(&mut self, depth: u8) -> Option<Scaled> {
        let name = match depth {
            1 => "leftmargini",
            2 => "leftmarginii",
            3 => "leftmarginiii",
            4 => "leftmarginiv",
            5 => "leftmarginv",
            _ => return None,
        };
        let v = self
            .doc
            .settings
            .lengths
            .iter()
            .rev()
            .find(|(n, _, add)| n == name && !add)
            .map(|(_, v, _)| v.0.clone())?;
        // `\leftmargini\leftmargin`: resolve through the preamble value
        let v = match v.trim() {
            "\\leftmargin" => self.preamble_length("leftmargin").map(|g| g.width)?,
            other => {
                let other = other.to_string();
                self.dimen_of(&other)
            }
        };
        Some(v)
    }
}

/// The anchors in a float's material (for hypcap's float-top destinations).
fn float_dests(list: &[LNode], out: &mut Vec<String>) {
    for n in list {
        match n {
            LNode::Whatsit(w) => {
                if let folio_layout::Whatsit::Dest { name } = &**w {
                    out.push(name.clone());
                }
            }
            LNode::HList(b) | LNode::VList(b) => float_dests(&b.list, out),
            _ => {}
        }
    }
}

/// `\hss`-like glue: 0pt plus 1fil minus 1fil.
fn fil_ss() -> Glue {
    Glue::new(Scaled::ZERO, Scaled::pt(1), Scaled::pt(1)).fil_ss()
}
