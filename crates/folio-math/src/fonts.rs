//! Math font sets (SPEC §6.5): which TFM font each family uses at text,
//! script and scriptscript size, following LaTeX's `fontmath.ltx`, the
//! `.fd` files of the CM/AMS fonts and `\DeclareMathSizes`; or, with a math
//! font package, the package's setup (`setup.rs`).

use crate::symbols::{Fam, SymbolSet};
use folio_layout::{FileResolver, Font, FontId, FontSize, FontStore, LoadError, Scaled};

/// Text, script and scriptscript size (TeX's size codes 0, 16, 32).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Size {
    /// `\textfont`.
    Text = 0,
    /// `\scriptfont`.
    Script = 1,
    /// `\scriptscriptfont`.
    ScriptScript = 2,
}

/// Which packages shape the math setup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MathConfig {
    /// The document's main text size (`\normalsize`): 10pt, 10.95pt (`11pt`)
    /// or 12pt; other sizes follow `\DeclareMathSizes` of `fontmath.ltx`.
    pub text_size: Scaled,
    /// amsmath is loaded (`\frac`, `\sin`, `\big`, `\text`, ... use its
    /// definitions; without it, the kernel's).
    pub amsmath: bool,
    /// amsfonts/amssymb are loaded: the AMS symbol fonts exist, `\mathbb`
    /// and `\mathfrak` work, and cmex is loaded at the math sizes
    /// (amsfonts' `<-7.5>cmex7 ...` font shape; amsmath declares the same) instead of
    /// `sfixed*cmex10`.
    pub amssymb: bool,
    /// The math font package's setup (`newtx`, `acmart`, `mathptmx`, ...;
    /// [`crate::setup::by_name`]); `None` is Computer Modern.
    pub setup: Option<&'static crate::setup::Setup>,
}

impl MathConfig {
    /// `10pt` article with amsmath and amssymb.
    pub fn ams_10pt() -> MathConfig {
        MathConfig {
            text_size: Scaled::pt(10),
            amsmath: true,
            amssymb: true,
            setup: None,
        }
    }

    /// The `10pt`/`11pt`/`12pt` class option sizes.
    pub fn class_size(pt: u8) -> Scaled {
        match pt {
            11 => Scaled(717_619), // keep: 10.95pt
            12 => Scaled::pt(12),
            _ => Scaled::pt(10),
        }
    }
}

/// `\DeclareMathSizes` of `fontmath.ltx`: (text, script, scriptscript).
pub fn math_sizes(text: Scaled) -> [Scaled; 3] {
    let p = Scaled::pt;
    let t = text.0;
    let (s, ss) = match t {
        x if x <= 5 * 65536 => (p(5), p(5)),
        x if x <= 6 * 65536 => (p(5), p(5)),
        x if x <= 7 * 65536 => (p(5), p(5)),
        x if x <= 8 * 65536 => (p(6), p(5)),
        x if x <= 9 * 65536 => (p(6), p(5)),
        x if x <= 10 * 65536 => (p(7), p(5)),
        x if x <= 12 * 65536 => (p(8), p(6)),
        x if x <= 943_718 => (p(10), p(7)),    // keep: 14.4pt
        x if x <= 1_132_462 => (p(12), p(10)), // keep: 17.28pt
        x if x <= 1_359_216 => (Scaled(943_718), p(12)), // keep: 20.74pt
        _ => (Scaled(1_359_216), Scaled(1_132_462)), // keep: 24.88pt
    };
    [text, s, ss]
}

/// The TFM name for LaTeX font size `size` from an `.fd` size table:
/// `table` maps upper bounds (inclusive, in sp) to names.
fn pick(table: &[(i32, &'static str)], size: Scaled) -> &'static str {
    for &(upto, name) in table {
        if size.0 <= upto {
            return name;
        }
    }
    table.last().map_or("cmr10", |t| t.1)
}

const PT: i32 = 65536;

/// The TFM file LaTeX loads for family `fam` at `size` (from the `.fd`
/// files: `ot1cmr.fd`, `omlcmm.fd`, `omscmsy.fd`, `omxcmex.fd`/
/// `amsfonts.sty`, `ot1cmss.fd`, `ot1cmtt.fd`, `umsa.fd`, `umsb.fd`,
/// `ueuf.fd`), and the size to load it at.
#[allow(clippy::too_many_lines)]
pub fn font_for(fam: Fam, size: Scaled, amssymb: bool) -> (&'static str, Scaled) {
    let s = size;
    let name = match fam {
        Fam::RM => pick(
            &[
                (5 * PT, "cmr5"),
                (6 * PT, "cmr6"),
                (7 * PT, "cmr7"),
                (8 * PT, "cmr8"),
                (9 * PT, "cmr9"),
                (717_619, "cmr10"),
                (12 * PT, "cmr12"),
                (943_718, "cmr12"),
                (i32::MAX, "cmr17"),
            ],
            s,
        ),
        Fam::MI => pick(
            &[
                (5 * PT, "cmmi5"),
                (6 * PT, "cmmi6"),
                (7 * PT, "cmmi7"),
                (8 * PT, "cmmi8"),
                (9 * PT, "cmmi9"),
                (717_619, "cmmi10"),
                (i32::MAX, "cmmi12"),
            ],
            s,
        ),
        Fam::SY => pick(
            &[
                (5 * PT, "cmsy5"),
                (6 * PT, "cmsy6"),
                (7 * PT, "cmsy7"),
                (8 * PT, "cmsy8"),
                (9 * PT, "cmsy9"),
                (i32::MAX, "cmsy10"),
            ],
            s,
        ),
        Fam::EX => {
            if !amssymb {
                // keep: omxcmex.fd: <->sfixed*cmex10
                return ("cmex10", Scaled::pt(10));
            }
            pick(
                &[
                    (491_519, "cmex7"), // keep: < 7.5pt
                    (557_055, "cmex8"), // keep: < 8.5pt
                    (622_591, "cmex9"), // keep: < 9.5pt
                    (i32::MAX, "cmex10"),
                ],
                s,
            )
        }
        Fam::MSA => pick(
            &[
                (6 * PT - 1, "msam5"),
                (8 * PT - 1, "msam7"),
                (i32::MAX, "msam10"),
            ],
            s,
        ),
        Fam::MSB => pick(
            &[
                (6 * PT - 1, "msbm5"),
                (8 * PT - 1, "msbm7"),
                (i32::MAX, "msbm10"),
            ],
            s,
        ),
        Fam::BF => pick(
            &[
                (5 * PT, "cmbx5"),
                (6 * PT, "cmbx6"),
                (7 * PT, "cmbx7"),
                (8 * PT, "cmbx8"),
                (9 * PT, "cmbx9"),
                (717_619, "cmbx10"),
                (i32::MAX, "cmbx12"),
            ],
            s,
        ),
        Fam::IT => pick(
            &[
                (7 * PT, "cmti7"),
                (8 * PT, "cmti8"),
                (9 * PT, "cmti9"),
                (717_619, "cmti10"),
                (i32::MAX, "cmti12"),
            ],
            s,
        ),
        Fam::SF => pick(
            &[
                (8 * PT, "cmss8"),
                (9 * PT, "cmss9"),
                (717_619, "cmss10"),
                (943_718, "cmss12"),
                (i32::MAX, "cmss17"),
            ],
            s,
        ),
        Fam::TT => pick(
            &[
                (8 * PT, "cmtt8"),
                (9 * PT, "cmtt9"),
                (717_619, "cmtt10"),
                (i32::MAX, "cmtt12"),
            ],
            s,
        ),
        Fam::FRAK => pick(
            &[
                (6 * PT - 1, "eufm5"),
                (8 * PT - 1, "eufm7"),
                (i32::MAX, "eufm10"),
            ],
            s,
        ),
        Fam::BMI => pick(
            &[
                (5 * PT, "cmmib5"),
                (6 * PT, "cmmib6"),
                (7 * PT, "cmmib7"),
                (8 * PT, "cmmib8"),
                (9 * PT, "cmmib9"),
                (i32::MAX, "cmmib10"),
            ],
            s,
        ),
        // keep: ubbm.fd: <5>..<10><12> gen*bbm, <10.95> bbm10, <14.4> bbm12, larger bbm17
        Fam::BBM => pick(
            &[
                (5 * PT, "bbm5"),
                (6 * PT, "bbm6"),
                (7 * PT, "bbm7"),
                (8 * PT, "bbm8"),
                (9 * PT, "bbm9"),
                (717_619, "bbm10"),
                (943_718, "bbm12"),
                (i32::MAX, "bbm17"),
            ],
            s,
        ),
        _ => pick(
            &[
                (5 * PT, "cmbsy5"),
                (6 * PT, "cmbsy6"),
                (7 * PT, "cmbsy7"),
                (8 * PT, "cmbsy8"),
                (9 * PT, "cmbsy9"),
                (i32::MAX, "cmbsy10"),
            ],
            s,
        ),
    };
    (name, size)
}

/// The fonts of all math families at the three sizes, plus the symbol
/// tables that go with them.
///
/// Build it once per document size with [`MathFonts::load`]. A family whose
/// fonts are missing (e.g. no AMS fonts installed) is absent; using it gives
/// a warning and an empty field, like TeX's "\textfont 4 is undefined".
#[derive(Clone, Debug, PartialEq)]
pub struct MathFonts {
    fams: Vec<Option<[FontId; 3]>>,
    /// Text, script and scriptscript sizes.
    pub sizes: [Scaled; 3],
    /// The configuration the set was built for.
    pub config: MathConfig,
    /// The mathcode/delcode tables.
    pub symbols: SymbolSet,
    /// The text font at each size (cmr): used for `\ ` and `~` in math.
    pub text_fonts: [FontId; 3],
}

impl MathFonts {
    /// Loads the families 0–3 (cmr, cmmi, cmsy, cmex), the math alphabets
    /// (`\mathbf` cmbx, `\mathit` cmti, `\mathsf` cmss, `\mathtt` cmtt, bold
    /// math cmmib/cmbsy) and, with [`MathConfig::amssymb`], msam, msbm and
    /// eufm, at the sizes of [`math_sizes`]. Sets `\skewchar` as the `.fd`
    /// files do (127 for cmmi, 48 for cmsy).
    ///
    /// Fails only if a font of families 0–3 is missing (with a package setup,
    /// also if a virtual font's local fonts are missing); other families are
    /// optional.
    pub fn load(
        resolver: &dyn FileResolver,
        store: &mut FontStore,
        config: MathConfig,
    ) -> Result<MathFonts, LoadError> {
        if let Some(setup) = config.setup {
            return Self::load_setup(resolver, store, config, setup);
        }
        let sizes = math_sizes(config.text_size);
        let mut fams = Vec::with_capacity(Fam::COUNT);
        for f in 0..Fam::COUNT {
            let fam = Fam(f as u8);
            if !config.amssymb && matches!(fam, Fam::MSA | Fam::MSB | Fam::FRAK) {
                fams.push(None);
                continue;
            }
            let mut ids = [FontId(0); 3];
            let mut ok = true;
            for (i, &sz) in sizes.iter().enumerate() {
                // keep: amsmath declares the scaled cmex shape too (`<-8>cmex7<8>cmex8<9>cmex9
                // <10>..cmex10`, the same fonts at the standard sizes as amsfonts')
                let (name, at) = font_for(fam, sz, config.amssymb || config.amsmath);
                match store.load(resolver, name, FontSize::At(at)) {
                    Ok(id) => {
                        let skew = match fam {
                            Fam::MI | Fam::BMI => 127,
                            Fam::SY | Fam::BSY => 48,
                            _ => -1,
                        };
                        store.get_mut(id).skew_char = skew;
                        ids[i] = id;
                    }
                    Err(e) => {
                        if f <= 3 {
                            return Err(e);
                        }
                        ok = false;
                        break;
                    }
                }
            }
            fams.push(ok.then_some(ids));
        }
        let rm = fams[0].unwrap_or([FontId(0); 3]);
        Ok(MathFonts {
            fams,
            sizes,
            config,
            symbols: SymbolSet {
                ams: config.amssymb,
                setup: None,
            },
            text_fonts: rm,
        })
    }

    /// Loads the families of a math font package's setup at the setup's math
    /// sizes for [`MathConfig::text_size`], with the `\skewchar` and the
    /// `\fontdimen` parameters pdflatex has for them.
    fn load_setup(
        resolver: &dyn FileResolver,
        store: &mut FontStore,
        config: MathConfig,
        setup: &'static crate::setup::Setup,
    ) -> Result<MathFonts, LoadError> {
        let sizes = setup.math_sizes(config.text_size);
        let vf_before = store.vf_warnings().len();
        let mut fams = Vec::with_capacity(setup.fams.len());
        for f in 0..setup.fams.len() {
            let fam = Fam(u8::try_from(f).unwrap_or(u8::MAX));
            if setup.fams[f].is_none() {
                fams.push(None);
                continue;
            }
            let mut ids = [FontId(0); 3];
            let mut ok = true;
            for (i, &sz) in sizes.iter().enumerate() {
                let Some(spec) = setup.font(fam, sz) else {
                    ok = false;
                    break;
                };
                let size = spec.at.map_or(FontSize::Design, FontSize::At);
                match store.load(resolver, &spec.tfm, size) {
                    Ok(id) => {
                        let font = store.get_mut(id);
                        font.skew_char = spec.skew;
                        if let Some(d) = setup.dimens(&spec.tfm, spec.at) {
                            if font.params.len() < d.len() {
                                font.params.resize(d.len(), Scaled::ZERO);
                            }
                            font.params[1..d.len()].copy_from_slice(&d[1..]);
                        }
                        ids[i] = id;
                    }
                    Err(e) => {
                        if f <= 3 {
                            return Err(e);
                        }
                        ok = false;
                        break;
                    }
                }
            }
            fams.push(ok.then_some(ids));
        }
        // keep: a virtual math font whose local fonts are missing (a data tree without
        // them) cannot be set: the caller falls back to Computer Modern
        if let Some(w) = store.vf_warnings().get(vf_before) {
            return Err(LoadError::NotFound(w.clone()));
        }
        let rm = fams[0].unwrap_or([FontId(0); 3]);
        Ok(MathFonts {
            fams,
            sizes,
            config,
            symbols: SymbolSet {
                ams: true,
                setup: Some(setup),
            },
            text_fonts: rm,
        })
    }

    /// The family of math alphabet `name` (`mathbf`, `mathcal`, `mathbb`,
    /// ...; also the old switches' `bf`, `cal`, ...), `None` if the setup has
    /// none.
    pub fn alphabet(&self, name: &str) -> Option<Fam> {
        let name = match name {
            "bold" | "bf" => "mathbf",
            "Bbb" => "mathbb",
            "frak" => "mathfrak",
            "rm" => "mathrm",
            "it" => "mathit",
            "sf" => "mathsf",
            "tt" => "mathtt",
            "cal" => "mathcal",
            "mit" => "mathnormal",
            n => n,
        };
        if let Some(s) = self.config.setup {
            return s.alphabet(name).or(match name {
                "mathrm" => Some(Fam::RM),
                "mathnormal" => Some(Fam::MI),
                "mathscr" => s.alphabet("mathcal"),
                _ => None,
            });
        }
        Some(match name {
            "mathrm" => Fam::RM,
            "mathbf" => Fam::BF,
            "mathit" => Fam::IT,
            "mathsf" => Fam::SF,
            "mathtt" => Fam::TT,
            "mathcal" | "mathscr" => Fam::SY,
            "mathnormal" => Fam::MI,
            "mathbb" => Fam::MSB,
            "mathbbm" => Fam::BBM,
            "mathfrak" => Fam::FRAK,
            _ => return None,
        })
    }

    /// The family `fam` stands for in the bold math version (amsmath's
    /// `\boldsymbol`, `\bm`: `\mathversion{bold}`).
    pub fn bold(&self, fam: Fam) -> Fam {
        if let Some(s) = self.config.setup {
            return s.bold.get(usize::from(fam.0)).copied().unwrap_or(fam);
        }
        match fam {
            Fam::RM => Fam::BF,
            Fam::MI => Fam::BMI,
            Fam::SY => Fam::BSY,
            f => f,
        }
    }

    /// Builds a set from already loaded fonts (tests, custom setups).
    /// `fams[i]` are family `i`'s text, script and scriptscript fonts.
    pub fn from_fonts(
        fams: Vec<Option<[FontId; 3]>>,
        sizes: [Scaled; 3],
        config: MathConfig,
    ) -> MathFonts {
        let rm = fams.first().copied().flatten().unwrap_or([FontId(0); 3]);
        MathFonts {
            fams,
            sizes,
            config,
            symbols: SymbolSet {
                ams: config.amssymb,
                setup: config.setup,
            },
            text_fonts: rm,
        }
    }

    /// TeX's `fam_fnt(fam + size)`.
    pub fn font(&self, fam: Fam, size: Size) -> Option<FontId> {
        self.fams
            .get(usize::from(fam.0))
            .copied()
            .flatten()
            .map(|f| f[size as usize])
    }

    /// Does family `fam` exist?
    pub fn has_family(&self, fam: Fam) -> bool {
        self.fams
            .get(usize::from(fam.0))
            .copied()
            .flatten()
            .is_some()
    }

    /// Checks TeX's §1195 condition: family 2 needs 22 parameters and family 3
    /// 13 at every size ("Insufficient symbol fonts").
    pub fn check(&self, store: &FontStore) -> bool {
        let n = |fam, size| {
            self.font(fam, size)
                .map_or(0, |f| store.get(f).params.len().saturating_sub(1))
        };
        [Size::Text, Size::Script, Size::ScriptScript]
            .iter()
            .all(|&s| n(Fam::SY, s) >= 22 && n(Fam::EX, s) >= 13)
    }

    /// Font `id`'s metrics.
    pub fn get<'a>(&self, store: &'a FontStore, id: FontId) -> &'a Font {
        store.get(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s6_5_math_sizes_follow_declaremathsizes() {
        assert_eq!(
            math_sizes(Scaled::pt(10)),
            [Scaled::pt(10), Scaled::pt(7), Scaled::pt(5)]
        );
        assert_eq!(
            math_sizes(MathConfig::class_size(11)),
            [Scaled(717_619), Scaled::pt(8), Scaled::pt(6)]
        );
        assert_eq!(
            math_sizes(Scaled::pt(12)),
            [Scaled::pt(12), Scaled::pt(8), Scaled::pt(6)]
        );
    }

    #[test]
    fn s6_5_fd_tables() {
        assert_eq!(font_for(Fam::MI, Scaled::pt(7), true).0, "cmmi7");
        assert_eq!(font_for(Fam::MI, Scaled(717_619), true).0, "cmmi10");
        assert_eq!(
            font_for(Fam::EX, Scaled::pt(5), true),
            ("cmex7", Scaled::pt(5))
        );
        assert_eq!(
            font_for(Fam::EX, Scaled::pt(5), false),
            ("cmex10", Scaled::pt(10))
        );
        assert_eq!(font_for(Fam::MSB, Scaled::pt(7), true).0, "msbm7");
        assert_eq!(font_for(Fam::MSB, Scaled::pt(5), true).0, "msbm5");
        assert_eq!(font_for(Fam::IT, Scaled::pt(5), true).0, "cmti7");
        assert_eq!(font_for(Fam::SY, Scaled::pt(12), true).0, "cmsy10");
    }
}
