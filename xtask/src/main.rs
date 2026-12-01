//! `cargo xtask`: folio's repository automation.
//!
//! Every quality gate from `ENGINEERING.md` is a subcommand here, so CI, the pre-commit
//! hook and humans all run exactly the same thing. Run `cargo xtask help` for usage.

// Numeric code (SSIM, Myers, calendar maths) reads best with the textbook's short names.
#![allow(clippy::many_single_char_names, clippy::similar_names)]
// Counts and pixel sums here are far below 2^52, and the conformance driver and the CLI
// option struct are naturally long/flag-heavy; splitting them would not make them clearer.
#![allow(
    clippy::cast_precision_loss,
    clippy::too_many_lines,
    clippy::struct_excessive_bools
)]

mod bench;
mod bisect;
mod ci;
mod cideps;
mod codemap;
mod comments;
mod conform;
mod corpus;
mod deny;
mod difftest;
mod dist;
mod fuzz;
mod goal;
mod hooks;
mod lint;
mod package;
mod spec_coverage;
mod throughput;
mod util;

use std::process::ExitCode;

const USAGE: &str = "\
cargo xtask <command> [options]

Commands:
  ci                     all quality gates: fmt, clippy, test (FOLIO_REQUIRE_TEXLIVE=1),
                         doc, spec-coverage (--fail-under), codemap --check, comments, deny
  lint                   clippy tiers (core crates -D warnings, folio-testkit/xtask warn) and
                         the comment rule (plain comments need keep:, SAFETY:, TODO(name):,
                         SPEC §; doc comments always stay)
        [--fix-comments] [--list-comments] [--no-clippy]
  ci-deps [-v]           Debian packages whose TeX files the tests and `dist check` read
                         (traced golden/corpus/dist documents + dist/manifest.tsv core tier,
                         `dpkg -S`) vs the apt-get list of .github/workflows/ci.yml; fails
                         on a missing package; skipped without dpkg
  pre-commit             fast gates on the crates touched by staged files (used by the hook)
  spec-coverage          table of SPEC.md sections with/without tests
        [--fail-under N%] [-v|--verbose]
  codemap [--check]      regenerate docs/CODEMAP.md from the files' `//!` headers
  conform [DOCS..]       conformance suite (SPEC §9.2) against the oracle; visual-difference
                         flags (GAP/SHIFT/COLOR/SHAPE/LINKS, informational) per doc
        [--oracle BIN] [--cand BIN] [--no-build] [-j N] [--no-stress] [--no-visual]
        [--text-threshold R] [--ssim S] [--timeout SECS] [--refresh-oracle]
        [--record|--no-record] [--allow-dirty] [--self-test] [--deny-regressions] [-v|--verbose]
        [--perf-runs N (default 3, 0 = off)] [--perf-only]
        [--visual (print per-page flags)] [--sbs DIR (side-by-side PNGs of flagged pages)]
  corpus <SET|all> <cmd> [IDS..]
                         real-document corpus sets vs pdflatex (tests/corpus-sets/<SET>.toml:
                         arxiv, books, beamer; sources cached in $FOLIO_CORPUS_CACHE/<SET> or
                         ~/.cache/folio/corpus/<SET>, never in the repo):
        fetch            download + unpack (arXiv e-prints, pinned git commits, sha256-pinned
                         archives; 1 request / 3 s, cached)
        build-ref        pdflatex + bibtex/biber/makeindex/makeglossaries reference builds
                         [--timeout S] [-j N] [--force]
        run              folio vs reference: pages, similarity, visual flags, time/RSS,
                         diagnostics, crashes [--timeout S] [--no-build] [--force] [--bin F]
        report           target/corpus/report.md (per set + across sets, ranked gaps,
                         long-book scaling, worst documents)
        all              all four in order
        compare REF.pdf FOLIO.pdf  metrics + first divergence of any two PDFs (private
                         papers) [--src DIR] [--ref-log FILE] [--allow-ref-errors] [--sbs DIR]
  arxiv <cmd> [IDS..]    alias of `corpus arxiv <cmd>`
  bisect-package NAME    smallest line range of NAME.sty that makes folio drop or skip it
        [--doc FILE] [--sty FILE] [--bin FOLIO] [--class CLASS] [--keep]   (W0113)
  difftest <AREA|all>    differential layout test: generated documents (areas floats,
                         vspace, chapters, paragraphs), pdflatex vs folio marker positions, mismatch
                         classes ranked; --reduce shrinks each mismatch to reduced.tex
        [--n N] [--seed S] [-j J] [--reduce] [--keep DIR] [--bin F] [--no-build]
        [--tol PT] [--doc FILE].. [-v] [--list]
  goal [--refresh] [--json]  the project goal (docs/GOAL.md): gates G1 papers, G2 difftest,
                         G3 supported corpus, G4 fallback, G5 package management,
                         G6 engineering; PASS/FAIL/BLOCKED with what is failing; cached
        [--corpus] [--only G1,..] [--results FILE] [--bin F|--no-build] [-j N]
  deny                   cargo-deny licences/bans/sources (deny.toml); skipped if absent
  fuzz <target> [ARGS..] run a cargo-fuzz target (lex, parse, pipeline) on nightly
        [--list] [--time SECS]   (extra args are passed to libFuzzer)
  bench [ARGS..]         run criterion benches, store + diff a summary
  throughput             papers per minute with N compiles in parallel, folio vs pdflatex
        [--jobs 1,2,4,8] [--reps N] [--pdflatex] [--pdflatex-jobs L] [--doc FILE]..
        [--runs-per-build R] [--bin F|--no-build]  G1 papers config or --doc files
  dist [build]           the self-contained distribution (ADR-0010): release binary + the
        [--no-build] [--bin FILE] [--formats tar,deb] [--tiers core,extra]
        [--texmf-root DIR].. [--map FILE] [--allow-drift]
                         data trees from dist/manifest.tsv -> target/dist/*.tar.zst, *.deb
  dist manifest          regenerate dist/manifest.tsv (selection.txt + licenses.tsv + tlpdb)
        [--tlpdb FILE] [--texmf-root DIR]..
  dist check             compile tests/corpus + tests/dist from the data tree only (CI gate)
        [--data-dir DIR] [--bin FILE] [--doc FILE].. [--[no-]compare] [--strace]
  dist release           reproducible release build (RELEASING.md): source tarball with
        [--allow-dirty]  vendored crates, binary built from it offline in rust:1.86-bookworm,
        [--image IMAGE]  all packages -> target/release-artifacts/<debian-version>/
  install-hooks          git config core.hooksPath .githooks
  new-package <name>     scaffold a native package (ADR-0016, docs/PACKAGES.md): module file,
                         MODULES entry, manifest row + .sig, golden document + its test line
  package-check <name>   the package's golden document, folio vs pdflatex: pages and word
        [--no-build]     similarity (needs TeX Live)
  help                   this text
";

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        eprint!("{USAGE}");
        return ExitCode::from(2);
    }
    let cmd = args.remove(0);
    let result = match cmd.as_str() {
        "ci" => ci::ci(&args),
        "pre-commit" => ci::pre_commit(&args),
        "ci-deps" => cideps::main(&args),
        "spec-coverage" => spec_coverage::main(&args),
        "codemap" => codemap::main(&args),
        "lint" => lint::main(&args),
        "conform" => conform::main(&args),
        "corpus" => corpus::main(&args),
        "bisect-package" => bisect::main(&args),
        "difftest" => difftest::main(&args),
        "arxiv" => corpus::arxiv_alias(&args),
        "deny" => deny::main(&args),
        "fuzz" => fuzz::main(&args),
        "goal" => goal::main(&args),
        "bench" => bench::main(&args),
        "throughput" => throughput::main(&args),
        "dist" => dist::main(&args),
        "install-hooks" => hooks::install(),
        "new-package" => package::new_package(&args),
        "package-check" => package::package_check(&args),
        "help" | "-h" | "--help" => {
            print!("{USAGE}");
            Ok(())
        }
        other => Err(format!("unknown command `{other}`\n\n{USAGE}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("xtask: error: {e}");
            ExitCode::FAILURE
        }
    }
}
