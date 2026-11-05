//! Dumps folio's box for a formula (debugging aid): `mathdump [-d] 'x^2'`.
#[path = "../tests/common/mod.rs"]
mod common;

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let display = args.first().is_some_and(|a| a == "-d");
    if display {
        args.remove(0);
    }
    let size = if args.first().is_some_and(|a| a.starts_with("-s")) {
        args.remove(0)[2..].parse().unwrap_or(10)
    } else {
        10
    };
    let env = common::env(size).expect("fonts");
    let b = common::typeset(&env, &args.join(" "), display);
    print!("{}", folio_layout::dump::dump_box(&b, true, &env.store));
}
