# ADR-0004: Consuming slimtex crates
Status: superseded by ADR-0011 (2026-11-05): folio no longer depends on slimtex. Kept for
the history of the alpha.1 build.

**Decision.**
- folio depends on `slimtex-kpse`, `slimtex-fonts` and `slimtex-images` through a git dependency pinned to a `rev`.
- For co-development, a local, uncommitted `[patch]` (or `.cargo/config.toml` `paths`) points at `../slimtex`.
- The conformance history records the slimtex SHA.
- Nothing in folio may modify the slimtex tree. In particular, never run `cargo fmt --all`: it reformats path dependencies.

**Implementation (2026-11-05).**
- Root `Cargo.toml`: `git = "https://github.com/Flecart/slimtex"` (private repo; since 2026-11-05, previously `file:///home/flecart/slimtex`), `rev = "f3e7769…"`. The
  `file://` URL is temporary: there is no shared remote yet. Once slimtex is pushed to
  the Forgejo server (git.home.arpa), switch the URL to the Forgejo one, keeping the same
  `rev`, and update the `[patch."<url>"]` key in CONTRIBUTING.md to match. (Pending user
  decision; until then the CI runner cannot fetch slimtex.)
- The co-development override is the uncommitted `[patch."https://github.com/Flecart/slimtex"]`
  snippet in CONTRIBUTING.md.
- `cargo xtask conform` writes `"slimtex": <sha>` (or `path:<sha>[-dirty]` under the
  override) into each `tests/conformance/history.jsonl` line. It refuses `--record` on a
  dirty folio tree unless `--allow-dirty` is given, which flags the line `"dirty": true`.

**Why.**
- Path dependencies build against whatever the sibling working tree happens to contain. They also get no checksum in `Cargo.lock`, so past builds cannot be reproduced.
- On 2026-11-05 a `cargo fmt --all` silently rewrote 75 slimtex files.

**Rejected.**
- Vendoring: it doubles maintenance and invites forks of GPL code. Reconsider once slimtex is frozen.
- Publishing to crates.io: the API is shaped like C ports (getc/feof, i32 status codes) and is not ready for semver.

**Cost.** One extra step when changing both repos at once.

**Hosting (2026-11-05):**
- Both repos live as private repos on GitHub: Flecart/slimtex and Flecart/folio. The user chose GitHub over the VPN-only Forgejo, since it is reachable from CI.
- Cargo fetches through the git CLI (`net.git-fetch-with-cli`), so local `gh` auth works.
- CI (`.github/workflows/ci.yml`) needs the secret `SLIMTEX_TOKEN`, a read-only PAT.
- To bump slimtex: push slimtex, change `rev` in the root `Cargo.toml`, run `cargo update -p slimtex-kpse` (and the same in `fuzz/`), and commit both lockfiles.
