//! Is the document's class supported? (SPEC §9.3, "Unsupported document classes").
//!
//! A class is *native* when the manifest gives it a module (§5.7: the standard classes,
//! the class modules, the class families), *executed* when its `.cls` ran in the
//! class-author subset (§5.8) without a skipped construct, and *unsupported* otherwise:
//! folio would lay the document out as `article` (no file, or a file that is not
//! executed), or with the class's own layout code partly skipped. `--fallback=auto`
//! hands unsupported classes to the fallback engine; natively they give `W0114`.

use folio_syntax::manifest::{self, Kind};
use folio_syntax::Expansion;

/// How folio supports the document class.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClassSupport {
    /// A class with a native module (or no `\documentclass` at all: plain TeX is
    /// decided elsewhere, §0).
    Native,
    /// A class file executed in the class-author subset (§5.8) down to a native class.
    Executed,
    /// Not supported: the document's layout would not be the class's.
    Unsupported(UnsupportedClass),
}

/// Why a class is unsupported.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnsupportedClass {
    /// The class the document names.
    pub name: String,
    pub gap: ClassGap,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClassGap {
    /// No module and no executed file: laid out as `article` (W0302).
    NoModule,
    /// The class file was executed, but this many of its constructs are outside the
    /// class-author subset and were skipped (W0113).
    Skipped(usize),
    /// The class file was executed but its region was dropped (§10), so no
    /// `\documentclass` took effect.
    Dropped,
}

impl UnsupportedClass {
    /// One line for diagnostics: what folio would do with the class.
    pub fn describe(&self) -> String {
        let n = &self.name;
        match self.gap {
            ClassGap::NoModule => {
                format!(
                    "document class `{n}` has no native module; it would be laid out as `article`"
                )
            }
            ClassGap::Skipped(k) => format!(
                "document class `{n}` is executed only in part ({k} construct(s) of its code \
                 are outside the class-author subset)"
            ),
            ClassGap::Dropped => {
                format!("the code of document class `{n}` could not be executed; it was dropped")
            }
        }
    }
}

/// `true` if folio lays out class `name` natively: the manifest gives it a module.
pub fn is_native_class(name: &str) -> bool {
    manifest::lookup(name).is_some_and(|s| s.kind == Kind::Class && s.module)
}

/// The support of the class of an expanded document. `named` is the class the main
/// file's `\documentclass` names (`None` for plain TeX): it is the answer when no
/// `\documentclass` took effect.
pub fn class_support(ex: &Expansion, named: Option<&str>) -> ClassSupport {
    let Some(dc) = &ex.document_class else {
        return match named {
            Some(n) => ClassSupport::Unsupported(UnsupportedClass {
                name: n.to_string(),
                gap: ClassGap::Dropped,
            }),
            None => ClassSupport::Native,
        };
    };
    let outer = dc.within.first().unwrap_or(&dc.name).clone();
    if !is_native_class(&dc.name) {
        return ClassSupport::Unsupported(UnsupportedClass {
            name: outer,
            gap: ClassGap::NoModule,
        });
    }
    if dc.within.is_empty() {
        return ClassSupport::Native;
    }
    let skipped = ex
        .unsupported
        .iter()
        .filter(|u| {
            u.package
                .is_some_and(|p| dc.within.iter().any(|w| w == ex.ast.str(p)))
        })
        .count();
    if skipped > 0 {
        ClassSupport::Unsupported(UnsupportedClass {
            name: outer,
            gap: ClassGap::Skipped(skipped),
        })
    } else {
        ClassSupport::Executed
    }
}

/// The class named by the first `\documentclass` of a source text, outside comments.
pub fn named_class(src: &str) -> Option<String> {
    let mut code = String::with_capacity(src.len() + 1);
    for l in src.lines() {
        code.push_str(strip_comment(l));
        code.push('\n');
    }
    let mut rest = code.as_str();
    while let Some(at) = rest.find("\\documentclass") {
        rest = &rest[at + "\\documentclass".len()..];
        if rest.starts_with(|c: char| c.is_ascii_alphabetic()) {
            continue;
        }
        let mut r = rest.trim_start();
        if let Some(o) = r.strip_prefix('[') {
            r = o[o.find(']')? + 1..].trim_start();
        }
        return brace_name(r);
    }
    None
}

fn brace_name(s: &str) -> Option<String> {
    let s = s.strip_prefix('{')?;
    let name = s[..s.find('}')?].trim();
    (!name.is_empty()).then(|| name.to_string())
}

fn strip_comment(line: &str) -> &str {
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'%' => return &line[..i],
            _ => i += 1,
        }
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    fn support(src: &str) -> ClassSupport {
        let (_sm, ast, _d) = folio_syntax::parse_str(src);
        let mut sink = folio_diag::DiagSink::new();
        let ex = folio_syntax::expand(&ast, &mut sink);
        class_support(&ex, named_class(src).as_deref())
    }

    #[test]
    fn s9_3_native_and_unknown_classes() {
        assert_eq!(support("\\documentclass{article}x"), ClassSupport::Native);
        assert_eq!(
            support("\\documentclass[conference]{IEEEtran}x"),
            ClassSupport::Native
        );
        assert_eq!(
            support("\\documentclass{moderncv}x"),
            ClassSupport::Unsupported(UnsupportedClass {
                name: "moderncv".into(),
                gap: ClassGap::NoModule
            })
        );
        assert_eq!(support("plain \\bye"), ClassSupport::Native);
    }

    #[test]
    fn s9_3_executed_classes() {
        // a class executed in the subset down to a native class is supported; one whose
        // own code had to be skipped is not
        let ok = "\\FolioPackage{mine}{}%\n\\LoadClass{article}\\def\\mine@x{1}\n\
                  \\FolioEndPackage{mine}x";
        assert_eq!(
            support(&ok.replace("\\LoadClass", "\\documentclass")),
            ClassSupport::Executed
        );
        let skipped = "\\FolioPackage{mine}{}%\n\\documentclass{article}\\catcode`\\@=11\n\
                       \\FolioEndPackage{mine}x";
        assert!(matches!(
            support(skipped),
            ClassSupport::Unsupported(UnsupportedClass {
                gap: ClassGap::Skipped(1),
                ..
            })
        ));
        // no \documentclass took effect although the source names one
        let (_sm, ast, _d) = folio_syntax::parse_str("x");
        let mut sink = folio_diag::DiagSink::new();
        let ex = folio_syntax::expand(&ast, &mut sink);
        assert!(matches!(
            class_support(&ex, Some("mine")),
            ClassSupport::Unsupported(UnsupportedClass {
                gap: ClassGap::Dropped,
                ..
            })
        ));
    }

    #[test]
    fn s9_3_named_class() {
        assert_eq!(
            named_class("% \\documentclass{no}\n\\documentclass{a}").as_deref(),
            Some("a")
        );
        assert_eq!(
            named_class("\\documentclass[11pt,\n  a4paper]{moderncv}").as_deref(),
            Some("moderncv")
        );
        assert_eq!(named_class("\\documentclassx{a}"), None);
        assert_eq!(named_class("plain"), None);
    }
}
