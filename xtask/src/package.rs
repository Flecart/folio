//! `cargo xtask new-package <name>` and `cargo xtask package-check <name>`: the
//! package-author workflow (ADR-0016, `docs/PACKAGES.md`).
//!
//! `new-package` writes every place a new native package needs, from templates: the
//! module file `crates/folio-doc/src/packages/<name>.rs` (its `//!` header, the
//! `Module` with its signatures and LaTeX, one example handler and a spec test), its
//! `mod` line and `MODULES` entry, the manifest row and the generated `.sig` file
//! (`folio-syntax`), and a golden document with its line in `tests/golden.rs`. A name
//! the manifest already lists (a package that has a `.sig` but no module yet) keeps
//! its row, and the module starts from its `.sig` text.
//!
//! `package-check` compiles the package's golden document with folio and with
//! pdflatex and prints pages and the word similarity (the `conform` metrics), when TeX
//! Live is installed.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::conform::{det_env, metrics, pdftotext};
use crate::util::{self, Result};

const USAGE: &str =
    "cargo xtask new-package <name>   |   cargo xtask package-check <name> [--no-build]";

/// The Rust module name of package `name` (`revtex4-2` → `revtex4_2`).
fn ident(name: &str) -> String {
    name.replace(['-', '.'], "_")
}

fn read(p: &Path) -> Result<String> {
    std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))
}

fn write(p: &Path, s: &str) -> Result<()> {
    std::fs::write(p, s).map_err(|e| format!("{}: {e}", p.display()))?;
    eprintln!("  wrote {}", util::rel(p));
    Ok(())
}

/// `cargo xtask new-package <name>`.
pub fn new_package(args: &[String]) -> Result<()> {
    let [name] = args else {
        return Err(USAGE.into());
    };
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        || !name.starts_with(|c: char| c.is_ascii_lowercase())
    {
        return Err(format!(
            "`{name}`: a package name of lowercase letters, digits and `-`"
        ));
    }
    let root = util::root();
    let id = ident(name);
    let pkgs = root.join("crates/folio-doc/src/packages");
    let module = pkgs.join(format!("{id}.rs"));
    if module.exists() || pkgs.join(&id).is_dir() {
        return Err(format!("{} exists", util::rel(&module)));
    }
    let manifest_p = root.join("crates/folio-syntax/src/manifest.rs");
    let manifest = read(&manifest_p)?;
    let sig_p = root.join(format!("crates/folio-syntax/signatures/{name}.sig"));
    // a manifest row already? (`native("name", ..` / `module("name")` / `ignored("name")`)
    let listed = [
        format!("native(\"{name}\""),
        format!("module(\"{name}\")"),
        format!("ignored(\"{name}\")"),
        format!("name: \"{name}\""),
    ]
    .iter()
    .find(|p| manifest.contains(p.as_str()))
    .cloned();
    if let Some(row) = &listed {
        if row.starts_with("ignored") {
            return Err(format!(
                "the manifest lists `{name}` as `ignored`: make it `native(..)` by hand first"
            ));
        }
    }
    // the example command: TeX names are letters only
    let cmd = example_command(name);
    let signatures = if listed.is_some() && sig_p.exists() {
        read(&sig_p)?
    } else {
        format!("\\{cmd}  s m @targ=all\n")
    };
    let example = signatures.contains(&format!("\\{cmd} "));

    eprintln!("new package `{name}`:");
    write(&module, &module_template(name, &id, &signatures, example))?;
    // packages/mod.rs: the `mod` line and the MODULES entry
    let mod_p = pkgs.join("mod.rs");
    let m = read(&mod_p)?;
    write(&mod_p, &register_module(&m, &id)?)?;
    // the manifest row and the .sig
    if listed.is_none() {
        write(&manifest_p, &add_manifest_row(&manifest, name)?)?;
        write(&sig_p, &signatures)?;
    } else {
        eprintln!("  the manifest already lists `{name}`: row kept");
    }
    // the golden document
    let golden = root.join(format!("crates/folio-doc/tests/golden/pkg_{id}.tex"));
    if golden.exists() {
        eprintln!("  {} exists: kept", util::rel(&golden));
    } else {
        let body = if example {
            format!("\\{cmd}{{Plain}} and \\{cmd}*{{bold}} text.")
        } else {
            format!("% TODO: use every command of {name}\nText.")
        };
        write(
            &golden,
            &format!(
                "\\documentclass{{article}}\n\\usepackage{{{name}}}\n\\begin{{document}}\n{body}\n\\end{{document}}\n"
            ),
        )?;
        let g_p = root.join("crates/folio-doc/tests/golden.rs");
        let g = read(&g_p)?;
        write(&g_p, &register_golden(&g, &id)?)?;
    }
    eprintln!(
        "\nnext (docs/PACKAGES.md):\n\
         1. write the handlers in {m} (only `use super::api::prelude::*;` is needed)\n\
         2. after editing SIGNATURES: FOLIO_REGEN_SIGS=1 cargo test -p folio-doc --lib s5_8_module_signatures\n\
         3. cargo test -p folio-doc --lib {id}   (the module's spec tests)\n\
         4. INSTA_UPDATE=always cargo test -p folio-doc --test golden pkg_{id}; review the snapshots\n\
         5. cargo xtask package-check {name}   (folio vs pdflatex on the golden document)\n\
         6. a line in spec/SPEC.md §5.8, then cargo xtask codemap",
        m = util::rel(&module)
    );
    Ok(())
}

/// The module file of a new package.
/// The name of the scaffold's example command (`zz-demo` → `zzdemoexample`).
fn example_command(name: &str) -> String {
    let letters: String = name.chars().filter(char::is_ascii_lowercase).collect();
    format!("{letters}example")
}

fn module_template(name: &str, id: &str, signatures: &str, example: bool) -> String {
    let cmd = example_command(name);
    let hashes = if signatures.contains('"') { "#" } else { "" };
    let mut s = String::new();
    let _ = write!(
        s,
        "//! {name} (SPEC §5.8): TODO what the package does and what folio models of it.\n\
         //! TODO what this module does not own, and the file that does.\n\
         \n\
         use super::api::prelude::*;\n\
         \n\
         /// The module.\n\
         pub(crate) const MODULE: Module = Module {{\n    packages: &[\"{name}\"],\n"
    );
    if example {
        let _ = writeln!(s, "    commands: &[(&[\"{cmd}\"], example)],");
    } else {
        s.push_str("    commands: &[],\n");
    }
    let _ = write!(
        s,
        "    // preludes: &[(\"{name}\", r\"\\newcommand..\")], // its plain macros, as TeX\n    signatures: SIGNATURES,\n    ..Module::EMPTY\n}};\n\n\
         /// `signatures/{name}.sig`, generated from here\n\
         /// (`FOLIO_REGEN_SIGS=1 cargo test -p folio-doc --lib s5_8_module_signatures`):\n\
         /// one line per command or `{{environment}}`, its xparse signature and flags\n\
         /// (`folio-syntax/src/sigtable.rs`).\n\
         const SIGNATURES: &str = r{hashes}\"{signatures}\"{hashes};\n"
    );
    if example {
        let _ = write!(
            s,
            "\n/// `\\{cmd}*{{text}}`: TODO (an example handler: the text, in bold with `*`).\n\
             fn example(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {{\n    \
             let body = call.content(b, 1);\n    \
             out.push(if call.star(0) {{\n        \
             text_font(FontDecl::Series(Series::Bold), body)\n    \
             }} else {{\n        \
             group(body)\n    \
             }});\n    \
             true\n\
             }}\n"
        );
    }
    let cmd = if example {
        format!("\\{cmd}*{{x}}")
    } else {
        "x".into()
    };
    let _ = write!(
        s,
        "\n#[cfg(test)]\n\
         mod tests {{\n    \
         use crate::testing::compile_body;\n\n    \
         /// SPEC §5.8: TODO what the package must do.\n    \
         #[test]\n    \
         fn s5_8_{id}_example() {{\n        \
         let c = compile_body(\"{name}\", r\"{cmd}\");\n        \
         assert!(c.codes().is_empty(), \"{{:?}}\", c.codes());\n        \
         if let Some(t) = c.text() {{\n            \
         assert!(t.contains('x'), \"{{t}}\");\n        \
         }}\n    \
         }}\n\
         }}\n"
    );
    s
}

/// `mod <id>;` among the package modules (alphabetically) and `&<id>::MODULE,` at the
/// end of `MODULES`.
fn register_module(m: &str, id: &str) -> Result<String> {
    let mut lines: Vec<String> = m.lines().map(str::to_string).collect();
    // the package modules: the `mod` lines after `pub use splice::..`
    let start = lines
        .iter()
        .position(|l| l.starts_with("pub use splice::"))
        .ok_or("packages/mod.rs: no `pub use splice::` line")?
        + 1;
    let start = lines[start..]
        .iter()
        .position(|l| l.starts_with("mod ") || l.starts_with("pub(crate) mod "))
        .ok_or("packages/mod.rs: no package `mod` lines")?
        + start;
    let mut at = start;
    for (i, l) in lines.iter().enumerate().skip(start) {
        let Some(n) = l
            .strip_prefix("pub(crate) mod ")
            .or_else(|| l.strip_prefix("mod "))
            .and_then(|r| r.strip_suffix(';'))
        else {
            break;
        };
        if n > id {
            break;
        }
        at = i + 1;
    }
    lines.insert(at, format!("mod {id};"));
    let open = lines
        .iter()
        .position(|l| l.starts_with("pub(crate) const MODULES: &[&Module] = &["))
        .ok_or("packages/mod.rs: no `MODULES`")?;
    let close = lines[open..]
        .iter()
        .position(|l| l == "];")
        .ok_or("packages/mod.rs: `MODULES` is not closed")?
        + open;
    lines.insert(close, format!("    &{id}::MODULE,"));
    Ok(lines.join("\n") + "\n")
}

/// The manifest row, before the `never executed` section.
fn add_manifest_row(manifest: &str, name: &str) -> Result<String> {
    const MARK: &str = "    // keep: new-package inserts above this line.";
    let at = manifest
        .find(MARK)
        .ok_or("manifest.rs: no `// keep: new-package inserts above this line.` marker")?;
    let row = format!("    native(\"{name}\", sig!(\"{name}\"), &[]),\n");
    Ok(format!("{}{row}{}", &manifest[..at], &manifest[at..]))
}

/// `pkg_<id> => "pkg_<id>",` at the end of the per-package golden list.
fn register_golden(g: &str, id: &str) -> Result<String> {
    let block = g
        .find("mod packages {")
        .ok_or("tests/golden.rs: no `mod packages`")?;
    let end = g[block..]
        .find("\n    }\n")
        .ok_or("tests/golden.rs: the package list is not closed")?
        + block;
    Ok(format!(
        "{}\n        pkg_{id} => \"pkg_{id}\",{}",
        &g[..end],
        &g[end..]
    ))
}

/// `cargo xtask package-check <name> [--no-build]`.
pub fn package_check(args: &[String]) -> Result<()> {
    let mut name = None;
    let mut build = true;
    for a in args {
        match a.as_str() {
            "--no-build" => build = false,
            s if s.starts_with('-') => return Err(format!("unknown option `{s}`\n{USAGE}")),
            s => name = Some(s.to_string()),
        }
    }
    let name = name.ok_or(USAGE)?;
    let root = util::root();
    let id = ident(&name);
    let doc = root.join(format!("crates/folio-doc/tests/golden/pkg_{id}.tex"));
    if !doc.is_file() {
        return Err(format!("{}: no golden document", util::rel(&doc)));
    }
    if util::which("pdflatex").is_none() {
        return Err("package-check needs TeX Live's pdflatex".into());
    }
    if build {
        util::run(util::cargo().args(["build", "--release", "-p", "folio-cli"]))?;
    }
    let target =
        std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| root.join("target"), PathBuf::from);
    let folio = target.join("release/folio");
    let work = target.join(format!("package-check/{id}"));
    let _ = std::fs::remove_dir_all(&work);
    let timeout = Duration::from_secs(300);
    let mut results = Vec::new();
    for (engine, bin) in [("pdflatex", PathBuf::from("pdflatex")), ("folio", folio)] {
        let wd = work.join(engine);
        std::fs::create_dir_all(&wd).map_err(|e| e.to_string())?;
        std::fs::copy(&doc, wd.join("doc.tex")).map_err(|e| e.to_string())?;
        let mut cmd = Command::new(&bin);
        if engine == "pdflatex" {
            cmd.arg("-interaction=nonstopmode");
        } else {
            cmd.env("FOLIO_PACKS", "never").arg("--fallback=never");
        }
        cmd.arg("doc.tex");
        det_env(&mut cmd, &wd);
        let mut exit = util::run_with_timeout(&mut cmd, &wd.join("log.txt"), timeout);
        if engine == "pdflatex" {
            // a second run, for what LaTeX takes from the .aux (references, acronyms)
            exit = util::run_with_timeout(&mut cmd, &wd.join("log.txt"), timeout);
        }
        let pdf = wd.join("doc.pdf");
        if !pdf.is_file() {
            return Err(format!(
                "{engine} wrote no PDF ({}): see {}",
                exit.describe(),
                util::rel(&wd.join("log.txt"))
            ));
        }
        let text = pdftotext(&pdf, false)?;
        let pages = text.matches('\x0c').count();
        results.push((engine, metrics::words(&text), pages, wd));
    }
    let (_, ow, op, _) = &results[0];
    let (_, cw, cp, cwd) = &results[1];
    let (ratio, exact) = metrics::text_ratio(ow, cw, 0.5);
    println!(
        "pkg_{id}: pages pdflatex {op} folio {cp}; word similarity {}{ratio:.3} ({} vs {} words)",
        if exact { "" } else { "<" },
        ow.len(),
        cw.len()
    );
    let log = read(&cwd.join("log.txt")).unwrap_or_default();
    for l in log
        .lines()
        .filter(|l| l.starts_with("warning") || l.starts_with("error"))
    {
        println!("  folio: {l}");
    }
    println!("  PDFs: {}", util::rel(&work));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s5_8_scaffold_registers_in_order() {
        let m = "x\npub use splice::x;\n\nmod algorithmic;\npub(crate) mod beamer;\nmod lists;\n\npub(crate) const MODULES: &[&Module] = &[\n    &beamer::MODULE,\n];\n";
        let out = register_module(m, "foo").expect("registers");
        assert!(
            out.contains("pub(crate) mod beamer;\nmod foo;\nmod lists;"),
            "{out}"
        );
        assert!(
            out.contains("    &beamer::MODULE,\n    &foo::MODULE,\n];"),
            "{out}"
        );
        let g = "mod packages {\n    golden! { \"d\":\n        pkg_a => \"pkg_a\",\n    }\n}\n";
        let out = register_golden(g, "foo").expect("registers");
        assert!(
            out.contains("pkg_a => \"pkg_a\",\n        pkg_foo => \"pkg_foo\",\n    }"),
            "{out}"
        );
        let man = "a\n    // keep: new-package inserts above this line. Never executed: x\n";
        assert!(add_manifest_row(man, "foo")
            .expect("adds")
            .contains("    native(\"foo\", sig!(\"foo\"), &[]),\n    // keep: new-package"));
        let t = module_template("foo", "foo", "\\fooexample  s m @targ=all\n", true);
        assert!(t.starts_with("//! foo (SPEC §5.8)"));
        assert!(t.contains("fn s5_8_foo_example()"));
    }
}
