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
mod ci;
mod conform;
mod deny;
mod dist;
mod fuzz;
mod hooks;
mod spec_coverage;
mod util;

use std::process::ExitCode;

const USAGE: &str = "\
cargo xtask <command> [options]

Commands:
  ci                     all quality gates: fmt, clippy, test (FOLIO_REQUIRE_TEXLIVE=1),
                         doc, spec-coverage (--fail-under), deny
  pre-commit             fast gates on the crates touched by staged files (used by the hook)
  spec-coverage          table of SPEC.md sections with/without tests
        [--fail-under N%] [-v|--verbose]
  conform [DOCS..]       conformance suite (SPEC §9.2) against the oracle
        [--oracle BIN] [--cand BIN] [--no-build] [-j N] [--no-stress] [--no-visual]
        [--text-threshold R] [--ssim S] [--timeout SECS] [--refresh-oracle]
        [--record|--no-record] [--allow-dirty] [--self-test] [--deny-regressions] [-v|--verbose]
        [--perf-runs N (default 3, 0 = off)] [--perf-only]
  deny                   cargo-deny licences/bans/sources (deny.toml); skipped if absent
  fuzz <target> [ARGS..] run a cargo-fuzz target (lex, parse, pipeline) on nightly
        [--list] [--time SECS]   (extra args are passed to libFuzzer)
  bench [ARGS..]         run criterion benches, store + diff a summary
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
        "spec-coverage" => spec_coverage::main(&args),
        "conform" => conform::main(&args),
        "deny" => deny::main(&args),
        "fuzz" => fuzz::main(&args),
        "bench" => bench::main(&args),
        "dist" => dist::main(&args),
        "install-hooks" => hooks::install(),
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
