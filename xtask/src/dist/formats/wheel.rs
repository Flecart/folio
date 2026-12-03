//! PyPI wheels (PEP 427, PEP 491): `pip install folio-tex` installs the binary and the
//! data tree with no Python code in between. The binary goes to the wheel's
//! `.data/scripts/` (installed as `<prefix>/bin/folio`), the tree to
//! `.data/data/share/folio/texmf` (`<prefix>/share/folio/texmf`), which is where the CLI
//! looks for it beside its canonical executable (`folio_data::discover`): a venv,
//! `pip install --user`, pipx and `uv tool` installs all find it, symlinks included.
//!
//! The core tier is the platform wheel `folio_tex-<v>-py3-none-manylinux_2_<N>_<arch>.whl`
//! (`N` from the highest `GLIBC_2.N` the binary needs); the extra tier is the pure-data
//! `folio_tex_fonts_extra-<v>-py3-none-any.whl`, installed as `share/folio/texmf-extra`
//! (an add-on tree, `folio_data::extra_trees`). `folio-tex` always requires it (two
//! files keep each well under PyPI's 100 MB limit and share the fonts across platforms;
//! `pip install --no-deps folio-tex` is the lean install). There
//! is no sdist: a build needs TeX Live 2023's files; the source is the release tarball.
//!
//! The zip is written here, reproducibly: entries sorted, every time `SOURCE_DATE_EPOCH`,
//! fixed modes, deflate (`miniz_oxide`), `RECORD` last. Versions are PEP 440
//! (`version.rs`); a `+dirty` build is a local version, which PyPI refuses.

use super::{arch, glibc_of, install, Format, Payload};
use crate::dist::select::Tier;
use crate::util::{self, Result};
use folio_packs::gz::crc32;
use folio_packs::sha256::Sha256;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

pub struct Wheel;

/// The PyPI project name of a tier.
fn project(t: Tier) -> &'static str {
    match t {
        Tier::Core => "folio-tex",
        Tier::Extra => "folio-tex-fonts-extra",
    }
}

const SUMMARY: &str =
    "A fast LaTeX-document compiler: one run to PDF, no TeX Live needed (the folio binary)";

const DESCRIPTION: &str = "\
# folio

folio is a LaTeX-document compiler written in Rust. It reads the LaTeX you already
write and produces the PDF in **one run**: cross-references, citations, the BibTeX
bibliography, the index and glossaries are resolved in a single invocation. It ships
its own fonts and data, so it needs no TeX Live.

This package installs the `folio` command and its data tree; it has no Python API.

```sh
pip install folio-tex          # or: pipx install folio-tex / uv tool install folio-tex
folio paper.tex                # writes paper.pdf
folio doctor                   # which data tree is in use
```

It pulls in `folio-tex-fonts-extra` (cm-super, the URW fonts, Palatino, ...). For a
lean install without them, `pip install --no-deps folio-tex`: files a document needs
that the core tree lacks are then fetched on demand as signed data packs.

> **Alpha.** Expect rough edges and breaking changes between alpha releases.

Linux only for now (x86_64, glibc 2.35+). Other ways to install, the source and the
licences: <https://github.com/Flecart/folio-apt>.
";

impl Format for Wheel {
    fn name(&self) -> &'static str {
        "wheel"
    }

    fn build(&self, p: &Payload<'_>) -> Result<PathBuf> {
        let name = project(p.tier);
        let dist = name.replace('-', "_");
        let tag = match p.binary {
            Some(b) => platform_tag(b)?,
            None => "any".to_string(),
        };
        let stem = format!("{dist}-{}", p.pep440);
        let file = format!("{stem}-py3-none-{tag}.whl");

        let stage = p.work.join("wheel");
        install(p, &stage, "bin", "share")?;
        let data = format!("{stem}.data");
        let info = format!("{stem}.dist-info");
        let mut entries: Vec<Entry> = Vec::new();
        for path in util::walk(&stage, &|_| true) {
            let rel = path
                .strip_prefix(&stage)
                .map_err(|e| e.to_string())?
                .to_string_lossy()
                .into_owned();
            let target = if let Some(r) = rel.strip_prefix("bin/") {
                format!("{data}/scripts/{r}")
            } else if rel.starts_with("share/doc/") {
                continue;
            } else if let Some(r) = rel.strip_prefix("share/") {
                format!("{data}/data/share/{r}")
            } else {
                return Err(format!("wheel: unexpected staged file {rel}"));
            };
            let exe = rel.starts_with("bin/");
            let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            entries.push(Entry::new(target, bytes, exe)?);
        }

        let mut licenses = vec![("copyright".to_string(), p.copyright.as_bytes().to_vec())];
        if p.binary.is_some() {
            for f in ["LICENSE-MIT", "LICENSE-APACHE", "NOTICE.md", "COPYING"] {
                let src = util::root().join(f);
                let b = std::fs::read(&src).map_err(|e| format!("{}: {e}", src.display()))?;
                licenses.push((f.to_string(), b));
            }
        }
        for (f, b) in licenses {
            entries.push(Entry::new(format!("{info}/licenses/{f}"), b, false)?);
        }
        entries.push(Entry::new(
            format!("{info}/METADATA"),
            metadata(p, name).into_bytes(),
            false,
        )?);
        entries.push(Entry::new(
            format!("{info}/WHEEL"),
            format!(
                "Wheel-Version: 1.0\nGenerator: folio-xtask\nRoot-Is-Purelib: {}\nTag: py3-none-{tag}\n",
                p.binary.is_none()
            )
            .into_bytes(),
            false,
        )?);
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        let record_name = format!("{info}/RECORD");
        let mut record = String::new();
        for e in &entries {
            let _ = writeln!(
                record,
                "{},sha256={},{}",
                e.name,
                b64url(&e.sha256),
                e.data.len()
            );
        }
        let _ = writeln!(record, "{record_name},,");
        entries.push(Entry::new(record_name, record.into_bytes(), false)?);

        let out = p.out.join(file);
        let zip = write_zip(&mut entries, p.epoch)?;
        std::fs::write(&out, zip).map_err(|e| format!("{}: {e}", out.display()))?;
        Ok(out)
    }
}

/// `manylinux_2_<N>_<arch>` for the highest `GLIBC_2.N` the binary needs (PEP 600).
fn platform_tag(bin: &Path) -> Result<String> {
    let (machine, _) = arch();
    match glibc_of(bin)?.as_slice() {
        [2, minor, ..] => Ok(format!("manylinux_2_{minor}_{machine}")),
        other => Err(format!(
            "wheel: {} needs glibc {other:?}; a manylinux wheel needs a binary linked \
             against glibc 2.x",
            bin.display()
        )),
    }
}

/// The core metadata (version 2.1: a free-text `License`, since the bundle's data
/// licences have no SPDX expression; the texts are in `.dist-info/licenses/`).
fn metadata(p: &Payload<'_>, name: &str) -> String {
    let v = p.pep440;
    let mut m = format!(
        "Metadata-Version: 2.1\nName: {name}\nVersion: {v}\n\
         Project-URL: Homepage, https://flecart.github.io/folio/\n\
         Project-URL: Download, https://github.com/Flecart/folio-apt/releases\n\
         Keywords: latex,tex,pdf,typesetting\n\
         Classifier: Development Status :: 3 - Alpha\n\
         Classifier: Environment :: Console\n\
         Classifier: Operating System :: POSIX :: Linux\n\
         Classifier: Topic :: Text Processing :: Markup :: LaTeX\n"
    );
    if p.binary.is_some() {
        let _ = write!(
            m,
            "Summary: {SUMMARY}\n\
             License: GPL-2.0-or-later for the folio binary as a whole (its sources are \
             MIT OR Apache-2.0 except the files NOTICE.md lists); the bundled TeX Live \
             files keep their own licences (LPPL, GPL, OFL, public domain, ...), listed \
             in the copyright file\n\
             Requires-Dist: folio-tex-fonts-extra=={v}\n\
             Description-Content-Type: text/markdown\n\n{DESCRIPTION}"
        );
    } else {
        let _ = write!(
            m,
            "Summary: Extra fonts for folio (cm-super, URW and more from TeX Live 2023)\n\
             License: The licences of the bundled TeX Live files (LPPL, GPL, OFL, ...), \
             listed in the copyright file\n\
             Description-Content-Type: text/markdown\n\n\
             The extra data tree of [folio](https://pypi.org/project/folio-tex/), \
             installed with it.\n"
        );
    }
    m
}

/// One file of the wheel.
struct Entry {
    name: String,
    data: Vec<u8>,
    exe: bool,
    sha256: [u8; 32],
    crc: u32,
    /// The deflated data, or `None` to store it (when deflate does not help).
    deflated: Option<Vec<u8>>,
}

impl Entry {
    fn new(name: String, data: Vec<u8>, exe: bool) -> Result<Entry> {
        if name.contains([',', '"', '\n', '\\']) {
            return Err(format!("wheel: file name {name:?} cannot go in RECORD"));
        }
        let mut h = Sha256::default();
        h.update(&data);
        Ok(Entry {
            sha256: h.finish(),
            crc: crc32(&data),
            name,
            data,
            exe,
            deflated: None,
        })
    }
}

/// Unpadded URL-safe base64 (the hashes in `RECORD`, PEP 376/427).
fn b64url(b: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut s = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..=c.len() {
            s.push(A[((n >> (18 - 6 * i)) & 63) as usize] as char);
        }
    }
    s
}

/// MS-DOS date and time of a Unix time (UTC), clamped to 1980, the format's first year.
fn dos_time(epoch: u64) -> (u16, u16) {
    let days = i64::try_from(epoch / 86_400).unwrap_or(0);
    let secs = epoch % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    if y < 1980 {
        return (0, (1 << 5) | 1);
    }
    let date = ((y - 1980) << 9) | (m << 5) | d;
    let time = ((secs / 3600) << 11) | (((secs / 60) % 60) << 5) | ((secs % 60) / 2);
    (
        u16::try_from(time).unwrap_or(0),
        u16::try_from(date).unwrap_or(u16::MAX),
    )
}

/// Deflates the entries (in parallel) and writes the zip archive (no zip64: a wheel
/// stays far below 4 GiB and 65535 entries).
fn write_zip(entries: &mut [Entry], epoch: u64) -> Result<Vec<u8>> {
    let n = u16::try_from(entries.len()).map_err(|_| "wheel: too many files for a zip")?;
    let threads = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
    let chunk = entries.len().div_ceil(threads).max(1);
    std::thread::scope(|s| {
        for part in entries.chunks_mut(chunk) {
            s.spawn(move || {
                for e in part {
                    let d = miniz_oxide::deflate::compress_to_vec(&e.data, 9);
                    if d.len() < e.data.len() {
                        e.deflated = Some(d);
                    }
                }
            });
        }
    });
    let (time, date) = dos_time(epoch);
    let u32_of = |x: usize| u32::try_from(x).map_err(|_| "wheel: archive over 4 GiB".to_string());
    let mut out = Vec::new();
    let mut central = Vec::new();
    for e in entries.iter() {
        let (method, body): (u16, &[u8]) = match &e.deflated {
            Some(d) => (8, d),
            None => (0, &e.data),
        };
        let offset = u32_of(out.len())?;
        let name = e.name.as_bytes();
        let name_len = u16::try_from(name.len()).map_err(|_| "wheel: file name too long")?;
        let mode: u32 = if e.exe { 0o100_755 } else { 0o100_644 };
        let fields = |h: &mut Vec<u8>| -> Result<()> {
            h.extend_from_slice(&20u16.to_le_bytes());
            h.extend_from_slice(&0x0800u16.to_le_bytes());
            h.extend_from_slice(&method.to_le_bytes());
            h.extend_from_slice(&time.to_le_bytes());
            h.extend_from_slice(&date.to_le_bytes());
            h.extend_from_slice(&e.crc.to_le_bytes());
            h.extend_from_slice(&u32_of(body.len())?.to_le_bytes());
            h.extend_from_slice(&u32_of(e.data.len())?.to_le_bytes());
            h.extend_from_slice(&name_len.to_le_bytes());
            h.extend_from_slice(&0u16.to_le_bytes());
            Ok(())
        };
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        fields(&mut out)?;
        out.extend_from_slice(name);
        out.extend_from_slice(body);

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&((3u16 << 8) | 20).to_le_bytes());
        fields(&mut central)?;
        central.extend_from_slice(&[0; 6]);
        central.extend_from_slice(&(mode << 16).to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name);
    }
    let cd_offset = u32_of(out.len())?;
    let cd_size = u32_of(central.len())?;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&n.to_le_bytes());
    out.extend_from_slice(&n.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn b64url_matches_rfc4648_without_padding() {
        assert_eq!(b64url(b""), "");
        assert_eq!(b64url(b"f"), "Zg");
        assert_eq!(b64url(b"fo"), "Zm8");
        assert_eq!(b64url(b"foo"), "Zm9v");
        assert_eq!(b64url(&[0xfb, 0xff]), "-_8");
    }

    /// The epoch clamps to 1980-01-01; 1796042096 is 2026-11-30 12:34:56 UTC.
    #[test]
    fn dos_time_of_known_dates() {
        assert_eq!(dos_time(0), (0, (1 << 5) | 1));
        let (t, d) = dos_time(1_796_042_096);
        assert_eq!(d, ((2026 - 1980) << 9) | (11 << 5) | 30);
        assert_eq!(t, (12 << 11) | (34 << 5) | 28);
    }

    /// The archive reads back with Python's `zipfile` when python3 is installed.
    #[test]
    fn zip_reads_back() {
        let mut es = vec![
            Entry::new("a/x.txt".into(), b"hello hello hello hello".to_vec(), false)
                .expect("test setup"),
            Entry::new("bin/f".into(), vec![1, 2, 3], true).expect("test setup"),
        ];
        let zip = write_zip(&mut es, 1_795_005_296).expect("test setup");
        let dir = std::env::temp_dir().join(format!("folio-wheel-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("test setup");
        let f = dir.join("t.zip");
        std::fs::write(&f, zip).expect("test setup");
        let script = "import sys, zipfile\nz = zipfile.ZipFile(sys.argv[1])\n\
                      assert z.testzip() is None\n\
                      assert z.read('a/x.txt') == b'hello hello hello hello'\n\
                      assert (z.getinfo('bin/f').external_attr >> 16) & 0o111\n";
        let st = std::process::Command::new("python3")
            .args(["-I", "-c", script])
            .arg(&f)
            .status();
        let _ = std::fs::remove_dir_all(&dir);
        match st {
            Ok(st) => assert!(st.success(), "python zipfile rejected the archive"),
            Err(_) => eprintln!("python3 not installed; zip not read back"),
        }
    }
}
