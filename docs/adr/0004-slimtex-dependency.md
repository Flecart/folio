# ADR-0004: Consuming slimtex crates
Status: accepted (2026-11-05)

**Decision.**
- folio depends on `slimtex-kpse`, `slimtex-fonts` and `slimtex-images` through a git dependency pinned to a `rev`.
- For co-development, a local, uncommitted `[patch]` (or `.cargo/config.toml` `paths`) points at `../slimtex`.
- The conformance history records the slimtex SHA.
- Nothing in folio may modify the slimtex tree. In particular, never run `cargo fmt --all`: it reformats path dependencies.

**Why.**
- Path dependencies build against whatever the sibling working tree happens to contain. They also get no checksum in `Cargo.lock`, so past builds cannot be reproduced.
- On 2026-11-05 a `cargo fmt --all` silently rewrote 75 slimtex files.

**Rejected.**
- Vendoring: it doubles maintenance and invites forks of GPL code. Reconsider once slimtex is frozen.
- Publishing to crates.io: the API is shaped like C ports (getc/feof, i32 status codes) and is not ready for semver.

**Cost.** One extra step when changing both repos at once.
