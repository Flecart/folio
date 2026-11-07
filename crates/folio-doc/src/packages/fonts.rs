//! Font packages (SPEC §5.3): fontenc (the text encoding), lmodern, the PSNFSS
//! packages, libertine, newpxtext and the TeX Gyre text packages, the math font packages
//! (newtxmath, newpxmath, txfonts, pxfonts, kpfonts, libertinust1math: their math is
//! folio-math's setups, chosen in `math.rs`), which set `\rmdefault`, `\sfdefault` and `\ttdefault` (the families
//! of the text font commands), inconsolata (`\ttdefault` zi4), beramono (fvm, `scaled`) and upquote (accepted without effect:
//! verbatim quotes stay the typewriter font's).

use super::{Load, Module};
use crate::build::Builder;

/// A PSNFSS package: `(name, \rmdefault, \sfdefault, \ttdefault)`.
type Psnfss = (
    &'static str,
    Option<&'static str>,
    Option<&'static str>,
    Option<&'static str>,
);

/// The PSNFSS font packages with their `\rmdefault`, `\sfdefault`, `\ttdefault`.
const PSNFSS: &[Psnfss] = &[
    ("times", Some("ptm"), Some("phv"), Some("pcr")),
    ("mathptmx", Some("ptm"), None, None),
    ("mathptm", Some("ptm"), None, None),
    ("helvet", None, Some("phv"), None),
    ("courier", None, None, Some("pcr")),
    ("palatino", Some("ppl"), Some("phv"), Some("pcr")),
    ("mathpazo", Some("ppl"), None, None),
    ("newcent", Some("pnc"), Some("pag"), Some("pcr")),
    ("bookman", Some("pbk"), Some("pag"), Some("pcr")),
    ("charter", Some("bch"), None, None),
    ("avant", None, Some("pag"), None),
    ("inconsolata", None, None, Some("zi4")),
    // Bera Mono (its `.sty` runs a key-value option loop outside the subset)
    ("beramono", None, None, Some("fvm")),
    // text-font packages outside PSNFSS (their `.fd` files and metrics are TeX Live's)
    (
        "libertine",
        Some("LinuxLibertineT-TLF"),
        Some("LinuxBiolinumT-TLF"),
        Some("LinuxLibertineMonoT-TLF"),
    ),
    ("newpxtext", Some("zpltlf"), None, None),
    // newtxtext: tabular lining figures, TeX Gyre Heros at 0.94, its own typewriter
    ("newtxtext", Some("ntxtlf"), Some("qhv"), Some("ntxtt")),
    ("tgpagella", Some("qpl"), None, None),
    ("tgtermes", Some("qtm"), None, None),
    ("tgheros", None, Some("qhv"), None),
    ("tgschola", Some("qcs"), None, None),
    ("tgbonum", Some("qbk"), None, None),
    // math font packages that also set the text fonts
    ("txfonts", Some("txr"), Some("txss"), Some("txtt")),
    ("pxfonts", Some("pxr"), Some("pxss"), Some("pxtt")),
    ("kpfonts", Some("jkp"), Some("jkpss"), Some("jkptt")),
];

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &[
        "fontenc",
        "lmodern",
        "times",
        "mathptmx",
        "mathptm",
        "helvet",
        "courier",
        "palatino",
        "mathpazo",
        "newcent",
        "bookman",
        "charter",
        "avant",
        "inconsolata",
        "beramono",
        "libertine",
        "newpxtext",
        "newpxmath",
        "newtxtext",
        "tgpagella",
        "tgtermes",
        "tgheros",
        "tgschola",
        "tgbonum",
        "upquote",
        "newtxmath",
        "txfonts",
        "pxfonts",
        "kpfonts",
        "libertinust1math",
    ],
    load: Some(load),
    ..Module::EMPTY
};

fn load(b: &mut Builder<'_>, l: &Load<'_>) {
    let s = &mut b.settings;
    match l.name {
        "fontenc" => {
            if let Some(e) = l.options.last() {
                s.encoding.clone_from(e);
            }
        }
        "lmodern" => s.lmodern = true,
        // math font packages without text fonts: their math setup is chosen by
        // `math.rs::math_setup` from the loaded packages (SPEC §6.5)
        "newpxmath" | "newtxmath" | "libertinust1math" => {}
        name => {
            let Some(&(_, rm, sf, tt)) = PSNFSS.iter().find(|p| p.0 == name) else {
                return;
            };
            if name == "newpxtext" || name.starts_with("tg") {
                // these load `fontenc` with T1
                s.encoding = "T1".into();
            }
            for (key, v) in [("rmdefault", rm), ("sfdefault", sf), ("ttdefault", tt)] {
                if let Some(v) = v {
                    s.names.insert(key.to_string(), v.to_string());
                }
            }
            if name == "newtxtext" {
                // `\qhv@scale` = `\ntx@scale` × `helvratio` (0.94) for t1qhv.fd
                let ratio = l
                    .options
                    .iter()
                    .find_map(|o| o.trim().strip_prefix("helvratio="))
                    .unwrap_or("0.94");
                s.names.insert("qhv@scale".into(), ratio.trim().to_string());
            }
            if name == "beramono" {
                // `scaled` (0.9) or `scaled=f` sets \fvm@Scale for t1fvm.fd
                for o in l.options {
                    let o = o.trim();
                    if o == "scaled" {
                        s.names.insert("fvm@Scale".into(), "0.9".into());
                    } else if let Some(f) = o.strip_prefix("scaled=") {
                        s.names.insert("fvm@Scale".into(), f.trim().to_string());
                    }
                }
            }
            if name == "helvet" {
                // `scaled` (0.95) or `scaled=f` sets \Hv@scale for t1phv.fd
                for o in l.options {
                    let o = o.trim();
                    if o == "scaled" {
                        s.names.insert("Hv@scale".into(), "0.95".into());
                    } else if let Some(f) = o.strip_prefix("scaled=") {
                        s.names.insert("Hv@scale".into(), f.trim().to_string());
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    /// The PSNFSS table and the module list name the same packages.
    #[test]
    fn s5_3_psnfss_packages_are_listed() {
        for p in super::PSNFSS {
            assert!(super::MODULE.packages.contains(&p.0), "{}", p.0);
        }
    }
}
