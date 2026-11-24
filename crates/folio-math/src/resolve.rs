//! Resolution of deferred constructs (`\mathpalette`-style macros, arrays)
//! once the style is known. Each one reproduces the boxes its LaTeX
//! definition builds (cited per function).

// keep: Variable names follow TeX: The Program and the LaTeX sources.
#![allow(
    clippy::many_single_char_names,
    clippy::similar_names,
    clippy::too_many_lines,
    clippy::unused_self,
    clippy::match_on_vec_items
)]

use crate::build::simplify;
use crate::engine::{hpack_nat, hpack_to, kern, measure, vpack_nat, Engine};
use crate::mlist::{
    ArrayKind, ArraySpec, ColAlign, ColSep, Deferred, Field, Fill, Item, MList, Noad, NoadKind,
    StyleCode,
};
use crate::symbols::{Fam, MathChar};
use folio_layout::{BoxNode, Glue, Node, NodeList, Rule, Scaled};
use std::sync::Arc;

/// `round_decimals` of a single-digit-ish decimal, e.g. `.6` → 39322.
fn frac(digits: &str) -> i32 {
    folio_layout::scaled::round_decimals(digits)
}

/// TeX's `<factor><internal dimen>` (`scan_dimen` with an internal unit):
/// `int·v + xn_over_d(v, f, 65536)`.
pub(crate) fn times(int: i32, f: i32, v: Scaled) -> Scaled {
    Scaled(int * v.0 + v.xn_over_d(f, 65536).0)
}

impl Engine<'_, '_> {
    /// Replaces a deferred construct by ordinary items, in the current style.
    pub(crate) fn resolve(&mut self, d: Deferred) -> Vec<Item> {
        match d {
            Deferred::Phantom { content, h, v } => {
                // keep: \finph@nt: \setbox\tw@\null, copy the selected dimensions
                let b = self.styled_box(content);
                let ph = BoxNode {
                    width: if h { b.width } else { Scaled::ZERO },
                    height: if v { b.height } else { Scaled::ZERO },
                    depth: if v { b.depth } else { Scaled::ZERO },
                    ..BoxNode::default()
                };
                vec![ord_box(Node::HList(Arc::new(ph)))]
            }
            Deferred::Smash { content, top, bot } => {
                let mut b = self.styled_box(content);
                if top {
                    b.height = Scaled::ZERO;
                }
                if bot {
                    b.depth = Scaled::ZERO;
                }
                vec![ord_box(Node::HList(Arc::new(b)))]
            }
            Deferred::Root {
                index,
                radicand,
                left,
                up,
            } => {
                // keep: amsmath's \root opens a \bgroup: the kerns and boxes are one
                // ord box (kept whole at a line break)
                let l = self.root(index, radicand, left, up);
                vec![Item::noad(NoadKind::Ord, Field::MList(l))]
            }
            Deferred::Big { delim, size, kind } => {
                let b = self.big(delim, size);
                vec![Item::noad(kind, Field::Box(Node::HList(Arc::new(b))))]
            }
            Deferred::Array(spec) => self.array(*spec),
            Deferred::Boxed(l) => vec![ord_box(self.fbox(l))],
            Deferred::Lap { content, align } => {
                let b = self.styled_box(content);
                let mut list = Vec::new();
                if align <= 1 {
                    list.push(Node::glue(crate::MathParams::ss_glue()));
                }
                list.push(Node::HList(Arc::new(b)));
                if align >= 1 {
                    list.push(Node::glue(crate::MathParams::ss_glue()));
                }
                vec![ord_box(Node::HList(Arc::new(hpack_to(list, Scaled::ZERO))))]
            }
            Deferred::Bold(l) => {
                let l = bold(self.fonts, l);
                let b = self.styled_box_plain(l);
                vec![ord_box(Node::HList(Arc::new(b)))]
            }
            Deferred::Pmb(l) => {
                // keep: \setbox8\hbox{$#1{#2}$}, \pmbraise@ = wd of $#1\mkern.5mu$,
                // \mkern-.8mu\copy8\kern-\wd8\mkern.4mu\raise\pmbraise@\copy8
                // \kern-\wd8\mkern.4mu\box8
                let b = self.styled_box(l);
                let raise =
                    crate::engine::math_glue(&Glue::fixed(Scaled(frac("5"))), self.cur_mu).width;
                let w = b.width;
                let mut raised = b.clone();
                raised.shift = -raise;
                vec![
                    Item::MuKern(-Scaled(frac("8"))),
                    ord_box(Node::HList(Arc::new(b.clone()))),
                    Item::Node(Node::kern(-w)),
                    Item::MuKern(Scaled(frac("4"))),
                    ord_box(Node::HList(Arc::new(raised))),
                    Item::Node(Node::kern(-w)),
                    Item::MuKern(Scaled(frac("4"))),
                    ord_box(Node::HList(Arc::new(b))),
                ]
            }
            Deferred::NestedAccent { codes, nucleus } => self.nested_accent(codes, nucleus),
            Deferred::OverArrow {
                content,
                fill,
                under,
            } => vec![ord_box(self.over_arrow(content, fill, under))],
            Deferred::XArrow {
                fill,
                above,
                below,
                mu,
            } => vec![self.x_arrow(fill, above, below, mu)],
            Deferred::Dots { content, n } => vec![self.dddot(content, n)],
            Deferred::Sideset {
                pre,
                post,
                op,
                limits,
            } => self.sideset(pre, post, op, limits),
            Deferred::Brace { content, over } => vec![ord_box(self.brace(content, over))],
            Deferred::Overlay { which } => vec![ord_box(self.overlay(which))],
            Deferred::Vdots => vec![ord_box(self.vdots())],
        }
    }

    /// amsmath's `\macc@nested`/`\macc@a` for the current style.
    fn nested_accent(&mut self, codes: Vec<MathChar>, nucleus: MList) -> Vec<Item> {
        let st = self.cur_style;
        // keep: \macc@skewchar: \mathchar"71xx with xx the \skewchar of \textfont1
        let skew = self
            .fonts
            .font(Fam::MI, crate::Size::Text)
            .map_or(127, |f| self.store.get(f).skew_char);
        let sk = MathChar {
            class: 7,
            fam: Fam::MI,
            ch: u8::try_from(skew).unwrap_or(127),
        };
        let hbox = |e: &mut Self, mut l: MList| {
            l.insert(0, Item::Style(st));
            let h = e.sub_mlist(l, StyleCode::T);
            hpack_nat(h)
        };
        // keep: \setbox\z@\hbox{$#1#2\@empty{}\macc@skewchar$}
        let mut l0 = nucleus.clone();
        l0.push(Item::noad(NoadKind::Ord, Field::MList(Vec::new())));
        l0.push(Item::noad(NoadKind::Ord, Field::Char(sk)));
        let b0 = hbox(self, l0);
        // keep: \setbox\tw@\hbox{$#1#2\@empty\macc@skewchar$}
        let mut l2 = nucleus.clone();
        l2.push(Item::noad(NoadKind::Ord, Field::Char(sk)));
        let b2 = hbox(self, l2);
        let kerna = (b2.width - b0.width).mul_int(2);
        // keep: \setbox4\hbox{$#1#2\acc@check\@empty$}
        let b4 = hbox(self, nucleus.clone());
        self.set_style(st);
        let b1 = BoxNode {
            width: b4.width,
            height: b4.height,
            depth: b4.depth,
            ..BoxNode::default()
        };
        let kernb = b4.width;
        let mut codes = codes.into_iter().rev();
        let inner_code = codes.next().unwrap_or(MathChar {
            class: 0,
            fam: Fam::RM,
            ch: 0x5E,
        });
        let mut noad = Noad::new(
            NoadKind::Accent(inner_code),
            Field::MList(vec![
                ord_box(Node::HList(Arc::new(b1))),
                Item::Node(Node::kern(kerna)),
            ]),
        );
        for code in codes {
            noad = Noad::new(
                NoadKind::Accent(code),
                Field::MList(vec![
                    Item::Style(st),
                    Item::Style(st),
                    Item::Noad(Box::new(noad)),
                ]),
            );
        }
        let mut out = vec![
            Item::Style(st),
            Item::Noad(Box::new(noad)),
            Item::Node(Node::kern(-(kerna + kernb))),
        ];
        out.extend(nucleus);
        out
    }

    /// `\hbox{$\m@th#1{#2}$}` with `#1` the current style.
    fn styled_box(&mut self, content: MList) -> BoxNode {
        let st = self.cur_style;
        let l = vec![Item::Noad(Box::new(Noad::new(
            NoadKind::Ord,
            simplify(content),
        )))];
        let h = self.sub_mlist(l, st);
        hpack_nat(h)
    }

    /// `\hbox{$\m@th#1#2$}` (no group around `#2`).
    fn styled_box_plain(&mut self, content: MList) -> BoxNode {
        let st = self.cur_style;
        let h = self.sub_mlist(content, st);
        hpack_nat(h)
    }

    /// amsmath's `\root..\of` (`\r@@t`): `\mkern-\leftroot@ mu\mkern5mu
    /// \raise.6\dimen@\copy\rootbox\mkern-10mu\mkern\leftroot@ mu\boxz@`.
    fn root(&mut self, index: MList, radicand: MList, left: i32, up: i32) -> Vec<Item> {
        let st = self.cur_style;
        // keep: \setbox\rootbox\hbox{$\m@th\scriptscriptstyle{#1}$}
        let mut l = vec![Item::Style(StyleCode::SS)];
        l.push(Item::Noad(Box::new(Noad::new(
            NoadKind::Ord,
            simplify(index),
        ))));
        let rootbox = hpack_nat(self.sub_mlist(l, StyleCode::T));
        // keep: \setboxz@h{$\m@th#1\sqrtsign{#2}$}
        let rad = Item::Noad(Box::new(Noad::new(
            NoadKind::Radical(match self.fonts.symbols.package("sqrtsign") {
                Some(crate::setup::Entry {
                    def: crate::Def::Radical(d),
                    ..
                }) => d,
                _ => crate::DelimCode {
                    class: 0,
                    small_fam: Fam::SY,
                    small_ch: 0x70,
                    large_fam: Fam::EX,
                    large_ch: 0x70,
                },
            }),
            simplify(radicand),
        )));
        let box0 = hpack_nat(self.sub_mlist(vec![rad], st));
        self.set_style(st);
        let mut dimen = box0.height - box0.depth;
        // keep: \setbox\@ne\hbox{$\m@th#1\mskip\uproot@ mu$}\advance\dimen@ by1.667\wd\@ne
        let w1 = crate::engine::math_glue(&Glue::fixed(Scaled(up * 65536)), self.cur_mu).width;
        dimen += times(1, frac("667"), w1);
        let mu = |n: i32| Scaled(n * 65536);
        // keep: amsmath: \mkern5mu\raise.6\dimen@ .. \mkern-10mu (txfonts: 6mu, .68, -9mu)
        let (before, raise, after) =
            self.fonts
                .config
                .setup
                .and_then(|s| s.root)
                .unwrap_or((mu(5), frac("6"), mu(-10)));
        let mut rb = rootbox;
        rb.shift = -times(0, raise, dimen);
        vec![
            Item::MuKern(mu(-left)),
            Item::MuKern(before),
            ord_box(Node::HList(Arc::new(rb))),
            Item::MuKern(after),
            Item::MuKern(mu(left)),
            ord_box(Node::HList(Arc::new(box0))),
        ]
    }

    /// `\big` and friends. amsmath: `\@mathmeasure\z@{\nulldelimiterspace\z@}
    /// {\left#2\vcenter to#1\big@size{}\right.}`; the kernel:
    /// `\hbox{$\left#1\vbox to8.5\p@{}\right.\n@space$}`.
    fn big(&mut self, delim: crate::DelimCode, size: i32) -> BoxNode {
        let save_style = self.cur_style;
        let save_null = self.params.null_delimiter_space;
        self.params.null_delimiter_space = Scaled::ZERO;
        let mid = if size > 0 {
            // keep: \big@size = 1.2\ht\Mathstrutbox@ + 1.2\dp\Mathstrutbox@
            // \resetMathstrut@: the `(` of \mathcode`\( in its \textfont
            let pc = self.fonts.symbols.mathcode('(');
            let paren = self
                .fonts
                .font(pc.fam, crate::Size::Text)
                .and_then(|f| self.store.get(f).char(u16::from(pc.ch)).copied());
            let (h, d) = paren.map_or((Scaled::ZERO, Scaled::ZERO), |m| (m.height, m.depth));
            let big = times(1, frac("2"), h) + times(1, frac("2"), d);
            let target = times(size / 65536, size % 65536, big);
            let v = BoxNode {
                height: target,
                ..BoxNode::default()
            };
            Item::noad(NoadKind::Vcenter, Field::Box(Node::VList(Arc::new(v))))
        } else {
            let v = BoxNode {
                height: Scaled(-size),
                ..BoxNode::default()
            };
            ord_box(Node::VList(Arc::new(v)))
        };
        let l = vec![
            Item::noad(NoadKind::Left(delim), Field::Empty),
            mid,
            Item::noad(
                NoadKind::Right {
                    delim: crate::DelimCode::NULL,
                    middle: false,
                },
                Field::Empty,
            ),
        ];
        let inner = vec![Item::noad(NoadKind::Inner, Field::MList(l))];
        let h = self.sub_mlist(inner, StyleCode::T);
        self.params.null_delimiter_space = save_null;
        self.set_style(save_style);
        hpack_nat(h)
    }

    /// `\fbox{$\displaystyle#1$}` (`\boxed`): `\fboxsep` 3pt, `\fboxrule` .4pt.
    fn fbox(&mut self, l: MList) -> Node {
        let st = self.cur_style;
        let mut list = vec![Item::Style(StyleCode::D)];
        list.extend(l);
        let inner = self.sub_mlist(list, StyleCode::T);
        self.set_style(st);
        let sep = Scaled::pt(3);
        let rule = Scaled::from_decimal(0, "4");
        // keep: \setbox\@tempboxa\hbox{\kern\fboxsep{#1}\kern\fboxsep}
        let mut tb = vec![
            Node::kern(sep),
            Node::HList(Arc::new(hpack_nat(inner))),
            Node::kern(sep),
        ];
        let tempbox = hpack_nat(std::mem::take(&mut tb));
        let lower = rule + sep + tempbox.depth;
        let vr = || {
            Node::Rule(Rule {
                width: Some(rule),
                height: None,
                depth: None,
            })
        };
        let middle_v = vpack_nat(vec![
            Node::glue(Glue::fixed(sep)),
            Node::HList(Arc::new(tempbox)),
            Node::glue(Glue::fixed(sep)),
        ]);
        let mid = hpack_nat(vec![vr(), Node::VList(Arc::new(middle_v)), vr()]);
        let hr = || {
            Node::Rule(Rule {
                width: None,
                height: Some(rule),
                depth: Some(Scaled::ZERO),
            })
        };
        let v = vpack_nat(vec![hr(), Node::HList(Arc::new(mid)), hr()]);
        let mut lowered = hpack_nat(vec![Node::VList(Arc::new(v))]);
        lowered.shift = lower;
        Node::HList(Arc::new(hpack_nat(vec![Node::HList(Arc::new(lowered))])))
    }

    /// amsmath's `\arrowfill@#1#2#3#4` in style `st`, set to width `to`
    /// (natural if `None`): `$\thickmuskip0mu\medmuskip\thickmuskip
    /// \thinmuskip\thickmuskip#4#1\mkern-7mu\cleaders\hbox{$#4\mkern-2mu#2
    /// \mkern-2mu$}\hfill\mkern-7mu#3$`, the `\cleaders` expanded into boxes
    /// as `hlist_out` places them (§626).
    fn arrow_fill(&mut self, fill: Fill, st: StyleCode, to: Option<Scaled>) -> BoxNode {
        let syms = self.fonts.symbols;
        let sym = |name: &str| match syms.command(name) {
            Some(crate::Def::Sym(m)) => m,
            Some(crate::Def::Delim(d)) => d.as_char(),
            _ => MathChar {
                class: 3,
                fam: Fam::SY,
                ch: 0,
            },
        };
        let relbar = |double: bool| -> Item {
            if double {
                Item::noad(NoadKind::Rel, Field::Char(syms.mathcode('=')))
            } else {
                let minus = syms.mathcode('-');
                let sm = Item::Deferred(Box::new(Deferred::Smash {
                    content: vec![Item::noad(NoadKind::Bin, Field::Char(minus))],
                    top: true,
                    bot: true,
                }));
                Item::noad(NoadKind::Rel, Field::MList(vec![sm]))
            }
        };
        let rel = |name: &str| Item::noad(NoadKind::Rel, Field::Char(sym(name)));
        let double = matches!(
            fill,
            Fill::DoubleRight | Fill::DoubleLeft | Fill::DoubleLeftRight
        );
        let (a, c) = match fill {
            Fill::Right => (relbar(false), rel("rightarrow")),
            Fill::Left => (rel("leftarrow"), relbar(false)),
            Fill::LeftRight => (rel("leftarrow"), rel("rightarrow")),
            Fill::DoubleRight => (relbar(true), rel("Rightarrow")),
            Fill::DoubleLeft => (rel("Leftarrow"), relbar(true)),
            Fill::DoubleLeftRight => (rel("Leftarrow"), rel("Rightarrow")),
        };
        let save = (
            self.params.thin_mu_skip,
            self.params.med_mu_skip,
            self.params.thick_mu_skip,
        );
        self.params.thin_mu_skip = Glue::ZERO;
        self.params.med_mu_skip = Glue::ZERO;
        self.params.thick_mu_skip = Glue::ZERO;
        let mu7 = Scaled(7 * 65536);
        let p1 = self.sub_mlist(vec![Item::Style(st), a, Item::MuKern(-mu7)], StyleCode::T);
        let p2 = self.sub_mlist(vec![Item::Style(st), Item::MuKern(-mu7), c], StyleCode::T);
        let mu2 = Scaled(2 * 65536);
        let lb = hpack_nat(self.sub_mlist(
            vec![
                Item::Style(st),
                Item::MuKern(-mu2),
                relbar(double),
                Item::MuKern(-mu2),
            ],
            StyleCode::T,
        ));
        (
            self.params.thin_mu_skip,
            self.params.med_mu_skip,
            self.params.thick_mu_skip,
        ) = save;
        let nat = measure(&p1).0 + measure(&p2).0;
        let w = to.unwrap_or(nat);
        let space = (w - nat).max(Scaled::ZERO);
        let mut list = p1;
        list.extend(cleaders(&lb, space));
        list.extend(p2);
        hpack_to(list, w)
    }

    /// amsmath's `\overarrow@`/`\underarrow@`.
    fn over_arrow(&mut self, content: MList, fill: Fill, under: bool) -> Node {
        let st = self.cur_style;
        let mut l = vec![Item::Style(st)];
        l.extend(content);
        let c = hpack_nat(self.sub_mlist(l, StyleCode::T));
        self.set_style(st);
        let natural = self.arrow_fill(fill, st, None).width;
        self.set_style(st);
        let w = natural.max(c.width);
        let arrow = self.arrow_fill(fill, st, Some(w));
        self.set_style(st);
        let row = hpack_to(
            vec![
                Node::glue(Glue::fil()),
                Node::HList(Arc::new(c)),
                Node::glue(Glue::fil()),
            ],
            w,
        );
        if under {
            // keep: \vtop{\ialign{##\crcr$\hfil#2#3\hfil$\crcr
            //   \noalign{\nointerlineskip\kern1.3\ex@}#1#2\crcr}}
            let ex = ex_at(self.fonts.sizes[0]);
            let first_h = row.height;
            let v = vpack_nat(vec![
                Node::HList(Arc::new(row)),
                kern(times(1, frac("3"), ex)),
                Node::HList(Arc::new(arrow)),
            ]);
            let total = v.height + v.depth;
            let mut v = v;
            v.height = first_h;
            v.depth = total - first_h;
            Node::VList(Arc::new(v))
        } else {
            Node::VList(Arc::new(vpack_nat(vec![
                Node::HList(Arc::new(arrow)),
                Node::HList(Arc::new(row)),
            ])))
        }
    }

    /// amsmath's `\ext@arrow#1#2#3#4#5#6#7`.
    fn x_arrow(&mut self, fill: Fill, above: MList, below: MList, mu: [i32; 4]) -> Item {
        let st = self.cur_style;
        let m = |n: i32| Item::MuKern(Scaled(n * 65536));
        let label = |e: &mut Self, l: &MList| -> BoxNode {
            // keep: \hbox{$\scriptstyle\mkern#3mu{#6}\mkern#4mu$}
            let v = vec![
                Item::Style(StyleCode::S),
                m(mu[2]),
                Item::noad(NoadKind::Ord, simplify(l.clone())),
                m(mu[3]),
            ];
            hpack_nat(e.sub_mlist(v, StyleCode::T))
        };
        let wb = label(self, &below).width;
        let wa = label(self, &above).width;
        let natural = self.arrow_fill(fill, StyleCode::D, None).width;
        let w = natural.max(wa).max(wb);
        let arrow = self.arrow_fill(fill, StyleCode::D, Some(w));
        self.set_style(st);
        let script = |l: MList| -> Field {
            let mut v = MList::new();
            if mu[0] != 0 {
                v.push(m(mu[0]));
            }
            v.extend(l);
            if mu[1] != 0 {
                v.push(m(mu[1]));
            }
            simplify(v)
        };
        let mut op = Noad::new(
            NoadKind::Op(crate::Limits::Limits),
            Field::Box(Node::HList(Arc::new(arrow))),
        );
        if !above.is_empty() {
            op.sup = script(above);
        }
        if !below.is_empty() {
            op.sub = script(below);
        }
        Item::Noad(Box::new(op))
    }

    /// amsmath's `\sideset`: `\@mathmeasure\z@\displaystyle{#3}`, a phantom
    /// box of its height and depth carrying `#1`'s scripts, `#3\nolimits#2`,
    /// then `\hbox to\dimen@{}\mathop{\kern-\dimen@\box4\box6}`.
    fn sideset(&mut self, pre: MList, post: MList, op: MList, limits: (Field, Field)) -> Vec<Item> {
        let st = self.cur_style;
        let measure_d = |e: &mut Self, l: MList| -> BoxNode {
            let mut v = vec![Item::Style(StyleCode::D)];
            v.extend(l);
            hpack_nat(e.sub_mlist(v, StyleCode::T))
        };
        let b0 = measure_d(self, vec![Item::noad(NoadKind::Ord, simplify(op.clone()))]);
        let ph = BoxNode {
            height: b0.height,
            depth: b0.depth,
            ..BoxNode::default()
        };
        // keep: `\copy\tw@#1`: #1's scripts attach to the phantom box
        let attach = |mut base: Noad, l: MList| -> MList {
            let mut out = Vec::new();
            for it in l {
                match it {
                    Item::Noad(n)
                        if n.nucleus.is_empty() && base.sup.is_empty() && base.sub.is_empty() =>
                    {
                        base.sup = n.sup;
                        base.sub = n.sub;
                    }
                    other => out.push(other),
                }
            }
            let mut v = vec![Item::Noad(Box::new(base))];
            v.extend(out);
            v
        };
        let b4 = measure_d(
            self,
            attach(
                Noad::new(NoadKind::Ord, Field::Box(Node::HList(Arc::new(ph)))),
                pre,
            ),
        );
        let mut op_items = op;
        let base = match op_items.pop() {
            Some(Item::Noad(n)) => {
                let mut n = *n;
                if let NoadKind::Op(_) = n.kind {
                    n.kind = NoadKind::Op(crate::Limits::NoLimits);
                }
                n
            }
            Some(other) => {
                op_items.push(other);
                Noad::new(NoadKind::Ord, Field::Empty)
            }
            None => Noad::new(NoadKind::Ord, Field::Empty),
        };
        op_items.extend(attach(base, post));
        let b6 = measure_d(self, op_items);
        self.set_style(st);
        let dimen = b4.width + b0.width - b6.width;
        let mut res = Noad::new(
            NoadKind::Op(crate::Limits::Normal),
            Field::MList(vec![
                Item::Node(Node::kern(-dimen)),
                ord_box(Node::HList(Arc::new(b4))),
                ord_box(Node::HList(Arc::new(b6))),
            ]),
        );
        res.sup = limits.0;
        res.sub = limits.1;
        vec![
            ord_box(Node::HList(Arc::new(BoxNode {
                width: dimen,
                ..BoxNode::default()
            }))),
            Item::Noad(Box::new(res)),
        ]
    }

    /// amsmath's `\dddot`: `{\mathop{\kern\z@#1}\limits^{\vbox to-1.4\ex@
    /// {\kern-\tw@\ex@\hbox{\,\normalfont...}\vss}}}`.
    fn dddot(&mut self, content: MList, n: u8) -> Item {
        let ex = ex_at(self.fonts.sizes[0]);
        let f = self.fonts.text_fonts[0];
        let quad = self.store.get(f).quad();
        let mut h = vec![Node::kern(times(0, frac("1667"), quad))];
        for _ in 0..n {
            h.push(self.glyph(f, b'.'));
        }
        let hb = hpack_nat(h);
        let v = folio_layout::vpack(
            vec![
                Node::kern(-ex.mul_int(2)),
                Node::HList(Arc::new(hb)),
                Node::glue(crate::MathParams::ss_glue()),
            ],
            folio_layout::PackSpec::Exactly(-times(1, frac("4"), ex)),
            Scaled::MAX_DIMEN,
            &folio_layout::PackParams {
                badness: i32::MAX,
                fuzz: Scaled::MAX_DIMEN,
                overfull_rule: Scaled::ZERO,
            },
        )
        .node;
        let mut nuc = vec![Item::Node(Node::kern(Scaled::ZERO))];
        nuc.extend(content);
        let mut op = Noad::new(NoadKind::Op(crate::Limits::Limits), Field::MList(nuc));
        op.sup = Field::Box(Node::VList(Arc::new(v)));
        Item::Noad(Box::new(op))
    }

    /// `\overbrace`/`\underbrace` (fontmath.ltx), with the `\hfill` leaders
    /// of `\downbracefill`/`\upbracefill` made explicit as rules.
    fn brace(&mut self, content: MList, over: bool) -> Node {
        let st = self.cur_style;
        let mut l = vec![Item::Style(StyleCode::D)];
        l.push(Item::Noad(Box::new(Noad::new(
            NoadKind::Ord,
            simplify(content),
        ))));
        let c = hpack_nat(self.sub_mlist(l, StyleCode::T));
        self.set_style(st);
        let w = c.width;
        let ex = self.fonts.font(Fam::EX, crate::Size::Text);
        let Some(f) = ex else {
            return Node::HList(Arc::new(c));
        };
        let chars: [u8; 4] = if over {
            [0x7A, 0x7D, 0x7C, 0x7B] // keep: braceld braceru bracelu bracerd
        } else {
            [0x7C, 0x7B, 0x7A, 0x7D] // keep: bracelu bracerd braceld braceru
        };
        let ld = self.glyph(f, 0x7A);
        let ht = match &ld {
            Node::Glyph(g) => g.height,
            _ => Scaled::ZERO,
        };
        let gl: Vec<Node> = chars.iter().map(|&ch| self.glyph(f, ch)).collect();
        let fixed: Scaled = gl.iter().map(Node::width).sum();
        let rest = w - fixed;
        let r1 = Scaled(crate::engine::half(rest.0));
        let r2 = rest - r1;
        let rule = |wd: Scaled| {
            Node::Rule(Rule {
                width: Some(wd.max(Scaled::ZERO)),
                height: Some(ht),
                depth: Some(Scaled::ZERO),
            })
        };
        let mut gl = gl.into_iter();
        let mut row = Vec::new();
        row.extend(gl.next());
        row.push(rule(r1));
        row.extend(gl.next());
        row.extend(gl.next());
        row.push(rule(r2));
        row.extend(gl.next());
        let brace_row = hpack_to(row, w);
        let k = kern(Scaled::pt(3));
        if over {
            let v = vpack_nat(vec![
                k.clone(),
                Node::HList(Arc::new(brace_row)),
                k,
                Node::HList(Arc::new(c)),
            ]);
            Node::VList(Arc::new(v))
        } else {
            // keep: \vtop: height of the first box
            let first_h = c.height;
            let v = vpack_nat(vec![
                Node::HList(Arc::new(c)),
                k.clone(),
                Node::HList(Arc::new(brace_row)),
                k,
            ]);
            let total = v.height + v.depth;
            let mut v = v;
            v.height = first_h;
            v.depth = total - first_h;
            Node::VList(Arc::new(v))
        }
    }

    /// The kernel's `\cong` (`\@vereq`) and `\notin` (`\c@ncel`).
    fn overlay(&mut self, which: u8) -> Node {
        let st = self.cur_style;
        let syms = self.fonts.symbols;
        let sym = |e: &mut Self, name: &str, kind: NoadKind| -> MList {
            let m = match syms.command(name) {
                Some(crate::Def::Sym(m)) => m,
                _ => MathChar {
                    class: 0,
                    fam: Fam::RM,
                    ch: b'?',
                },
            };
            let _ = e;
            vec![Item::noad(kind, Field::Char(m))]
        };
        if which == 0 {
            // keep: \lower.5\p@\vbox{\lineskiplimit\maxdimen\lineskip-.5\p@
            //   \ialign{$\m@th#1\hfil##\hfil$\crcr#2\crcr=\crcr}}
            let a = sym(self, "sim", NoadKind::Rel);
            let eq = vec![Item::noad(NoadKind::Rel, Field::Char(syms.mathcode('=')))];
            let ha = self.sub_mlist(a, st);
            let hb = self.sub_mlist(eq, st);
            let w = measure(&ha).0.max(measure(&hb).0);
            let row = |h: NodeList| {
                let mut l = vec![Node::glue(Glue::fil())];
                l.extend(h);
                l.push(Node::glue(Glue::fil()));
                hpack_to(l, w)
            };
            let r1 = row(ha);
            let r2 = row(hb);
            let v = vpack_nat(vec![
                Node::HList(Arc::new(r1)),
                Node::glue(Glue::fixed(-Scaled::from_decimal(0, "5"))),
                Node::HList(Arc::new(r2)),
            ]);
            let mut v = v;
            v.shift = Scaled::from_decimal(0, "5");
            Node::VList(Arc::new(v))
        } else {
            // keep: \ooalign{$\hfil#1\mkern1mu/\hfil$\crcr$#1#2$}
            let slash = syms.mathcode('/');
            let mut l1 = vec![Item::MuKern(Scaled(65536))];
            l1.push(Item::noad(NoadKind::Ord, Field::Char(slash)));
            let h1 = self.sub_mlist(l1, st);
            let inn = sym(self, "in", NoadKind::Rel);
            let h2 = self.sub_mlist(inn, st);
            let w = measure(&h1).0.max(measure(&h2).0);
            let mut a = vec![Node::glue(Glue::fil())];
            a.extend(h1);
            a.push(Node::glue(Glue::fil()));
            let r1 = hpack_to(a, w);
            let r2 = hpack_to(h2, w);
            // keep: \vtop{\baselineskip\z@skip \lineskip.25ex \ialign..} with
            // \lineskiplimit-\maxdimen: always \baselineskip glue
            let g = Scaled::ZERO - r1.depth - r2.height;
            let first_h = r1.height;
            let v = vpack_nat(vec![
                Node::HList(Arc::new(r1)),
                Node::glue(Glue::fixed(g)),
                Node::HList(Arc::new(r2)),
            ]);
            let total = v.height + v.depth;
            let mut v = v;
            v.height = first_h;
            v.depth = total - first_h;
            Node::VList(Arc::new(v))
        }
    }

    /// `\vdots`: `\vbox{\baselineskip4\p@ \lineskiplimit\z@
    /// \kern6\p@\hbox{.}\hbox{.}\hbox{.}}`.
    fn vdots(&mut self) -> Node {
        let f = self.fonts.text_fonts[0];
        let dot = hpack_nat(vec![self.glyph(f, b'.')]);
        let mut v = folio_layout::VListBuilder::new();
        v.push(Node::kern(Scaled::pt(6)));
        for _ in 0..3 {
            v.append_box(
                dot.clone(),
                Glue::fixed(Scaled::pt(4)),
                self.params.line_skip,
                Scaled::ZERO,
            );
        }
        Node::VList(Arc::new(vpack_nat(v.finish())))
    }

    /// LaTeX's `array` and amsmath's `matrix`, `smallmatrix`, `\subarray`,
    /// `aligned`, `gathered`: an `\halign` in a `\vcenter` (or `\vtop`,
    /// `\vbox`).
    fn array(&mut self, spec: ArraySpec) -> Vec<Item> {
        let st = self.cur_style;
        let ncols = spec
            .rows
            .iter()
            .map(Vec::len)
            .max()
            .unwrap_or(0)
            .max(spec.cols.len().min(1));
        let col_align = |k: usize| -> ColAlign {
            spec.cols
                .get(k)
                .or_else(|| spec.cols.last())
                .copied()
                .unwrap_or(ColAlign::Center)
        };
        let colsep = self.params.array_col_sep;
        let quad = self.store.get(self.fonts.text_fonts[0]).quad();
        // keep: strut of the first column (\@arstrut / \strut@)
        let (strut_h, strut_d) = match spec.kind {
            ArrayKind::Array => {
                let s = spec.stretch;
                (
                    times(s / 65536, s % 65536, self.params.strut_height),
                    times(s / 65536, s % 65536, self.params.strut_depth),
                )
            }
            ArrayKind::Aligned | ArrayKind::AlignedAt | ArrayKind::Gathered => {
                (self.params.strut_height, self.params.strut_depth)
            }
            ArrayKind::Small | ArrayKind::Sub => (Scaled::ZERO, Scaled::ZERO),
        };
        let mut cells: Vec<Vec<(NodeList, Scaled, Scaled, Scaled)>> = Vec::new();
        for row in spec.rows {
            let mut r = Vec::new();
            for (k, cell) in row.into_iter().enumerate() {
                let h = self.sub_mlist(cell, StyleCode::T);
                let mut list: NodeList = Vec::new();
                let align = col_align(k);
                match spec.kind {
                    ArrayKind::Array => {
                        // keep: \hskip\arraycolsep\hfil$##$\hfil\hskip\arraycolsep
                        match spec.seps.get(k) {
                            Some(ColSep::At(m)) if k == 0 => list.extend(m.iter().cloned()),
                            Some(ColSep::At(_)) => {}
                            _ => list.push(Node::glue(Glue::fixed(colsep))),
                        }
                        if matches!(align, ColAlign::Center | ColAlign::Right) {
                            list.push(Node::glue(Glue::fil()));
                        }
                        list.extend(h);
                        if matches!(align, ColAlign::Center | ColAlign::Left) {
                            list.push(Node::glue(Glue::fil()));
                        }
                        match spec.seps.get(k + 1) {
                            Some(ColSep::At(m)) => list.extend(m.iter().cloned()),
                            _ => list.push(Node::glue(Glue::fixed(colsep))),
                        }
                    }
                    ArrayKind::Small => {
                        // keep: \hfil$\scriptstyle##$\hfil&&\thickspace\hfil$..$\hfil
                        if k > 0 {
                            list.push(Node::kern(times(0, frac("2777"), quad)));
                        }
                        list.push(Node::glue(Glue::fil()));
                        list.extend(h);
                        list.push(Node::glue(Glue::fil()));
                    }
                    ArrayKind::Sub => {
                        if matches!(align, ColAlign::Center) {
                            list.push(Node::glue(Glue::fil()));
                        }
                        list.extend(h);
                        list.push(Node::glue(Glue::fil()));
                    }
                    ArrayKind::Aligned | ArrayKind::AlignedAt => {
                        if k % 2 == 0 {
                            list.push(Node::glue(Glue::fil()));
                            list.extend(h);
                        } else {
                            list.extend(h);
                            list.push(Node::glue(Glue::fil()));
                        }
                    }
                    ArrayKind::Gathered => {
                        list.push(Node::glue(Glue::fil()));
                        list.extend(h);
                        list.push(Node::glue(Glue::fil()));
                    }
                }
                let (w, mut ht, mut dp) = measure(&list);
                let strut_here = match spec.kind {
                    ArrayKind::Array => k == 0,
                    ArrayKind::Aligned | ArrayKind::AlignedAt => k % 2 == 0,
                    ArrayKind::Gathered => true,
                    _ => false,
                };
                if strut_here {
                    ht = ht.max(strut_h);
                    dp = dp.max(strut_d);
                }
                r.push((list, w, ht, dp));
            }
            cells.push(r);
        }
        self.set_style(st);
        let mut widths = vec![Scaled(i32::MIN); ncols];
        for r in &cells {
            for (k, c) in r.iter().enumerate() {
                if k < widths.len() {
                    widths[k] = widths[k].max(c.1);
                }
            }
        }
        for w in &mut widths {
            if w.0 == i32::MIN {
                *w = Scaled::ZERO;
            }
        }
        // keep: tabskip between pairs of aligned columns: \minalignsep
        let tab = |k: usize| -> Scaled {
            if spec.kind == ArrayKind::Aligned && k % 2 == 1 && k + 1 < ncols {
                Scaled::pt(10)
            } else {
                Scaled::ZERO
            }
        };
        // keep: array.sty `|`: \vline (\arrayrulewidth, \doublerulesep between doubled rules)
        let rule_w = Scaled::from_decimal(0, "4");
        let dbl_sep = Scaled::pt(2);
        let vrules = |k: usize| -> NodeList {
            let n = spec.vrules.get(k).copied().unwrap_or(0);
            let mut l = Vec::new();
            for i in 0..n {
                if i > 0 {
                    l.push(Node::glue(Glue::fixed(dbl_sep)));
                }
                l.push(Node::Rule(folio_layout::Rule {
                    width: Some(rule_w),
                    height: None,
                    depth: None,
                }));
            }
            l
        };
        let rules_w = |k: usize| -> Scaled {
            let n = i32::from(spec.vrules.get(k).copied().unwrap_or(0));
            if n == 0 {
                Scaled::ZERO
            } else {
                rule_w.mul_int(n) + dbl_sep.mul_int(n - 1)
            }
        };
        let total: Scaled = widths.iter().copied().sum::<Scaled>()
            + (0..ncols).map(tab).sum::<Scaled>()
            + (0..=ncols).map(rules_w).sum::<Scaled>();
        let hline = |v: &mut folio_layout::VListBuilder, n: u8| {
            for i in 0..n {
                if i > 0 {
                    v.push(Node::glue(Glue::fixed(dbl_sep)));
                }
                v.push(Node::Rule(folio_layout::Rule {
                    width: None,
                    height: Some(rule_w),
                    depth: Some(Scaled::ZERO),
                }));
            }
        };
        let (bs, ls, lsl) = match spec.kind {
            ArrayKind::Array => (Scaled::ZERO, Scaled::ZERO, self.params.line_skip_limit),
            ArrayKind::Small => {
                let ex = ex_at(self.fonts.sizes[0]);
                (
                    times(6, 0, ex),
                    times(1, frac("5"), ex),
                    times(1, frac("5"), ex),
                )
            }
            ArrayKind::Sub => {
                let bs =
                    self.mathsy(10, crate::Size::Script) + self.mathsy(12, crate::Size::Script);
                let drt = self
                    .fonts
                    .font(Fam::EX, crate::Size::Script)
                    .map_or(Scaled::ZERO, |f| self.store.get(f).param(8));
                (bs, drt.mul_int(3), drt.mul_int(3))
            }
            ArrayKind::Aligned | ArrayKind::AlignedAt | ArrayKind::Gathered => (
                self.params.baseline_skip.width + self.params.jot,
                self.params.line_skip.width + self.params.jot,
                self.params.line_skip_limit + self.params.jot,
            ),
        };
        let mut v = folio_layout::VListBuilder::new();
        let nrows = cells.len();
        for (ri, r) in cells.into_iter().enumerate() {
            hline(&mut v, spec.hlines.get(ri).copied().unwrap_or(0));
            let mut list = Vec::new();
            let mut ht = Scaled::ZERO;
            let mut dp = Scaled::ZERO;
            let ncells = r.len();
            for (k, (cl, _, h, d)) in r.into_iter().enumerate() {
                list.extend(vrules(k));
                let w = widths.get(k).copied().unwrap_or_default();
                let mut b = hpack_to(cl, w);
                b.height = h;
                b.depth = d;
                ht = ht.max(h);
                dp = dp.max(d);
                list.push(Node::HList(Arc::new(b)));
                let t = tab(k);
                if t != Scaled::ZERO {
                    list.push(Node::glue(Glue::fixed(t)));
                }
            }
            // keep: missing cells keep the rules aligned (\halign pads short rows)
            for k in ncells..if spec.vrules.is_empty() { 0 } else { ncols } {
                list.extend(vrules(k));
                list.push(Node::kern(widths.get(k).copied().unwrap_or_default()));
            }
            list.extend(vrules(ncols));
            if let Some(&skip) = spec.row_skip.get(ri) {
                if skip > Scaled::ZERO {
                    dp = dp.max(skip + strut_d);
                }
            }
            let row = BoxNode {
                width: total,
                height: ht,
                depth: dp,
                list,
                ..BoxNode::default()
            };
            v.append_box(row, Glue::fixed(bs), Glue::fixed(ls), lsl);
        }
        hline(&mut v, spec.hlines.get(nrows).copied().unwrap_or(0));
        let b = vpack_nat(v.finish());
        match spec.pos {
            b't' => {
                let first_h = match b.list.first() {
                    Some(Node::HList(x)) => x.height,
                    _ => Scaled::ZERO,
                };
                let total_h = b.height + b.depth;
                let mut b = b;
                b.height = first_h;
                b.depth = total_h - first_h;
                vec![ord_box(Node::VList(Arc::new(b)))]
            }
            b'b' => vec![ord_box(Node::VList(Arc::new(b)))],
            _ => vec![Item::noad(
                NoadKind::Vcenter,
                Field::Box(Node::VList(Arc::new(b))),
            )],
        }
    }
}

/// `\cleaders\hbox{..}\hskip space` expanded as `hlist_out` does (§626–§628):
/// `lq` copies of `lb`, centered, with kerns around them.
fn cleaders(lb: &BoxNode, space: Scaled) -> NodeList {
    let lw = lb.width;
    if lw <= Scaled::ZERO || space <= Scaled::ZERO {
        return vec![Node::kern(space)];
    }
    let rule_wd = space.0 + 10;
    let lq = rule_wd / lw.0;
    let lr = rule_wd % lw.0;
    let start = lr / 2;
    let mut out = vec![Node::kern(Scaled(start))];
    for _ in 0..lq {
        out.push(Node::HList(Arc::new(lb.clone())));
    }
    out.push(Node::kern(space - Scaled(start + lq * lw.0)));
    out
}

/// An ord noad whose nucleus is a box (what a box becomes in math, §1076).
pub(crate) fn ord_box(n: Node) -> Item {
    Item::noad(NoadKind::Ord, Field::Box(n))
}

/// amsgen's `\ex@` for text size `size` (`\compute@ex@`).
pub(crate) fn ex_at(size: Scaled) -> Scaled {
    let pt = 65536;
    let mut dimen = -size.0;
    if dimen < -20 * pt {
        return Scaled(pt + pt / 2);
    }
    dimen += 10 * pt;
    dimen *= 2;
    let neg = dimen > 0;
    dimen = dimen.abs();
    dimen -= 1000;
    let mut vfuzz = Scaled(pt);
    let f97 = frac("97");
    while dimen > 0 {
        vfuzz = times(0, f97, vfuzz);
        dimen -= pt;
    }
    let d = pt - vfuzz.0;
    Scaled(if neg { pt - d } else { pt + d })
}

/// Maps a list's families to the bold math version (`\mathversion{bold}`).
fn bold(fonts: &crate::MathFonts, l: MList) -> MList {
    l.into_iter().map(|i| bold_item(fonts, i)).collect()
}

fn bold_char(fonts: &crate::MathFonts, m: MathChar) -> MathChar {
    MathChar {
        fam: fonts.bold(m.fam),
        ..m
    }
}

fn bold_field(fonts: &crate::MathFonts, f: Field) -> Field {
    match f {
        Field::Char(m) => Field::Char(bold_char(fonts, m)),
        Field::TextChar(m) => Field::TextChar(bold_char(fonts, m)),
        Field::MList(l) => Field::MList(bold(fonts, l)),
        other => other,
    }
}

fn bold_item(fonts: &crate::MathFonts, i: Item) -> Item {
    match i {
        Item::Noad(n) => {
            let n = *n;
            Item::Noad(Box::new(Noad {
                kind: n.kind,
                nucleus: bold_field(fonts, n.nucleus),
                sup: bold_field(fonts, n.sup),
                sub: bold_field(fonts, n.sub),
            }))
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s6_5_ex_at_follows_amsgen() {
        assert_eq!(ex_at(Scaled::pt(10)), Scaled::pt(1));
        assert!(ex_at(Scaled::pt(12)) > Scaled::pt(1));
        assert!(ex_at(Scaled::pt(8)) < Scaled::pt(1));
    }
}
