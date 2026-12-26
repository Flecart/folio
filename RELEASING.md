# Releasing folio

Releases are built in this repository and published from the separate
**[Flecart/folio-apt](https://github.com/Flecart/folio-apt)** repository (local checkout:
`~/folio-apt`). That repository holds the GitHub releases, and the signed APT repository on
its `gh-pages` branch, served at <https://flecart.github.io/folio-apt>.

| | form | example |
|---|---|---|
| `Cargo.toml` `[workspace.package] version` | semver | `0.1.0-alpha.1` |
| git tag (folio and folio-apt) | `v` + semver | `v0.1.0-alpha.1` |
| Debian version, artifact names, `publish.sh` argument | Debian | `0.1.0~alpha1` |
| GitHub release asset names | semver | `folio_0.1.0-alpha.1_amd64.deb` |
| PyPI wheels (`folio-tex`) | PEP 440 | `folio_tex-0.1.0a1-py3-none-manylinux_2_35_x86_64.whl` |

The mapping is implemented once, in `xtask/src/dist/version.rs`, and its tests check the
order with `dpkg --compare-versions`. `~` sorts before everything, so
`0.1.0~alpha1 < 0.1.0~alpha2 < 0.1.0~beta1 < 0.1.0~rc1 < 0.1.0`. The semver spelling
`0.1.0-alpha.1` is not usable as a Debian version: dpkg would read it as `0.1.0`
revision `alpha.1`, which sorts *after* the final `0.1.0`. Only `alpha`, `beta` and `rc`
pre-releases are accepted, each with a number.

## 1. Bump the version
1. Set `version` in `[workspace.package]` in the root `Cargo.toml`, for example
   `0.1.0-alpha.2`. Every crate inherits it.
2. Run `cargo check` so that `Cargo.lock` picks up the new version.
3. Commit, then tag the commit: `git tag -s v0.1.0-alpha.2`, and push the tag.

`folio --version` then prints `folio 0.1.0-alpha.2 (alpha) commit <12-hex>`.
`crates/folio-cli/build.rs` embeds the commit. It takes `FOLIO_GIT_COMMIT` if set (the
source tarball sets it in `.cargo/config.toml`), and otherwise runs `git rev-parse`.

## 2. Build: `cargo xtask dist release`
Run this on a clean checkout of the tagged commit, on a machine with:
- rootless podman;
- `dpkg-deb`, `zstd`, `binutils`;
- the TeX Live 2023 trees, which `cargo xtask dist` copies the data files from (ADR-0010);
- git access to every git dependency, for `cargo vendor`. For 0.1.0-alpha.1 this is the
  private `Flecart/slimtex`. If the fetch fails, `cargo vendor` falls back to the local
  cargo cache.

```sh
cargo xtask dist release
```

It refuses to run on a dirty tree. `--allow-dirty` builds the working tree, tracked files
plus untracked files that are not ignored, through a temporary git index. That build is
versioned `0.1.0~alpha1+dirty` and is for testing only; `publish.sh` refuses `+dirty`
versions. If the tag exists, it must point at `HEAD`. If it does not exist yet, the
command prints a warning.

The steps:
1. **Source:** `folio-<v>-source.tar.zst` holds the complete corresponding source:
   - `git archive` of the release tree;
   - `cargo vendor --locked` of every dependency. For 0.1.0-alpha.1 this includes slimtex
     (GPL-2.0-or-later) at the pinned revision, in `vendor/slimtex-*`;
   - a `.cargo/config.toml` with `[net] offline = true`, the vendored-source replacement
     and `FOLIO_GIT_COMMIT`;
   - `LICENSE-MIT`, `LICENSE-APACHE` and `NOTICE.md` (folio's licence, ADR-0003), and
     `COPYING` (GPL-2: the GPL-derived files listed in `NOTICE.md`);
   - the dist manifest and the licences in `dist/`;
   - `TEXLIVE-DATA.txt`.

   Anyone can build it with `cargo build --release --offline`.
2. **Binary:** the tarball is unpacked and built in `docker.io/library/rust:1.86-bookworm`
   with `--network=none`. This build is also the proof that the tarball builds offline.
   - glibc is 2.36, and the binary needs only `GLIBC_2.35`, so it runs on Debian 12+ and
     Ubuntu 22.04+. The command fails if the binary needs more than 2.35.
   - `RUSTUP_TOOLCHAIN` pins the image's 1.86.0, overriding `rust-toolchain.toml`.
   - `--remap-path-prefix` keeps build paths out of the binary.
   - On a machine with little RAM, `CARGO_BUILD_JOBS=2` and `FOLIO_RELEASE_MEMORY=2g`
     (podman's `--memory`) limit the container build; neither changes the artifacts.
3. **Packages:** the data trees come from the local TeX Live and are checked against
   `dist/manifest.tsv`. The command then builds the `.deb` files and the `.tar.zst`
   tarballs for both tiers.
   - The `.deb` `Depends` field comes from `readelf -d` and `objdump -T`.
   - The core package's copyright file also lists every statically linked Rust crate,
     with its licence notice.
4. **Record:** `folio-<v>.buildinfo` records the commit, the source tree, the epoch, the
   image digest, rustc, glibc and the sha256 of every artifact.

**Reproducibility:**
- `SOURCE_DATE_EPOCH` is the commit time. It applies to METAFONT for the PK fonts, to
  dpkg-deb and to tar.
- Tar entries are sorted, with uid and gid 0, normalised modes and fixed mtimes.
- Staged package files get fixed mtimes.
- The build path is fixed (`/src` in the container) and remapped.

Two clean builds of the same tree are bit-identical; compare the sha256 lists in the two
`.buildinfo` files.

The output goes to `target/release-artifacts/<debian-version>/`:

```text
folio_<v>_amd64.deb             folio-fonts-extra_<v>_all.deb
folio-<v>-x86_64-linux.tar.zst  folio-fonts-extra-<v>.tar.zst
folio-<v>-source.tar.zst        folio-<v>.buildinfo
folio_tex-<pep440>-py3-none-manylinux_2_<N>_x86_64.whl
folio_tex_fonts_extra-<pep440>-py3-none-any.whl
```

The command ends by printing the exact `publish.sh` command.

### Why the TeX data files are not in the source tarball
The packages ship unmodified TeX Live 2023 files (fonts, metrics, `.fd`, patterns, `.bst`),
plus files that folio's xtask generates from them: the cut `pdftex.map`, `ls-R`,
`FOLIO-DATA` and the bbm PK fonts.
- **GPL corresponding source** means the preferred form for modification of the GPL
  *program*: the `folio` binary is under the GPL as a whole because a few of its files are
  GPL-derived (`NOTICE.md`; the rest is MIT OR Apache-2.0), plus slimtex while it was a
  dependency. That source is entirely in the tarball.
- The data files are separate works, aggregated with the program.
- The GPL-licensed data files, such as cm-super and the URW fonts, are shipped verbatim,
  in the form their authors distribute them. The `.deb` and `.tar.zst` packages published
  in the same release, and in the same APT pool, therefore already offer them in source
  form. That is "equivalent access from the same place" under GPL-2 §3.
- The generated files are reproducible from the inputs by the code in the tarball.
- **LPPL** (and GFL) works shipped in part are unmodified. Each package's copyright file
  meets condition 6d by naming where the complete work is: CTAN, and TeX Live 2023.

Including the data trees would add about 70 MB of duplicates of files that are already
published next to the tarball. Instead, the tarball carries `dist/manifest.tsv`, which
gives every file's path, size, hash, TeX Live package and licence, and
`TEXLIVE-DATA.txt`, which says how to get TeX Live 2023 from the historic archive and
rebuild the trees (`cargo xtask dist --texmf-root ...`).

## 3. Publish: `~/folio-apt/publish.sh`

**In one command:** once the release commit is pushed, CI has passed on it and the artifacts are
built, `dist/release-publish.sh 0.1.0-alpha.N` does steps 3 and 4 and the Lightleaf upgrade. It
asks for the key's passphrase once, makes and pushes the signed tag (`git tag -u <fpr>`: the
key's user id is not the git e-mail, so a plain `-s` finds no key), commits
`notes/<deb>.md` in folio-apt, runs `publish.sh`, uploads the wheels to PyPI (token from
`TWINE_PASSWORD` or `$PYPY`) and runs `make upgrade-folio` in `$FOLIO_LIGHTLEAF_DIR`
(default `~/infra/lightleaf`). It skips every step that is already done, so rerun it
after a failure. The steps by hand:

```sh
~/folio-apt/publish.sh 0.1.0~alpha1 ~/folio/target/release-artifacts/0.1.0~alpha1
```

1. It checks the artifacts and the `.deb` versions, and that
   `folio-archive-keyring.gpg` contains the signing key.
2. It builds the APT index locally on a checkout of `gh-pages`:
   - pool, `Packages`, and `Release` signed as `InRelease` and `Release.gpg`;
   - the newest `KEEP_VERSIONS` (3) of each package are kept in the pool.
3. It creates the GitHub release `v<semver>` in Flecart/folio-apt. Pre-releases are
   marked as such. The release carries the artifacts and a signed `SHA256SUMS`, and
   `notes/<version>.md` is appended to the notes when it exists.
4. It pushes `gh-pages`.

The release assets are renamed to the semver spelling (`folio_0.1.0-alpha.1_amd64.deb`),
because GitHub renames file names that contain `~`, and `SHA256SUMS` lists the renamed
files.

**Dry run.** Nothing reaches GitHub: no `gh`, no clone, no push.

```sh
export GNUPGHOME=$(mktemp -d); gpg --batch --passphrase '' --quick-gen-key 'test <t@invalid>' ed25519 sign 1d
DRY_RUN=1 FOLIO_APT_KEY=<test-fpr> FOLIO_APT_SITE=/tmp/site ~/folio-apt/publish.sh 0.1.0~alpha1 <dir>
```

To try the site with apt, serve `/tmp/site` (`python3 -m http.server --bind 0.0.0.0`; without `--bind`, Python may listen on IPv6 only inside a container) and add
`deb [signed-by=/tmp/site/folio-archive-keyring.gpg] http://<host>:8000 alpha main`.

## 4. PyPI: `folio-tex`
`dist release` also writes two wheels (`xtask/src/dist/formats/wheel.rs`), with no
Python code in them:
- `folio-tex`: the binary in `.data/scripts/` (installed as `<prefix>/bin/folio`) and the
  core data tree in `.data/data/share/folio/texmf`, which the CLI finds beside its
  canonical executable. This means pip in a venv, `pip install --user`, pipx and
  `uv tool` all work. The platform tag is `manylinux_2_<N>_<arch>`, from the highest
  `GLIBC_2.N` the binary needs (2.35 for the container build).
- `folio-tex-fonts-extra`: the extra tree as `share/folio/texmf-extra`, `py3-none-any`.
  `folio-tex` always requires it (`==` the same version); it stays a separate file so
  that each wheel is well under PyPI's 100 MB per-file limit and future platform wheels
  share it. `pip install --no-deps folio-tex` is the lean install.

There is no sdist: building needs TeX Live 2023's files. The wheels' metadata points
to the release page, where the source tarball is (the GPL source offer, as for the
`.deb`). The version is PEP 440 (`0.1.0a2`, `version.rs`). pip installs it only with
`--pre` or an exact `==`. A `+dirty` build has a local version, which PyPI refuses.

Upload after `publish.sh` (the wheels name the release page as their source):

```sh
twine check target/release-artifacts/<v>/*.whl
twine upload --repository testpypi target/release-artifacts/<v>/*.whl  # try it first
pipx install --index-url https://test.pypi.org/simple/ --pip-args=--pre folio-tex
twine upload target/release-artifacts/<v>/*.whl
```

PyPI files are immutable: a version cannot be re-uploaded, even after it is deleted.
The one-time setup (the project, an API token in `~/.pypirc`, or trusted publishing
from Flecart/folio-apt) is a HUMAN.md item.

## Signing key
- The archive and `SHA256SUMS` are signed with the maintainer's ed25519 key
  **`B894610BF670F51C24A645CB5480C67127C874E8`**.
- Its private part is held **locally only**, in the maintainer's GnuPG keyring. It is
  never put in CI or GitHub secrets.
- The key **expires on 2029-03-15**. apt rejects signatures from an expired key, so
  extend the expiry (`gpg --quick-set-expire`) before that date, then re-export both
  keyring files.
- The public key is committed to folio-apt as `folio-archive-keyring.gpg` (binary, for
  `signed-by=`) and `folio-archive-keyring.asc`.
- If the key is rotated, update both files and the fingerprint in folio-apt's README, and
  keep signing with the old key until users have the new keyring.

## One-time: GitHub Pages for Flecart/folio-apt
1. Run the first `publish.sh`. When there is no `gh-pages` branch, it creates one as an
   orphan, containing only the site.
2. Under Settings → Pages, set "Deploy from a branch", branch `gh-pages`, folder `/`. The
   site has a `.nojekyll`, so files are served as they are.
3. Check that `https://flecart.github.io/folio-apt/dists/alpha/InRelease` and
   `/folio-archive-keyring.gpg` load. Then run the README's install steps in a fresh
   `ubuntu:24.04` container.

## Alpha → stable
- A version with a pre-release part (`~alpha`, `~beta`, `~rc`) goes to the **`alpha`**
  suite and is a GitHub pre-release. A plain version (`0.1.0`) goes to **`stable`**.
  `publish.sh` picks the suite from the version.
- The first stable release creates `dists/stable` and `pool/stable`. `dists/alpha` stays,
  so alpha users keep receiving pre-releases.
- At the first stable release:
  1. Change the install line in folio-apt's README from `alpha main` to `stable main`.
  2. Remove the "Alpha" banner there.
  3. Tell alpha users to switch, by editing `/etc/apt/sources.list.d/folio.list`. Their
     `0.1.0~rcN` is upgraded to `0.1.0` because `~` sorts first.
- Beta and rc versions share the `alpha` suite. If a separate `beta` suite is wanted, add
  it in `Channel::suite` (`xtask/src/dist/version.rs`) and in `publish.sh`'s suite rule.

## Data packs (ADR-0013)
The on-demand data packs and their signed index are published separately from the
binary releases, in the public repository **`Flecart/folio-data`** (GitHub release
assets; a Cloudflare R2 bucket can mirror it). An index version (`tl2023.1`) is
immutable: build, sign and upload it once; later folio releases keep pinning it until a
new TeX Live snapshot gets a new version. Done for `tl2023.1` on 2026-12-09: the signing key
is minisign `5682876AC95C5001` (`~/.minisign/folio-packs.key`, public key and GPG
cross-signature in `folio-apt`), the packs are in `Flecart/folio-data`. Releases from
0.1.0-alpha.3 trust it; alpha.2 pins an older unsigned candidate and cannot fetch.

### One-time setup
1. `apt install minisign`. Make the pack-signing key, with a password, and keep the secret
   key offline like the GPG key:
   `minisign -G -p folio-packs.pub -s ~/.minisign/folio-packs.key`.
2. Cross-sign the public key with the release GPG key, and publish both in `folio-apt`
   (next to `folio-archive-keyring.asc`):
   `gpg --local-user B894610BF670F51C24A645CB5480C67127C874E8 --armor --detach-sign folio-packs.pub`.
3. Add the key to `dist/packs-pin.txt`: a line `key <the second line of folio-packs.pub>`.
   **Rotation:** add the next key here one release before signing with it; remove a key
   one release after its last index (ADR-0013 §3).
4. Create the public repository `Flecart/folio-data` (empty, with a README naming the
   licences and pointing to `licenses/`). Optional mirror: an R2 bucket with public
   access, its URL added as a second `url` line in `dist/packs-pin.txt`.

### Build an index version
1. Fetch the frozen tlpdb and every TeX Live container (about 1.3 GiB; only the
   run-file containers, `<package>.tar.xz`, of the data packages):

   ```sh
   T=https://ftp.math.utah.edu/pub/tex/historic/systems/texlive/2023/tlnet-final
   curl -sSfL $T/tlpkg/texlive.tlpdb.xz | xz -d > ~/texlive.tlpdb
   mkdir -p ~/.cache/folio/tlnet-2023 && cd ~/.cache/folio/tlnet-2023
   for p in $(awk '/^name /{n=$2} /^runfiles/{print n}' ~/texlive.tlpdb | grep -v '\.'); do
     [ -s $p.tar.xz ] || curl -sSfL -o $p.tar.xz $T/archive/$p.tar.xz; done
   ```
2. Build, sign and pin (the key's password is asked by minisign, at the end of a build
   of about an hour; or build without `--minisign-key` and sign by hand, step 3):

   ```sh
   cargo xtask dist packs --tlpdb ~/texlive.tlpdb --tlnet ~/.cache/folio/tlnet-2023 \
       --minisign-key ~/.minisign/folio-packs.key --pin
   ```

   It writes `target/packs/tl2023.1/` (`index.fpi`, `index.fpi.minisig`, `packs.tsv`,
   `summary.txt`, and `site/`, the mirror layout) and updates `dist/packs-pin.txt`.
   Review the summary (left-out packages and why) and the pin diff, then commit the pin.
   Two builds from the same inputs are bit-identical; compare `index sha256` lines.
3. Without `--minisign-key`, sign by hand; the trusted comment must name the version:
   `minisign -S -s <key> -m index.fpi -x index.fpi.minisig -t 'folio-pack-index tl2023.1 sha256 <hash>'`,
   then copy `index.fpi.minisig` to `site/tl2023.1/`.

### Upload
The layout is one GitHub release per directory of `site/`: `tl2023.1` (the index and its
signature), `tl2023.1-0` … `tl2023.1-f` (the packs, at most 299 assets each; GitHub allows
1000 per release and 2 GiB per file) and `licenses`.

```sh
cd target/packs/tl2023.1/site
for d in */; do d=${d%/}
  gh release create "$d" --repo Flecart/folio-data --title "$d" \
     --notes "folio data packs, index ${d%%-*} (ADR-0013)" "$d"/*
done
```

An R2 mirror takes the same tree: `rclone copy . r2:<bucket>/` (with an rclone remote
for the bucket). Then check, in a clean container with the new `.deb`:
`FOLIO_CACHE=$(mktemp -d) folio fetch doc.tex` for a document that needs a pack, and
`folio cache verify`.

### Releases that pin it
`cargo xtask dist` and `dist release` put the pinned index (and its signature) into the
core package as `/usr/share/folio/packs/<version>.fpi`, from `target/packs/<version>/`;
the build warns and leaves it out when that index is not built (the package then fetches
it on first use). `folio --version` prints the pinned version and hash.

## Container image
`ghcr.io/flecart/folio:<version>` (and `latest`) is Debian 12 slim with folio, its core
data tree and `folio-fonts-extra` under `/usr`, the paths of the `.deb` packages. It is
built from the release artifacts, never from the source tree, so it is the released
binary; other images take folio from it in one line:

```dockerfile
COPY --from=ghcr.io/flecart/folio:0.1.0-alpha.3 /usr/ /usr/
```

The binary needs glibc 2.35+ (no musl or distroless-static base); its TLS roots are built
in, so the target image needs no `ca-certificates` for data packs. Build and push after
`dist release` (podman; `docker` needs root here):

```sh
podman login ghcr.io -u Flecart        # a token with write:packages
dist/docker/build.sh target/release-artifacts/<debian-version> --push --latest
```

Without `--push` it builds the manifest list locally (`ghcr.io/flecart/folio:<version>`
in podman's storage) to test: a `FROM debian:bookworm-slim` + the `COPY` above compiles
with `--network=none`. The script builds one image per `folio-<v>-<arch>-linux.tar.zst`
it finds (x86_64 → amd64, aarch64 → arm64): there is no aarch64 release build yet, so
the image is amd64 only. The first push creates a private package; make it public once
in the package settings on GitHub.
