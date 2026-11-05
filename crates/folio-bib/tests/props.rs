//! Property tests (SPEC §7.1): the parser and the interpreter never panic, and every
//! style run terminates (runaway styles hit the step limit).

use folio_bib::{run, run_bytes, BibFile, Citations, Options, Severity};
use proptest::prelude::*;

fn bib_soup() -> impl Strategy<Value = String> {
    let atoms = prop::sample::select(vec![
        "@",
        "@misc",
        "@string",
        "@preamble",
        "@comment",
        "{",
        "}",
        "(",
        ")",
        "\"",
        "#",
        ",",
        "=",
        " ",
        "\n",
        "\t",
        "\r",
        "%",
        "key",
        "title",
        "author",
        "jan",
        "crossref",
        "a and b",
        "{\\\"o}",
        "1999",
        "é",
        "x",
    ]);
    prop::collection::vec(atoms, 0..80).prop_map(|v| v.concat())
}

fn bst_soup() -> impl Strategy<Value = String> {
    let atoms = prop::sample::select(vec![
        "ENTRY",
        "FUNCTION",
        "INTEGERS",
        "STRINGS",
        "MACRO",
        "READ",
        "EXECUTE",
        "ITERATE",
        "REVERSE",
        "SORT",
        "{",
        "}",
        " ",
        "\n",
        "%",
        "\"s\"",
        "#1",
        "#-2",
        "#0",
        "'f",
        "f",
        "g",
        "{f}",
        "{g}",
        "{title}",
        "{ title author }",
        "{ }",
        "{ x }",
        "title",
        "author",
        "cite$",
        "while$",
        "if$",
        "call.type$",
        "skip$",
        "pop$",
        "duplicate$",
        "swap$",
        "*",
        "+",
        "-",
        ":=",
        "'x",
        "x",
        "=",
        ">",
        "<",
        "write$",
        "newline$",
        "format.name$",
        "change.case$",
        "\"t\"",
        "purify$",
        "substring$",
        "text.prefix$",
        "width$",
        "text.length$",
        "num.names$",
        "add.period$",
        "empty$",
        "missing$",
        "int.to.str$",
        "int.to.chr$",
        "chr.to.int$",
        "preamble$",
        "quote$",
        "stack$",
        "top$",
        "type$",
        "warning$",
        "sort.key$",
        "{ff~}{vv~}{ll}{, jj}",
        "\"{ff}\"",
        "default.type",
        "{default.type}",
    ]);
    prop::collection::vec(atoms, 0..120).prop_map(|v| v.join(" "))
}

const BIB: &str = "@string{s = \"x\"}\n@article{a, author = {Ann Author and Bo {von} Bee}, title = {T: {X}}, year = 2001}\n@book{b, title = s # {y}, crossref = {a}}\n";

fn small_limits() -> Options {
    Options {
        step_limit: 200_000,
        depth_limit: 64,
        max_strings: 20_000,
        ..Options::named("fuzz")
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 300, ..ProptestConfig::default() })]

    // SPEC §7.1: the .bib parser never panics
    #[test]
    fn s7_1_bib_parser_never_panics(src in bib_soup()) {
        let f = BibFile::parse("p.bib", &src);
        for e in f.entries() {
            prop_assert!(e.span.start <= e.span.end && e.span.end <= src.len());
        }
        let _ = run("ENTRY{title author}{}{}READ", &Citations::from_keys(["*"]), &[f], &small_limits());
    }

    #[test]
    fn s7_1_bib_parser_never_panics_on_bytes(src in prop::collection::vec(any::<u8>(), 0..400)) {
        let _ = BibFile::parse_bytes("p.bib", &src);
    }

    // SPEC §7.1: random styles never panic and always terminate
    #[test]
    fn s7_1_interpreter_never_panics(bst in bst_soup()) {
        let bibs = [BibFile::parse("b.bib", BIB)];
        let _ = run(&bst, &Citations::from_keys(["*"]), &bibs, &small_limits());
    }

    #[test]
    fn s7_1_interpreter_never_panics_on_bytes(bst in prop::collection::vec(any::<u8>(), 0..400)) {
        let bibs = [BibFile::parse("b.bib", BIB)];
        let _ = run_bytes(&bst, &Citations::from_keys(["a", "*"]), &bibs, &small_limits());
    }
}

// SPEC §7.1: a style that loops forever is stopped by the step limit
#[test]
fn s7_1_infinite_loop_hits_step_limit() {
    let bst = "ENTRY{}{}{} FUNCTION{f}{ {#1} {skip$} while$ } READ EXECUTE{f}";
    let bbl = run(bst, &Citations::new(), &[], &small_limits());
    assert_eq!(bbl.worst(), Some(Severity::Fatal));
    assert!(bbl.messages.iter().any(|m| m.code == "E0712"));
}

// SPEC §7.1: unbounded recursion through call.type$ is stopped by the depth limit
#[test]
fn s7_1_recursion_hits_depth_limit() {
    let bst = "ENTRY{}{}{} FUNCTION{misc}{ call.type$ } READ ITERATE{call.type$}";
    let bibs = [BibFile::parse("b.bib", "@misc{a, title={x}}")];
    let bbl = run(bst, &Citations::from_keys(["a"]), &bibs, &small_limits());
    assert!(bbl.messages.iter().any(|m| m.code == "E0712"));
}

// SPEC §7.1: a style that piles strings on the stack stops like BibTeX's max_strings
#[test]
fn s7_1_string_capacity_stops_runaway_stack() {
    let bst = "ENTRY{}{}{} FUNCTION{f}{ {#1} {\"x\" \"y\" *} while$ } READ EXECUTE{f}";
    let bbl = run(bst, &Citations::new(), &[], &small_limits());
    assert!(bbl
        .messages
        .iter()
        .any(|m| m.text.contains("number of strings")));
}
