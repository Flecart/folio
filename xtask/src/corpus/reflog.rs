//! Reference validity (SPEC §9.2): a pdflatex reference whose main `.log` has TeX errors
//! reflects TeX's error recovery, not the document, so it is no reference. This file
//! parses the errors out of a log ([`tex_errors`]: `! …` lines, and the
//! `file:line: …` lines `-file-line-error` prints instead) and finds a reference's
//! errors ([`ref_errors`]: recorded by `build-ref` in `meta.json` as `tex_errors` and
//! `tex_error_list`, or read from `ref/<key>/work/<main>.log` for references built
//! before that). `run` copies them into `result.json`; `report` excludes such
//! documents from the metrics and lists them; `compare` refuses such a reference
//! unless `--allow-ref-errors` (all in `corpus/mod.rs`, `corpus/report.rs`).

use std::path::Path;

use serde_json::{json, Value};

/// Errors kept in `meta.json` / `result.json` per reference.
pub const KEEP: usize = 5;
/// TeX breaks log lines at this many bytes (`max_print_line`).
const LOG_WIDTH: usize = 79;

/// One TeX error of a log.
#[derive(Debug, Clone, PartialEq)]
pub struct TexError {
    /// The file and line (`-file-line-error` form, or the `l.N` of a `!` error).
    pub file: Option<String>,
    pub line: Option<u32>,
    pub msg: String,
}

impl TexError {
    pub fn to_json(&self) -> Value {
        json!({"file": self.file, "line": self.line, "msg": self.msg})
    }
    pub fn from_json(v: &Value) -> Option<TexError> {
        Some(TexError {
            file: v["file"].as_str().map(str::to_string),
            line: v["line"].as_u64().and_then(|l| u32::try_from(l).ok()),
            msg: v["msg"].as_str()?.to_string(),
        })
    }
    /// `file:line: msg`, as short as it gets.
    pub fn display(&self) -> String {
        match (&self.file, self.line) {
            (Some(f), Some(l)) => format!("{f}:{l}: {}", self.msg),
            (None, Some(l)) => format!("l.{l}: {}", self.msg),
            _ => self.msg.clone(),
        }
    }
}

/// `file:line: msg` of a `-file-line-error` line: a file name without spaces, a line
/// number, then the message.
fn file_line(l: &str) -> Option<(String, u32, String)> {
    let mut parts = l.splitn(3, ':');
    let (f, n, rest) = (parts.next()?, parts.next()?, parts.next()?);
    if f.is_empty() || f.contains(char::is_whitespace) || !rest.starts_with(' ') {
        return None;
    }
    let n: u32 = n.parse().ok()?;
    Some((f.to_string(), n, rest.trim().to_string()))
}

/// The TeX errors of a log, in order.
pub fn tex_errors(log: &str) -> Vec<TexError> {
    let lines: Vec<&str> = log.lines().collect();
    // a message broken at the log width continues on the next line
    let full = |i: usize, first: &str| -> String {
        let mut s = first.to_string();
        let mut k = i;
        while lines[k].len() == LOG_WIDTH && k + 1 < lines.len() {
            k += 1;
            s.push_str(lines[k]);
        }
        s.trim().to_string()
    };
    let mut out = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        if let Some(m) = l.strip_prefix("! ") {
            let line = lines[i + 1..].iter().take(30).find_map(|x| {
                let r = x.strip_prefix("l.")?;
                r.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
            });
            out.push(TexError {
                file: None,
                line,
                msg: full(i, m),
            });
        } else if let Some((f, n, _)) = file_line(l) {
            let m = full(i, l);
            let msg = m
                .split_once(&format!("{f}:{n}:"))
                .map_or(m.clone(), |x| x.1.trim().to_string());
            out.push(TexError {
                file: Some(f),
                line: Some(n),
                msg,
            });
        }
    }
    out
}

/// The `meta.json` fields of a reference's errors.
pub fn meta_fields(errs: &[TexError]) -> (Value, Value) {
    (
        json!(errs.len()),
        json!(errs
            .iter()
            .take(KEEP)
            .map(TexError::to_json)
            .collect::<Vec<_>>()),
    )
}

/// The main `.log` of a reference directory `ref/<key>` with meta `m`.
pub fn log_path(rdir: &Path, m: &Value) -> Option<std::path::PathBuf> {
    let main = m["main"].as_str()?;
    Some(rdir.join("work").join(main).with_extension("log"))
}

/// A reference's TeX errors: (count, the first few), from its `meta.json` when
/// `build-ref` recorded them, else from its log; `None` when neither says.
pub fn ref_errors(rdir: &Path, m: &Value) -> Option<(usize, Vec<TexError>)> {
    if let Some(n) = m["tex_errors"].as_u64() {
        let list = m["tex_error_list"]
            .as_array()
            .map(|v| v.iter().filter_map(TexError::from_json).collect())
            .unwrap_or_default();
        return Some((usize::try_from(n).unwrap_or(usize::MAX), list));
    }
    let log = std::fs::read(log_path(rdir, m)?).ok()?;
    let errs = tex_errors(&String::from_utf8_lossy(&log));
    Some((errs.len(), errs.into_iter().take(KEEP).collect()))
}

/// The `result.json` value of a reference's errors.
pub fn result_value(e: Option<&(usize, Vec<TexError>)>) -> Value {
    match e {
        Some((n, l)) => json!({
            "count": n,
            "first": l.iter().map(TexError::to_json).collect::<Vec<_>>(),
        }),
        None => Value::Null,
    }
}

/// A result's reference errors: (count, first error), when it has any.
pub fn of_result(r: &Value) -> Option<(usize, Option<TexError>)> {
    let n = usize::try_from(r["ref_errors"]["count"].as_u64()?).ok()?;
    (n > 0).then(|| {
        (
            n,
            r["ref_errors"]["first"]
                .as_array()
                .and_then(|v| v.first())
                .and_then(TexError::from_json),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC §9.2: a reference built with TeX errors is no reference.
    #[test]
    fn s9_2_tex_errors_of_both_log_styles() {
        let wrapped = format!("./sec/a.tex:62: LaTeX Error: The key 'x' is unknow{}", "");
        let wrapped = format!(
            "{wrapped}{}",
            "n".repeat(LOG_WIDTH.saturating_sub(wrapped.len()))
        );
        let log = format!(
            "(./main.tex\n! LaTeX Error: File `fontawesome6.sty' not found.\n\n\
             Type X to quit or <RETURN> to proceed,\nl.74 \\usepackage\n\
             {wrapped}\nand ignored.\n\
             Package hyperref Warning: Token not allowed on input line 5.\n\
             LaTeX Font Info:    External font `cmex10' loaded for size\n\
             /usr/share/x.sty:40: Undefined control sequence.\n"
        );
        let e = tex_errors(&log);
        assert_eq!(e.len(), 3);
        assert_eq!(e[0].line, Some(74));
        assert_eq!(e[0].file, None);
        assert_eq!(e[0].msg, "LaTeX Error: File `fontawesome6.sty' not found.");
        assert_eq!(e[1].file.as_deref(), Some("./sec/a.tex"));
        assert_eq!(e[1].line, Some(62));
        assert!(e[1].msg.ends_with("and ignored."), "{}", e[1].msg);
        assert_eq!(
            e[2].display(),
            "/usr/share/x.sty:40: Undefined control sequence."
        );
        assert!(tex_errors("Output written on main.pdf (3 pages).\n").is_empty());
    }

    #[test]
    fn s9_2_ref_errors_prefer_meta_then_log() {
        let m =
            json!({"tex_errors": 2, "tex_error_list": [{"file": null, "line": 3, "msg": "boom"}]});
        let (n, l) = ref_errors(Path::new("/nonexistent"), &m).expect("meta");
        assert_eq!((n, l[0].display()), (2, "l.3: boom".to_string()));
        assert!(ref_errors(Path::new("/nonexistent"), &json!({"main": "a.tex"})).is_none());
        let r = json!({"ref_errors": result_value(Some(&(n, l)))});
        assert_eq!(of_result(&r).map(|x| x.0), Some(2));
        assert_eq!(of_result(&json!({"ref_errors": {"count": 0}})), None);
    }
}
