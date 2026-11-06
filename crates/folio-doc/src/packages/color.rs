//! Builder cases for xcolor and colortbl (SPEC §5.9): `\definecolor`, `\colorlet`,
//! `\color`, `\textcolor`, `\colorbox`, `\fcolorbox`, `\pagecolor`, `\cellcolor`,
//! `\rowcolor`, `\columncolor`, `\rowcolors` and `\arrayrulecolor`. Colours are
//! evaluated here, in document order, into `ColorDecl` nodes.

use super::{Call, Load, Module};
use crate::build::Builder;
use crate::tree::{BoxKind, ColorDecl, Node};
use folio_diag::Span;
use folio_layout::Color;
use folio_syntax::ast::{ArgValue, Command};

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["xcolor", "color", "colortbl"],
    load: Some(load),
    commands: &[(
        &[
            "definecolor",
            "providecolor",
            "colorlet",
            "color",
            "normalcolor",
            "textcolor",
            "colorbox",
            "fcolorbox",
            "pagecolor",
            "nopagecolor",
            "cellcolor",
            "rowcolor",
            "columncolor",
            "arrayrulecolor",
            "rowcolors",
        ],
        command,
    )],
    ..Module::EMPTY
};

fn load(b: &mut Builder<'_>, l: &Load<'_>) {
    b.color_package(l.name, l.options);
}

fn command(b: &mut Builder<'_>, c: &Call<'_>, out: &mut Vec<Node>) -> bool {
    b.color_command(c.name, c.cmd, c.span, out)
}

impl Builder<'_> {
    /// `\usepackage[opts]{xcolor|color|colortbl}`.
    pub(crate) fn color_package(&mut self, name: &str, opts: &[String]) {
        match name {
            "xcolor" | "color" => self.settings.colors.load_options(opts),
            "colortbl" => {
                self.settings.colors.load_options(&[]);
                self.settings.colors.table = true;
            }
            _ => {}
        }
    }

    /// Evaluates the colour of `[model]{spec}` arguments `m` and `s`, warning (once per
    /// expression) when it cannot be evaluated.
    fn color_arg(&mut self, c: &Command, span: Span, m: usize, s: usize) -> Option<Color> {
        let model = self.arg_text(c.args.get(m)).filter(|x| !x.is_empty());
        let spec = self
            .arg_text(c.args.get(s))
            .filter(|x| !x.trim().is_empty())?;
        if !self.settings.colors.loaded {
            // \color without xcolor: LaTeX errors; we still know the base colours
            self.settings.colors.load_options(&[]);
        }
        match self.settings.colors.eval_with(model.as_deref(), &spec) {
            Ok(col) => Some(col),
            Err(e) => {
                self.warn_once(&format!("color:{spec}"), span, format!("{e}; ignored"));
                None
            }
        }
    }

    /// Handles the colour commands; returns `false` for other commands.
    pub(crate) fn color_command(
        &mut self,
        name: &str,
        c: &Command,
        span: Span,
        out: &mut Vec<Node>,
    ) -> bool {
        let decl = |d: ColorDecl| Node::Color(d);
        match name {
            "definecolor" | "providecolor" => {
                let n = self.arg_text(c.args.get(1)).unwrap_or_default();
                let model = self.arg_text(c.args.get(2)).unwrap_or_default();
                let spec = self.arg_text(c.args.get(3)).unwrap_or_default();
                if !self.settings.colors.loaded {
                    self.settings.colors.load_options(&[]);
                }
                if name == "providecolor" && self.settings.colors.contains(&n) {
                    return true;
                }
                if !self.settings.colors.define_model(&n, &model, &spec) {
                    self.warn_once(
                        &format!("definecolor:{n}"),
                        span,
                        format!(
                            "color model `{model}` with `{spec}` is not supported; `{n}` is undefined"
                        ),
                    );
                }
            }
            "colorlet" => {
                let n = self.arg_text(c.args.get(1)).unwrap_or_default();
                if let Some(col) = self.color_arg(c, span, 2, 3) {
                    self.settings.colors.define(&n, col);
                }
            }
            "color" => {
                if let Some(col) = self.color_arg(c, span, 0, 1) {
                    out.push(decl(ColorDecl::Text(col)));
                }
            }
            "normalcolor" => out.push(decl(ColorDecl::Text(Color::BLACK))),
            "textcolor" => {
                let mut inner = Vec::new();
                if let Some(col) = self.color_arg(c, span, 0, 1) {
                    inner.push(decl(ColorDecl::Text(col)));
                }
                inner.extend(self.conv_arg(c.args.get(2)));
                out.push(Node::Group(inner));
            }
            "colorbox" => {
                let bg = self.color_arg(c, span, 0, 1);
                let body = self.conv_arg(c.args.get(2));
                out.push(Node::Box {
                    kind: BoxKind::Color { frame: None, bg },
                    body,
                });
            }
            "fcolorbox" => {
                // \fcolorbox[model]{frame}[model]{background}{text}
                let frame = self.color_arg(c, span, 0, 1);
                let bg_model = match c.args.get(2).map(|a| &a.value) {
                    Some(ArgValue::Nodes(n)) if !n.is_empty() => 2,
                    _ => 0,
                };
                let bg = self.color_arg(c, span, bg_model, 3);
                let body = self.conv_arg(c.args.get(4));
                out.push(Node::Box {
                    kind: BoxKind::Color {
                        frame: Some(frame.unwrap_or(Color::BLACK)),
                        bg,
                    },
                    body,
                });
            }
            "pagecolor" => {
                if let Some(col) = self.color_arg(c, span, 0, 1) {
                    out.push(decl(ColorDecl::Page(Some(col))));
                }
            }
            "nopagecolor" => out.push(decl(ColorDecl::Page(None))),
            "cellcolor" => {
                if let Some(col) = self.color_arg(c, span, 0, 1) {
                    out.push(decl(ColorDecl::Cell(col)));
                }
            }
            "rowcolor" => {
                if let Some(col) = self.color_arg(c, span, 0, 1) {
                    out.push(decl(ColorDecl::Row(col)));
                }
            }
            "columncolor" => {
                if let Some(col) = self.color_arg(c, span, 0, 1) {
                    out.push(decl(ColorDecl::Column(col)));
                }
            }
            "arrayrulecolor" => {
                if let Some(col) = self.color_arg(c, span, 0, 1) {
                    out.push(decl(ColorDecl::ArrayRule(col)));
                }
            }
            "rowcolors" => {
                // \rowcolors[*][cmds]{start}{odd}{even}
                let start = self
                    .arg_text(c.args.get(2))
                    .and_then(|s| s.trim().parse().ok())
                    .unwrap_or(1);
                let odd = self.color_arg(c, span, usize::MAX, 3);
                let even = self.color_arg(c, span, usize::MAX, 4);
                out.push(decl(ColorDecl::RowColors { start, odd, even }));
            }
            _ => return false,
        }
        true
    }
}
