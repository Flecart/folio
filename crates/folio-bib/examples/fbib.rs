//! A `bibtex`-like command for differential testing: `fbib <job>` reads `<job>.aux`
//! (`\citation`, `\bibdata`, `\bibstyle`) and writes `<job>.bbl`; messages go to stderr.

use folio_bib::{run_bytes, BibFile, Citations, Locator, Options};
use std::process::ExitCode;

fn arg_of<'a>(aux: &'a str, cmd: &str) -> Option<&'a str> {
    aux.lines()
        .find_map(|l| l.strip_prefix(cmd))
        .map(|r| r.trim_end_matches('}'))
}

fn main() -> ExitCode {
    let Some(job) = std::env::args().nth(1) else {
        eprintln!("usage: fbib <job>");
        return ExitCode::from(2);
    };
    let job = job.trim_end_matches(".aux").to_owned();
    let Ok(aux) = std::fs::read(format!("{job}.aux")) else {
        eprintln!("cannot read {job}.aux");
        return ExitCode::from(2);
    };
    let aux = String::from_utf8_lossy(&aux).into_owned();
    let loc = Locator::new();
    let Some(style) = arg_of(&aux, "\\bibstyle{") else {
        eprintln!("no \\bibstyle");
        return ExitCode::from(2);
    };
    let Some(path) = loc.find_style(style) else {
        eprintln!("style {style} not found");
        return ExitCode::from(2);
    };
    let bst = std::fs::read(path).unwrap_or_default();
    let mut bibs = Vec::new();
    for name in arg_of(&aux, "\\bibdata{").unwrap_or("").split(',') {
        match loc.find_database(name) {
            Some(p) => {
                let src = std::fs::read(&p).unwrap_or_default();
                bibs.push(BibFile::parse_bytes(&format!("{name}.bib"), &src));
            }
            None => eprintln!("database {name} not found"),
        }
    }
    let bbl = run_bytes(
        &bst,
        &Citations::from_aux(&aux),
        &bibs,
        &Options::named(style),
    );
    for m in &bbl.messages {
        eprintln!("{m}");
    }
    if std::fs::write(format!("{job}.bbl"), &bbl.bytes).is_err() {
        return ExitCode::from(2);
    }
    ExitCode::SUCCESS
}
