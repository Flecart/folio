//! File formats and their search parameters (SPEC §8.1).
//!
//! The path variables, suffixes and default paths are those documented for kpathsea's
//! file formats (kpathsea manual, "Supported file formats"); the defaults are only used
//! when no configuration defines any of the variables.

/// A kind of data file, with its own search path and suffixes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FileFormat {
    /// TeX font metrics (`.tfm`).
    Tfm,
    /// Virtual fonts (`.vf`).
    Vf,
    /// Type 1 outlines (`.pfb`, `.pfa`).
    Type1,
    /// PostScript encoding vectors (`.enc`).
    Enc,
    /// Font map files (`pdftex.map`).
    FontMap,
    /// Packed bitmap fonts (`<name>.<dpi>pk`; see [`crate::Search::find_pk`]).
    Pk,
    /// TeX input: `.tex`, `.sty`, `.cls`, `.fd`, patterns, configuration files.
    Tex,
    /// BibTeX styles (`.bst`).
    Bst,
    /// BibTeX databases (`.bib`).
    Bib,
    /// Miscellaneous font files (`fonts/misc`).
    MiscFonts,
    /// TrueType fonts (`.ttf`, `.ttc`).
    TrueType,
    /// OpenType fonts (`.otf`).
    OpenType,
}

impl FileFormat {
    /// The short name used in traces (`tfm`, `tex`, ...).
    pub fn name(self) -> &'static str {
        match self {
            FileFormat::Tfm => "tfm",
            FileFormat::Vf => "vf",
            FileFormat::Type1 => "type1",
            FileFormat::Enc => "enc",
            FileFormat::FontMap => "map",
            FileFormat::Pk => "pk",
            FileFormat::Tex => "tex",
            FileFormat::Bst => "bst",
            FileFormat::Bib => "bib",
            FileFormat::MiscFonts => "misc",
            FileFormat::TrueType => "truetype",
            FileFormat::OpenType => "opentype",
        }
    }

    /// The path variables, in order of priority (the first one that is set is used).
    pub(crate) fn vars(self) -> &'static [&'static str] {
        match self {
            FileFormat::Tfm => &["TFMFONTS", "TEXFONTS"],
            FileFormat::Vf => &["VFFONTS", "TEXFONTS"],
            FileFormat::Type1 => &["T1FONTS", "T1INPUTS", "TEXFONTS", "TEXPSHEADERS"],
            FileFormat::Enc => &["ENCFONTS", "TEXFONTS"],
            FileFormat::FontMap => &["TEXFONTMAPS", "TEXFONTS"],
            FileFormat::Pk => &["PKFONTS", "TEXPKS", "GLYPHFONTS", "TEXFONTS"],
            FileFormat::Tex => &["TEXINPUTS"],
            FileFormat::Bst => &["BSTINPUTS"],
            FileFormat::Bib => &["BIBINPUTS", "TEXBIB"],
            FileFormat::MiscFonts => &["MISCFONTS", "TEXFONTS"],
            FileFormat::TrueType => &["TTFONTS", "TEXFONTS"],
            FileFormat::OpenType => &["OPENTYPEFONTS", "TEXFONTS"],
        }
    }

    /// The standard suffixes (the first is appended to names without one).
    pub(crate) fn suffixes(self) -> &'static [&'static str] {
        match self {
            FileFormat::Tfm => &[".tfm"],
            FileFormat::Vf => &[".vf"],
            FileFormat::Type1 => &[".pfb", ".pfa"],
            FileFormat::Enc => &[".enc"],
            FileFormat::FontMap => &[".map"],
            FileFormat::Pk | FileFormat::MiscFonts => &[],
            FileFormat::Tex => &[".tex"],
            FileFormat::Bst => &[".bst"],
            FileFormat::Bib => &[".bib"],
            FileFormat::TrueType => &[".ttf", ".ttc", ".TTF", ".TTC", ".dfont"],
            FileFormat::OpenType => &[".otf", ".OTF"],
        }
    }

    /// Further suffixes that make a name count as already suffixed.
    pub(crate) fn alt_suffixes(self) -> &'static [&'static str] {
        match self {
            FileFormat::Tex => &[
                ".sty", ".cls", ".fd", ".aux", ".bbl", ".def", ".clo", ".ldf",
            ],
            _ => &[],
        }
    }

    /// The default path when no variable is set, relative to the `$TEXMF` roots.
    pub(crate) fn default_subpath(self) -> &'static str {
        match self {
            FileFormat::Tfm => "fonts/tfm//",
            FileFormat::Vf => "fonts/vf//",
            FileFormat::Type1 => "fonts/type1//",
            FileFormat::Enc => "fonts/enc//",
            FileFormat::FontMap => "fonts/map/{pdftex,dvips,}//",
            FileFormat::Pk => "fonts/pk/{$MAKETEX_MODE,modeless}//",
            FileFormat::Tex => "tex/{latex,generic,}//",
            FileFormat::Bst => "bibtex/{bst,csf}//",
            FileFormat::Bib => "bibtex/bib//",
            FileFormat::MiscFonts => "fonts/misc//",
            FileFormat::TrueType => "fonts/truetype//",
            FileFormat::OpenType => "fonts/opentype//",
        }
    }

    /// The candidate names for `name` (SPEC §8.1): as is when it already ends in one of
    /// the format's suffixes; with a `.` in its last component as is, then suffixed;
    /// otherwise suffixed, then as is.
    pub(crate) fn candidates(self, name: &str) -> Vec<String> {
        let sfx = self.suffixes();
        let has_suffix = sfx
            .iter()
            .chain(self.alt_suffixes())
            .any(|s| name.len() > s.len() && name.ends_with(s));
        if has_suffix || sfx.is_empty() {
            return vec![name.to_string()];
        }
        let last = name.rsplit('/').next().unwrap_or(name);
        let suffixed = sfx.iter().map(|s| format!("{name}{s}"));
        if last.contains('.') {
            std::iter::once(name.to_string()).chain(suffixed).collect()
        } else {
            suffixed.chain(std::iter::once(name.to_string())).collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC §8.1: suffix rules.
    #[test]
    fn s8_1_candidate_names() {
        assert_eq!(FileFormat::Tfm.candidates("cmr10"), ["cmr10.tfm", "cmr10"]);
        assert_eq!(FileFormat::Tfm.candidates("cmr10.tfm"), ["cmr10.tfm"]);
        assert_eq!(FileFormat::Tex.candidates("article.cls"), ["article.cls"]);
        assert_eq!(
            FileFormat::Tex.candidates("microtype.cfg"),
            ["microtype.cfg", "microtype.cfg.tex"]
        );
        assert_eq!(
            FileFormat::Type1.candidates("cmr10"),
            ["cmr10.pfb", "cmr10.pfa", "cmr10"]
        );
        assert_eq!(FileFormat::MiscFonts.candidates("x.pgc"), ["x.pgc"]);
    }
}
