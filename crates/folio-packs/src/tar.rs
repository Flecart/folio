//! The canonical pack tar (ADR-0013): POSIX ustar, regular files only, sorted by path,
//! mode 0644, uid and gid 0, empty user and group names, mtime 0, and two zero blocks at
//! the end. A pack's identity is the SHA-256 of this byte stream, so the same files give
//! the same pack on any machine, and a cached (extracted) pack can be checked against the
//! signed index by writing its tar again ([`write()`]).

use std::path::Path;

/// The marker file at the root of every pack: what it is, where it comes from, its
/// licence and where the complete work is.
pub const NOTICE: &str = "FOLIO-PACK";

/// The top-level directories a pack may write to (plus [`NOTICE`]).
pub const ALLOWED_TOP: &[&str] = &["tex", "fonts", "bibtex"];

fn octal(field: &mut [u8], v: u64) {
    let s = format!("{v:0w$o}", w = field.len() - 1);
    field[..s.len()].copy_from_slice(s.as_bytes());
    field[s.len()] = 0;
}

/// Splits `path` into ustar's (prefix, name).
fn split(path: &str) -> Result<(&str, &str), String> {
    if path.len() <= 100 {
        return Ok(("", path));
    }
    for (i, c) in path.char_indices() {
        if c == '/' && i <= 155 && path.len() - i - 1 <= 100 {
            return Ok((&path[..i], &path[i + 1..]));
        }
    }
    Err(format!("{path}: too long for a ustar header"))
}

/// The 512-byte header of a regular file.
fn header(path: &str, size: u64) -> Result<[u8; 512], String> {
    let (prefix, name) = split(path)?;
    let mut h = [0u8; 512];
    h[..name.len()].copy_from_slice(name.as_bytes());
    octal(&mut h[100..108], 0o644);
    octal(&mut h[108..116], 0);
    octal(&mut h[116..124], 0);
    octal(&mut h[124..136], size);
    octal(&mut h[136..148], 0);
    h[156] = b'0';
    h[257..263].copy_from_slice(b"ustar\0");
    h[263..265].copy_from_slice(b"00");
    h[345..345 + prefix.len()].copy_from_slice(prefix.as_bytes());
    h[148..156].fill(b' ');
    let sum: u32 = h.iter().map(|&b| u32::from(b)).sum();
    let s = format!("{sum:06o}\0 ");
    h[148..156].copy_from_slice(s.as_bytes());
    Ok(h)
}

/// Is `path` a safe pack path (relative, no `.`/`..`/empty components, under an
/// allowed top directory or the notice)?
pub fn safe_path(path: &str) -> bool {
    if path == NOTICE {
        return true;
    }
    let mut parts = path.split('/');
    let top = parts.next().unwrap_or("");
    ALLOWED_TOP.contains(&top)
        && path.split('/').count() >= 2
        && path
            .split('/')
            .all(|c| !c.is_empty() && c != "." && c != ".." && !c.contains('\\'))
        && !path.bytes().any(|b| b < 0x20)
}

/// Writes the canonical tar of `files` (path, content); they are sorted here.
pub fn write(files: &mut [(String, Vec<u8>)]) -> Result<Vec<u8>, String> {
    files.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    let mut out = Vec::with_capacity(files.iter().map(|f| f.1.len() + 1024).sum::<usize>() + 1024);
    for w in files.windows(2) {
        if w[0].0 == w[1].0 {
            return Err(format!("{}: twice in one pack", w[0].0));
        }
    }
    for (p, data) in files.iter() {
        if !safe_path(p) {
            return Err(format!("{p}: not a pack path"));
        }
        out.extend_from_slice(&header(p, data.len() as u64)?);
        out.extend_from_slice(data);
        let pad = (512 - data.len() % 512) % 512;
        out.resize(out.len() + pad, 0);
    }
    out.resize(out.len() + 1024, 0);
    Ok(out)
}

/// Writes the canonical tar of the extracted pack at `dir` (every regular file under
/// it), to check it against its hash.
pub fn write_dir(dir: &Path) -> Result<Vec<u8>, String> {
    let mut files = Vec::new();
    walk(dir, dir, &mut files)?;
    write(&mut files)
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) -> Result<(), String> {
    let rd = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for e in rd {
        let e = e.map_err(|e| e.to_string())?;
        let t = e.file_type().map_err(|e| e.to_string())?;
        let p = e.path();
        if t.is_dir() {
            walk(root, &p, out)?;
        } else if t.is_file() {
            let rel = p
                .strip_prefix(root)
                .map_err(|e| e.to_string())?
                .to_string_lossy()
                .into_owned();
            let data = std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))?;
            out.push((rel, data));
        } else {
            return Err(format!("{}: not a regular file", p.display()));
        }
    }
    Ok(())
}

fn parse_octal(f: &[u8]) -> Result<u64, String> {
    let s: String = f
        .iter()
        .take_while(|&&c| c != 0 && c != b' ')
        .map(|&c| c as char)
        .collect();
    u64::from_str_radix(s.trim(), 8).map_err(|_| "bad octal field".to_string())
}

/// Reads a canonical pack tar: the files as (path, byte range in `tar`). Anything but a
/// sequence of safe regular files in ascending order, then the end blocks, is rejected.
pub fn read(tar: &[u8]) -> Result<Vec<(String, std::ops::Range<usize>)>, String> {
    let mut out: Vec<(String, std::ops::Range<usize>)> = Vec::new();
    let mut pos = 0;
    loop {
        let h = tar.get(pos..pos + 512).ok_or("truncated tar")?;
        if h.iter().all(|&b| b == 0) {
            if tar.len() != pos + 1024 || tar[pos..].iter().any(|&b| b != 0) {
                return Err("data after the end of the tar".into());
            }
            return Ok(out);
        }
        if &h[257..263] != b"ustar\0" || h[156] != b'0' {
            return Err("not a ustar regular file".into());
        }
        let cstr = |f: &[u8]| {
            let e = f.iter().position(|&c| c == 0).unwrap_or(f.len());
            String::from_utf8(f[..e].to_vec()).map_err(|_| "non-UTF-8 name".to_string())
        };
        let (name, prefix) = (cstr(&h[..100])?, cstr(&h[345..500])?);
        let path = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        if !safe_path(&path) {
            return Err(format!("unsafe path `{path}`"));
        }
        if let Some((last, _)) = out.last() {
            if last.as_bytes() >= path.as_bytes() {
                return Err("files out of order".into());
            }
        }
        let size = usize::try_from(parse_octal(&h[124..136])?).map_err(|e| e.to_string())?;
        let start = pos + 512;
        let end = start.checked_add(size).ok_or("bad size")?;
        if end > tar.len() {
            return Err("truncated tar".into());
        }
        out.push((path, start..end));
        pos = end + (512 - size % 512) % 512;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ADR-0013: the canonical tar round-trips and rejects unsafe paths.
    #[test]
    fn s8_1_canonical_tar() {
        let long = format!("tex/latex/{}/x.sty", "d".repeat(120));
        let mut files = vec![
            ("tex/latex/b/b.sty".to_string(), b"bb".to_vec()),
            ("FOLIO-PACK".to_string(), b"notice\n".to_vec()),
            (long.clone(), vec![7u8; 600]),
        ];
        let t = write(&mut files).expect("writes");
        assert_eq!(t.len() % 512, 0);
        let r = read(&t).expect("reads");
        let names: Vec<&str> = r.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(
            names,
            vec!["FOLIO-PACK", "tex/latex/b/b.sty", long.as_str()]
        );
        assert_eq!(&t[r[1].1.clone()], b"bb");
        assert!(!safe_path("../etc/passwd"));
        assert!(!safe_path("tex/../../x"));
        assert!(!safe_path("/tex/x"));
        assert!(!safe_path("scripts/x.lua"));
        let mut bad = vec![("tex/a/../b".to_string(), vec![])];
        assert!(write(&mut bad).is_err());
        let mut t2 = t.clone();
        t2.push(1);
        assert!(read(&t2).is_err());
    }
}
