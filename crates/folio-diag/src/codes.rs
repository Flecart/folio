//! The diagnostic-code registry (SPEC §10). **Every** diagnostic code used anywhere in
//! folio is declared in this one file, so codes are unique and documented.
//!
//! Numbering:
//! - `E00xx`: input and encoding (§2.1), lexical errors (§2)
//! - `E01xx`: syntax errors (§3)
//! - `E02xx`: macro / expansion errors (§4)
//! - `W00xx`: syntax warnings (§2, §3, §5.8)
//! - `W01xx`: unsupported constructs (§9.3); each triggers `needs_fallback`
//! - `W02xx`: macro / expansion warnings (§4)
//! - `E03xx`/`W03xx`: document model, resolution and layout (§5–§7)
//! - `E07xx`/`W07xx`: the bibliography stage (§7.1, folio-bib)
//! - `E08xx`/`W08xx`: data files and the environment (§8.1, §9.3)
//! - `E09xx`: internal errors (folio bugs)
//!
//! Codes are never reused once published; retired codes stay in the table with a
//! `(retired)` title.

use crate::Severity;

/// A registered diagnostic code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Code {
    /// The stable identifier, e.g. `"E0101"`.
    pub id: &'static str,
    /// The default severity of diagnostics with this code.
    pub severity: Severity,
    /// A short title, used in listings.
    pub title: &'static str,
    /// A longer explanation (shown by `folio explain <code>`).
    pub explanation: &'static str,
}

macro_rules! codes {
    ($( $(#[$m:meta])* $name:ident = ($id:literal, $sev:ident, $title:literal, $expl:literal); )*) => {
        $( $(#[$m])* pub const $name: Code = Code {
            id: $id, severity: Severity::$sev, title: $title, explanation: $expl,
        }; )*
        /// Every registered code, in declaration order.
        pub const ALL: &[Code] = &[$($name),*];
    };
}

codes! {
    // ---- E00xx: input and lexical errors -------------------------------------------
    /// SPEC §2.1: the source is not valid UTF-8.
    INVALID_UTF8 = ("E0001", Error, "invalid UTF-8",
        "Folio sources must be UTF-8 (SPEC §2.1). Each invalid byte is replaced by `?` \
         so that the rest of the file can still be checked.");
    /// The file is too large to address with 32-bit offsets.
    FILE_TOO_LARGE = ("E0002", Fatal, "file too large",
        "Source files are limited to 4 GiB.");
    /// SPEC §2.3: a `\` at the very end of the input.
    TRAILING_BACKSLASH = ("E0003", Error, "`\\` at end of input",
        "A backslash must be followed by a command name or a single character (SPEC §2.3).");
    /// SPEC §2.5: `\verb` without its closing delimiter on the same line.
    UNTERMINATED_VERB = ("E0004", Error, "unterminated verbatim argument",
        "An inline verbatim argument (`\\verb|...|`, a `v` argument) must be closed by the \
         same delimiter on the same line (SPEC §2.5).");
    /// SPEC §2.5: verbatim environment without `\end{name}`.
    UNTERMINATED_VERBATIM_ENV = ("E0005", Error, "unterminated verbatim environment",
        "A verbatim environment is read raw up to `\\end{name}` (SPEC §2.5); that \
         terminator was not found.");
    /// SPEC §2.5: bad delimiter for an inline verbatim argument.
    BAD_VERB_DELIMITER = ("E0006", Error, "invalid verbatim delimiter",
        "The delimiter of `\\verb` must be a non-letter, non-space character (SPEC §2.5).");

    // ---- E01xx: syntax errors --------------------------------------------------------
    /// SPEC §2.2: `}` without a matching `{`.
    UNMATCHED_CLOSE_BRACE = ("E0101", Error, "unmatched `}`",
        "Braces must balance within a file (SPEC §2.2). This `}` closes nothing; it is ignored.");
    /// SPEC §2.2: `{` never closed.
    UNCLOSED_GROUP = ("E0102", Error, "unclosed `{`",
        "Braces must balance within a file (SPEC §2.2).");
    /// SPEC §3.1: `\end{a}` closes `\begin{b}`.
    MISMATCHED_END = ("E0103", Error, "mismatched environment end",
        "`\\begin` and `\\end` names must match (SPEC §3.1).");
    /// SPEC §3.1: `\end{a}` with no open environment.
    UNMATCHED_END = ("E0104", Error, "`\\end` without `\\begin`",
        "This `\\end` does not close any open environment (SPEC §3.1).");
    /// SPEC §3.1: environment never closed.
    UNCLOSED_ENVIRONMENT = ("E0105", Error, "unclosed environment",
        "Every `\\begin{name}` needs a matching `\\end{name}` (SPEC §3.1).");
    /// SPEC §3.1: `\begin`/`\end` without a usable name.
    MISSING_ENV_NAME = ("E0106", Error, "missing environment name",
        "`\\begin` and `\\end` take the environment name as a braced argument (SPEC §3.1).");
    /// SPEC §3.4: a mandatory argument is missing.
    MISSING_ARGUMENT = ("E0107", Error, "missing argument",
        "The command's signature requires an argument here (SPEC §3.2, §3.4).");
    /// SPEC §3.4: `[` never closed.
    UNCLOSED_OPTIONAL = ("E0108", Error, "unclosed optional argument",
        "An optional argument `[..]` must be closed by `]` (SPEC §3.4); a `]` inside it is \
         only allowed inside braces.");
    /// SPEC §3.1: math never closed.
    UNCLOSED_MATH = ("E0109", Error, "unclosed math",
        "Math started with `$`, `\\(` or `\\[` must be closed by the matching delimiter \
         before the end of the paragraph (inline) or input (SPEC §3.1).");
    /// SPEC §2.2: `^`/`_` in text.
    SCRIPT_OUTSIDE_MATH = ("E0110", Error, "superscript or subscript outside math",
        "`^` and `_` are only valid in math (SPEC §2.2). Did you forget a `$`?");
    /// SPEC §2.2: `&` outside an alignment.
    ALIGN_OUTSIDE_ALIGNMENT = ("E0111", Error, "`&` outside an alignment",
        "`&` separates columns and is only valid inside alignment environments (SPEC §2.2). \
         Write `\\&` for a literal ampersand.");
    /// SPEC §2.2: `#` outside a macro body.
    PARAM_OUTSIDE_MACRO = ("E0112", Error, "`#` outside a macro body",
        "`#` is only valid inside macro bodies (SPEC §2.2). Write `\\#` for a literal hash.");
    /// SPEC §3.1 (math): two superscripts or two subscripts on one base.
    DOUBLE_SCRIPT = ("E0113", Error, "double superscript or subscript",
        "A base can carry at most one superscript and one subscript; use braces, e.g. \
         `{x^a}^b`.");
    /// SPEC §3.1 (math): `\left` without `\right`, or vice versa.
    UNBALANCED_LEFT_RIGHT = ("E0114", Error, "unbalanced `\\left`/`\\right`",
        "Every `\\left` needs a matching `\\right` in the same math list.");
    /// SPEC §3.1 (math): `\middle` outside `\left..\right`.
    MIDDLE_OUTSIDE_LEFT_RIGHT = ("E0115", Error, "`\\middle` outside `\\left..\\right`",
        "`\\middle` is only valid between `\\left` and `\\right`.");
    /// SPEC §3.1 (math): missing delimiter after `\left`/`\right`/`\middle`.
    MISSING_DELIMITER = ("E0116", Error, "missing delimiter",
        "`\\left`, `\\middle` and `\\right` must be followed by a delimiter such as `(`, `.` \
         or `\\langle`.");
    /// Nesting deeper than the parser limit.
    NESTING_TOO_DEEP = ("E0117", Error, "nesting too deep",
        "Groups, environments and math are nested deeper than folio's limit; the rest of \
         this construct is kept flat.");
    /// SPEC §3.2: invalid xparse signature.
    INVALID_SIGNATURE = ("E0118", Error, "invalid argument signature",
        "Signatures use xparse notation: m o O{..} s t<c> r<..> R<..>{..} d<..> D<..>{..} \
         e{..} E{..}{..} v b, optionally prefixed by + ! (SPEC §3.2).");
    /// SPEC §4.4: `\else`/`\fi`/`\or` without an open conditional.
    STRAY_CONDITIONAL = ("E0119", Error, "`\\else`, `\\or` or `\\fi` without `\\if`",
        "This conditional keyword does not belong to any open conditional (SPEC §4.4).");
    /// SPEC §4.4: conditional never closed by `\fi`.
    UNCLOSED_CONDITIONAL = ("E0120", Error, "unclosed conditional",
        "Every `\\if..` needs a matching `\\fi` (SPEC §4.4).");
    /// SPEC §3.1: math closer with nothing to close.
    UNEXPECTED_MATH_CLOSE = ("E0121", Error, "unexpected math delimiter",
        "This closes math that was never opened, or closes it with the wrong delimiter.");
    /// SPEC §4.1: a definition command with malformed arguments.
    INVALID_DEFINITION = ("E0122", Error, "invalid definition",
        "The definition does not have the form described in SPEC §4.1.");
    /// SPEC §4.2: `#n` larger than the number of parameters.
    PARAM_OUT_OF_RANGE = ("E0123", Error, "parameter number out of range",
        "A macro with n parameters can only use `#1`..`#n` (SPEC §4.2).");
    /// SPEC §3.1: blank line inside display math.
    PAR_IN_MATH = ("E0124", Error, "paragraph break in display math",
        "Display math and math environments may not contain blank lines.");
    /// SPEC §10: a construct of the preamble is still open at `\begin{document}`.
    DOCUMENT_SYNC = ("E0125", Error, "`\\begin{document}` inside an open construct",
        "`\\begin{document}` is a synchronisation point (SPEC §10): every construct of the \
         preamble still open there (a group, a definition body, a conditional) ends at it, \
         so the document body is never swallowed by a preamble error.");

    // ---- E02xx: macro / expansion errors ---------------------------------------------
    /// SPEC §4.1: `\newcommand` of an existing command.
    ALREADY_DEFINED = ("E0201", Error, "command already defined",
        "`\\newcommand` and `\\newenvironment` fail if the name is already defined \
         (SPEC §4.1). Use `\\renewcommand` to redefine it.");
    /// SPEC §4.1: `\renewcommand` of an undefined command.
    NOT_DEFINED = ("E0202", Error, "command not defined",
        "`\\renewcommand` and `\\renewenvironment` fail if the name is not defined \
         (SPEC §4.1). Use `\\newcommand` to define it.");
    /// SPEC §4.2: recursion limit.
    RECURSION_LIMIT = ("E0203", Error, "macro recursion limit exceeded",
        "Macro expansion is limited to a depth of 1000 (SPEC §4.2).");
    /// Expansion produced more output than the budget allows.
    EXPANSION_BUDGET = ("E0204", Error, "expansion budget exceeded",
        "Macro expansion produced more nodes than folio's limit; remaining macros are \
         left unexpanded.");
    /// D-002: user environment end code does not close what the begin code opened.
    ENV_TEMPLATE_MISMATCH = ("E0205", Error, "environment definition is unbalanced",
        "The end code of an environment definition must close, innermost first, the \
         environments its begin code leaves open (SPEC §4.1, D-002).");

    // ---- W00xx: syntax warnings ------------------------------------------------------
    /// SPEC §3.3: unknown command.
    UNKNOWN_COMMAND = ("W0001", Warning, "unknown command",
        "The command has no known signature. Following `[..]` and `{..}` groups are taken \
         as its arguments and it is rendered as its last mandatory argument (SPEC §3.3).");
    /// SPEC §3.3 analogue for environments.
    UNKNOWN_ENVIRONMENT = ("W0002", Warning, "unknown environment",
        "The environment has no known signature. Following `[..]` and `{..}` groups are \
         taken as its arguments and its body is rendered as is.");
    /// SPEC §5.8: unknown package.
    UNKNOWN_PACKAGE = ("W0003", Warning, "unknown package",
        "There is no native module for this package; it is ignored (SPEC §5.8).");
    /// D-006: `$$` display math.
    DOUBLE_DOLLAR = ("W0004", Warning, "`$$` display math is deprecated",
        "`$$..$$` is treated as `\\[..\\]` (SPEC §5.6, D-006).");
    /// SPEC §4.3: a later definition of a command used earlier.
    DEFINED_AFTER_USE = ("W0006", Warning, "command defined after use",
        "A definition is visible from its source position onward (SPEC §4.3); earlier \
         uses do not see it.");

    // ---- W01xx: unsupported constructs (SPEC §9.3) ------------------------------------
    /// §9.3: catcode changes.
    UNSUPPORTED_CATCODE = ("W0101", Warning, "unsupported: catcode change",
        "Character classes are fixed (SPEC §2.2, D-001); only `\\makeatletter` and verbatim \
         are supported (§9.3).");
    /// §9.3: `\expandafter`.
    UNSUPPORTED_EXPANDAFTER = ("W0102", Warning, "unsupported: `\\expandafter`",
        "Token-level expansion control is not part of folio (SPEC §9.3).");
    /// §9.3: `\csname`.
    UNSUPPORTED_CSNAME = ("W0103", Warning, "unsupported: `\\csname`",
        "Constructed command names are not part of folio (SPEC §9.3).");
    /// §9.3: `\edef`/`\xdef`.
    UNSUPPORTED_EDEF = ("W0104", Warning, "unsupported: `\\edef`",
        "Expanded definitions are not part of folio (SPEC §9.3); the body is treated as \
         an ordinary `\\def`.");
    /// §9.3: `\noexpand`.
    UNSUPPORTED_NOEXPAND = ("W0105", Warning, "unsupported: `\\noexpand`",
        "Token-level expansion control is not part of folio (SPEC §9.3).");
    /// §9.3: delimited `\def`.
    UNSUPPORTED_DELIMITED_DEF = ("W0106", Warning, "unsupported: delimited `\\def`",
        "Only undelimited parameters `#1#2..` are supported (SPEC §4.1, §9.3).");
    /// §9.3: primitive conditionals.
    UNSUPPORTED_PRIMITIVE_IF = ("W0107", Warning, "unsupported: primitive conditional",
        "Only the conditionals of SPEC §4.4 are supported (§9.3).");
    /// §9.3: `\output`.
    UNSUPPORTED_OUTPUT = ("W0108", Warning, "unsupported: `\\output`",
        "The output routine is not part of folio (SPEC §9.3).");
    /// §9.3: `\vsplit`, `\lastbox`.
    UNSUPPORTED_BOX_PRIMITIVE = ("W0109", Warning, "unsupported: low-level box primitive",
        "`\\vsplit` and `\\lastbox` are not part of folio (SPEC §9.3).");
    /// §9.3: `\loop..\repeat`.
    UNSUPPORTED_LOOP = ("W0110", Warning, "unsupported: `\\loop`",
        "`\\loop...\\repeat` is not part of folio (SPEC §9.3).");
    /// §4.1: a command body that opens or closes an environment without balancing it.
    UNSUPPORTED_UNBALANCED_BODY = ("W0111", Warning, "unsupported: unbalanced macro body",
        "A command whose body opens an environment without closing it (or closes one it \
         did not open) is token-level behaviour (SPEC §4.1, §9.3). Only environment \
         definitions may do this (D-002).");
    /// §9.3: other token-level primitives (`\afterassignment`, `\futurelet`, ...).
    UNSUPPORTED_PRIMITIVE = ("W0112", Warning, "unsupported: token-level primitive",
        "This TeX primitive manipulates tokens or the expansion process and is not part of \
         folio (SPEC §0, §9.3).");
    /// §5.8: a construct outside the class-author subset inside an executed package.
    PACKAGE_CONSTRUCT_SKIPPED = ("W0113", Warning, "package construct skipped",
        "A package or class file without a native module is executed in the class-author \
         subset (SPEC §5.8). This construct is outside the subset and was skipped; it does \
         not send the document to the fallback engine.");

    /// §9.3: the document class has no native module and could not be executed whole.
    UNSUPPORTED_CLASS = ("W0114", Warning, "unsupported document class",
        "folio has no native module for the class and its `.cls` was not executed in the \
         class-author subset (or only in part), so the layout is not the class's (SPEC \
         §9.3). With `--fallback=auto` the document is compiled by the fallback engine.");

    // ---- E03xx / W03xx: document model, resolution and layout (SPEC §5–§7)
    /// §5: an image file could not be found or read.
    DOC_IMAGE = ("E0301", Error, "image not found",
        "`\\includegraphics` names a file that does not exist (after `\\graphicspath` and \
         the extensions .pdf, .png, .jpg) or that cannot be read.");
    /// §6.4: a font could not be loaded.
    DOC_FONT = ("E0302", Error, "font not found",
        "The TFM file of a font selected by NFSS (SPEC §5.3, §6.4) was not found by kpathsea.");
    /// §5: a construct the document stage does not support yet.
    DOC_UNSUPPORTED = ("W0301", Warning, "not supported by the document stage",
        "The construct is recognised but has no native implementation yet; it is left out \
         of the output (SPEC §5).");
    /// §5.7: unknown document class.
    DOC_UNKNOWN_CLASS = ("W0302", Warning, "unknown document class",
        "Only the native class modules of SPEC §5.7 exist; others fall back to `article`.");
    /// §5.5, D-004: `\label` before `\caption` in a float.
    DOC_LABEL_BEFORE_CAPTION = ("W0303", Warning, "label before caption",
        "In a float, a `\\label` before the `\\caption` binds to the float in folio, not to \
         the enclosing section as in LaTeX (D-004).");
    /// §5.5: a reference to an undefined label.
    DOC_UNDEFINED_REF = ("W0304", Warning, "undefined reference",
        "No `\\label` with this key exists; `??` is printed (SPEC §5.5).");
    /// §7: a citation without a bibliography entry.
    DOC_UNDEFINED_CITE = ("W0305", Warning, "undefined citation",
        "No bibliography entry with this key exists; `?` is printed (SPEC §7).");
    /// §7: no fixpoint after the iteration limit.
    DOC_NO_FIXPOINT = ("W0306", Warning, "references did not converge",
        "Page-dependent values were still changing after 5 layout iterations; the last \
         iteration is kept (SPEC §7).");
    /// §6.1: a character the font does not have.
    DOC_MISSING_CHAR = ("W0307", Warning, "missing character",
        "The selected font has no glyph for this character in its encoding (SPEC §5.3).");
    /// floats.md §F.4: an `h` float specifier was changed to `ht`.
    DOC_FLOAT_SPEC = ("W0308", Warning, "float specifier changed",
        "An `h`-only float that does not fit here gets `t` added, as in LaTeX (floats.md §F.4).");
    /// §5.3: NFSS substituted a font shape.
    DOC_FONT_SUBST = ("W0310", Warning, "font shape substituted",
        "The requested font shape has no TFM; NFSS substitution picked another shape, \
         series or family, as LaTeX's font substitution does (SPEC §5.3).");
    /// §5.8: an `\\input` file was not found.
    DOC_INPUT = ("W0311", Warning, "input file not found",
        "`\\input`/`\\include` names a file that was not found in the project root or next to the main file; \
         it is skipped.");
    /// §5.7: `\caption` outside a float.
    DOC_CAPTION_OUTSIDE = ("W0312", Warning, "caption outside float",
        "A `\\caption` outside a float (or `\\captionof`) is LaTeX's error: as after LaTeX's recovery, its text is set as ordinary text, without a label or a number; with the caption package loaded its recovery drops the caption (SPEC §5.7).");
    /// §5.8 "Redefinitions", ADR-0017: a redefinition of a natively implemented command
    /// that folio neither expands nor reads.
    DOC_REDEF_NOT_FOLLOWED = ("W0313", Warning, "redefinition not followed",
        "A class, package or the preamble redefines a kernel command that folio implements \
         natively (`\\@makecaption`, `\\ps@headings`, `\\@begintheorem`, ...). folio follows a \
         redefinition by expanding it where the document calls the command, or by reading \
         the parameters it sets; this one is neither, so folio's own definition stays and \
         the output may differ from LaTeX's there (SPEC §5.8 \"Redefinitions\").");
    /// §6.1: an overfull box.
    DOC_OVERFULL = ("W0309", Warning, "overfull box",
        "A line or box is wider than its target width (SPEC §6.1).");
    /// §7.1: folio-bib `E0701`.
    BIB_SYNTAX = ("E0701", Error, ".bib syntax error",
        "A `.bib` entry or command is malformed; BibTeX's recovery skips the rest of it (SPEC §7.1).");
    /// §7.1: folio-bib `E0702`.
    BIB_REPEATED_ENTRY = ("E0702", Error, "repeated bibliography entry",
        "A database entry repeats an earlier key (compared case-insensitively); the first one is used (SPEC §7.1).");
    /// §7.1: folio-bib `E0703`.
    BIB_BAD_CROSSREF = ("E0703", Error, "bad crossref",
        "A `crossref` field names an entry that does not exist (SPEC §7.1).");
    /// §7.1: folio-bib `E0704`.
    BIB_CITATION = ("E0704", Error, "conflicting cite keys",
        "Two cite keys differ only in case, or `\\nocite{*}` appears twice (SPEC §7.1).");
    /// §7.1: folio-bib `E0710`.
    BIB_BST_SYNTAX = ("E0710", Error, ".bst syntax error",
        "The bibliography style has a syntax error; BibTeX skips to the next command (SPEC §7.1).");
    /// §7.1: folio-bib `E0711`.
    BIB_BST_EXEC = ("E0711", Error, ".bst execution error",
        "A style function failed (wrong literal types, empty stack, ...) (SPEC §7.1).");
    /// §7.1: folio-bib `E0712`.
    BIB_LIMIT = ("E0712", Error, "bibliography style limit",
        "The style exceeded the step, depth or string limit and was stopped (SPEC §7.1).");
    /// §7.1: folio-bib `E0713`.
    BIB_BST_STRUCTURE = ("E0713", Error, "bad style structure",
        "The style has no `read` command or another structural problem (SPEC §7.1).");
    /// §7.1: folio-bib `W0701`.
    BIB_UNDEFINED_STRING = ("W0701", Warning, "undefined @string",
        "An `@string` macro is undefined; it expands to nothing (SPEC §7.1).");
    /// §7.1: folio-bib `W0702`.
    BIB_UNKNOWN_ENTRY_TYPE = ("W0702", Warning, "unknown entry type",
        "The style does not define this entry type; `default.type` is used (SPEC §7.1).");
    /// §7.1: folio-bib `W0703`.
    BIB_EXTRA_FIELD = ("W0703", Warning, "repeated field",
        "A field is repeated in an entry; the first one wins (SPEC §7.1).");
    /// §7.1: folio-bib `W0704`.
    BIB_MISSING_ENTRY = ("W0704", Warning, "missing bibliography entry",
        "A cite key has no database entry (SPEC §7.1).");
    /// §7.1: folio-bib `W0705`.
    BIB_NESTED_CROSSREF = ("W0705", Warning, "nested crossref",
        "Nested cross references are not followed (SPEC §7.1).");
    /// §7.1: folio-bib `W0706`.
    BIB_RECURSIVE_STRING = ("W0706", Warning, "recursive @string",
        "A `@string` macro is used in its own definition (SPEC §7.1).");
    /// §7.1: folio-bib `W0710`.
    BIB_BST_WARNING = ("W0710", Warning, "style warning",
        "A warning from the style (`warning$`) or a harmless `.bst` problem (SPEC §7.1).");
    /// §7.1: folio-bib `W0711`.
    BIB_STRING_SIZE = ("W0711", Warning, "string truncated",
        "An entry or global string variable was truncated to its maximum size (SPEC §7.1).");
    /// §7.1: folio-bib `W0712`.
    BIB_NO_STYLE = ("W0712", Warning, "bibliography style not found",
        "The `\\bibliographystyle` or a `\\bibliography` database was not found; the bibliography is left out (SPEC §7.1).");

    // ---- E08xx / W08xx: data files and the environment (SPEC §8.1, §9.3) ----------
    /// §8.1: data files found in neither the folio data tree nor a TeX installation.
    DATA_MISSING = ("W0801", Warning, "data file not found",
        "Folio looks for fonts, `.fd` files, patterns, BibTeX styles and executed packages \
         in its data tree (`--data-dir`, `$FOLIO_DATA`, `<exe>/../share/folio/texmf`, \
         `/usr/share/folio/texmf`) and then in an installed TeX Live (SPEC §8.1). These \
         files were in neither. Install TeX Live (e.g. `apt install texlive-latex-extra \
         texlive-fonts-extra`), or put the files in a texmf tree named by `--data-dir`; \
         `folio doctor` shows the trees in use.");
    /// §9.3: the document needs the fallback engine, which needs TeX Live.
    FALLBACK_UNAVAILABLE = ("W0802", Warning, "fallback engine unavailable",
        "The document uses constructs outside folio's language (SPEC §9.3) and \
         `--fallback=auto` would hand it to an installed `pdflatex` (or `pdftex` for plain \
         TeX), but none was found on `PATH`. Folio compiles the document natively instead, \
         skipping those constructs. Install TeX Live (`texlive-latex-base`) to enable the \
         fallback, or pass `--fallback=never` to silence this warning.");
    /// §8.1, ADR-0013: a data file is in a pack that is not cached, and fetching is off.
    PACK_OFFLINE = ("W0803", Warning, "data pack not available offline",
        "The file is in one of folio's on-demand data packs (SPEC §8.1, ADR-0013), which is \
         not in the pack cache, and fetching is off (`--offline` or `FOLIO_OFFLINE=1`), or \
         the pack index itself is not available yet. The message names the pack and the \
         file. Compile once with the network, or run `folio fetch <doc>.tex` (or `folio \
         fetch --locked` with a `folio.lock`) and compile offline afterwards.");
    /// §8.1, ADR-0013: a pack could not be downloaded from any mirror.
    PACK_FETCH = ("W0804", Warning, "data pack could not be fetched",
        "Folio tried to download the named data pack from every mirror (`FOLIO_PACKS_URL`, \
         else the built-in ones) and none answered (SPEC §8.1, ADR-0013). The document is \
         compiled without the file. Check the network or the mirror list; `folio doctor` \
         shows the mirrors in use.");
    /// §8.1, ADR-0013: a pack or index failed verification.
    PACK_INTEGRITY = ("E0805", Error, "data pack or index rejected",
        "A downloaded data pack does not have the SHA-256 that the signed index gives it, \
         or the index's Minisign signature is not from a trusted key, or the index is not \
         the one this folio pins (SPEC §8.1, ADR-0013). Nothing unverified enters the \
         cache; the document is compiled without the file. A mirror may be corrupt or \
         compromised: try another one (`FOLIO_PACKS_URL`).");
    /// §8.1, ADR-0013: the file is only in a TeX Live package left out of the packs.
    PACK_EXCLUDED = ("W0806", Warning, "data file not redistributable as a pack",
        "The file is part of TeX Live, but its package was left out of folio's data packs \
         (SPEC §8.1, ADR-0013), because its licence is not on the redistribution \
         allow-list (non-free, or unknown in TeX Live's database), or because it was not \
         available when the index was built. The message gives the reason. Install TeX \
         Live, which folio searches after the packs.");
    /// §9.3: `--synctex` on a native compile.
    SYNCTEX_NATIVE = ("W0807", Warning, "no SyncTeX file for a native compile",
        "`--synctex` (also pdflatex's `-synctex=N`) asks for a `<doc>.synctex.gz` for \
         editor forward and inverse search. Folio writes one only when the document is \
         compiled by the fallback engine (SPEC §9.3); the native compiler does not write \
         SyncTeX data yet, so the PDF is written without it. Pass `--fallback=pdflatex` \
         (with TeX Live installed) for SyncTeX, or drop `--synctex` to silence this \
         warning.");
    /// §9.3: a tool the fallback driver needed is not installed.
    FALLBACK_TOOL_MISSING = ("W0808", Warning, "fallback tool not installed",
        "The fallback engine compiled the document (SPEC §9.3), and its driver found that \
         the document needs a tool after the engine run (bibtex or biber for the \
         bibliography, makeindex or splitindex for an index, makeglossaries for \
         glossaries) that is not on `PATH`. The PDF is written without what the tool \
         would have produced (an empty bibliography, a missing index). Install the tool \
         (it comes with TeX Live: `apt install texlive-binaries biber \
         texlive-latex-extra`).");

    // ---- E09xx: internal errors (folio bugs, never the document's fault) -----------
    /// SPEC §10: an internal inconsistency, e.g. a stage reported a code that is not
    /// registered here. The message is kept, not dropped.
    INTERNAL = ("E0901", Error, "internal error",
        "Folio reached a state that is a bug in folio, not in the document (for example, a stage reported an unregistered diagnostic code). The original message is shown; please report it (SPEC §10).");
    /// SPEC §9.3/§10: the document body has text but the native output has no page.
    EMPTY_OUTPUT = ("E0902", Error, "no page for a document with text",
        "The body of the document has text, yet folio produced no page. Errors are contained \
         (SPEC §10), so this is a folio bug; with `--fallback=auto` and an installed pdflatex \
         the document is compiled by the fallback engine instead (SPEC §9.3).");
}

/// Looks a code up by its identifier (e.g. `"E0101"`).
pub fn lookup(id: &str) -> Option<Code> {
    ALL.iter().copied().find(|c| c.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn s10_codes_are_unique_and_well_formed() {
        // SPEC §10: every message has a code `E0001`...
        let mut seen = HashSet::new();
        for c in ALL {
            assert!(seen.insert(c.id), "duplicate code {}", c.id);
            assert_eq!(c.id.len(), 5, "{}", c.id);
            let prefix = c.id.as_bytes()[0];
            assert!(c.id[1..].bytes().all(|b| b.is_ascii_digit()), "{}", c.id);
            match prefix {
                b'E' => assert!(
                    matches!(c.severity, Severity::Error | Severity::Fatal),
                    "{}",
                    c.id
                ),
                b'W' => assert_eq!(c.severity, Severity::Warning, "{}", c.id),
                _ => panic!("bad prefix in {}", c.id),
            }
            assert!(!c.title.is_empty() && !c.explanation.is_empty());
        }
        assert_eq!(lookup("E0101"), Some(UNMATCHED_CLOSE_BRACE));
        assert_eq!(lookup("X9999"), None);
    }
}
