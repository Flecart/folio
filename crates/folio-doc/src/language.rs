//! Document languages (babel, SPEC §5.3): the one place that maps babel's language
//! names and aliases to a canonical [`Language`] and its properties.

/// A language folio knows by its properties (hyphenation patterns, `\today`,
/// shorthands). Every other babel name is [`Language::Other`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Language {
    /// `english` (also `american`, `USenglish`, `british`, `UKenglish`, and no name)
    English,
    /// `ngerman` (also `german`, `naustrian`, `austrian`)
    German,
    /// `french` (also `francais`)
    French,
    /// `italian`
    Italian,
    /// `spanish`
    Spanish,
    /// Any other name: English patterns and dates, under its own name.
    Other,
}

impl Language {
    /// The language of a babel name or alias.
    pub fn from_babel(name: &str) -> Language {
        match name {
            "english" | "american" | "USenglish" | "british" | "UKenglish" | "" => {
                Language::English
            }
            "ngerman" | "german" | "naustrian" | "austrian" => Language::German,
            "french" | "francais" => Language::French,
            "italian" => Language::Italian,
            "spanish" => Language::Spanish,
            _ => Language::Other,
        }
    }

    /// The canonical name: the key of the language's hyphenation number. An unknown
    /// language keeps its own name (it gets a number of its own).
    pub fn key(name: &str) -> &str {
        match Language::from_babel(name) {
            Language::English => "english",
            Language::German => "ngerman",
            Language::French => "french",
            Language::Italian => "italian",
            Language::Spanish => "spanish",
            Language::Other => name,
        }
    }

    /// The hyphenation pattern file.
    pub fn patterns(self) -> &'static str {
        match self {
            Language::German => "hyph-de-1996.tex",
            Language::French => "hyph-fr.tex",
            Language::Italian => "hyph-it.tex",
            Language::Spanish => "hyph-es.tex",
            Language::English | Language::Other => "hyphen.tex",
        }
    }

    /// `\lefthyphenmin`, `\righthyphenmin`.
    pub fn hyphen_mins(self) -> (u8, u8) {
        match self {
            Language::German => (2, 2),
            _ => (2, 3),
        }
    }

    /// `true` if babel's `"` shorthands are active (`"a`, `"s`, `"-`, ...).
    pub fn german_shorthands(self) -> bool {
        self == Language::German
    }
}

#[cfg(test)]
mod tests {
    use super::Language;

    #[test]
    fn s5_3_babel_aliases() {
        for n in ["ngerman", "german", "naustrian", "austrian"] {
            assert_eq!(Language::from_babel(n), Language::German, "{n}");
            assert_eq!(Language::key(n), "ngerman");
        }
        assert_eq!(Language::from_babel("USenglish"), Language::English);
        assert_eq!(Language::from_babel("francais"), Language::French);
        assert_eq!(Language::key("dutch"), "dutch");
        assert_eq!(Language::from_babel("dutch").patterns(), "hyphen.tex");
    }
}
