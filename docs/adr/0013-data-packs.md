# ADR-0013: On-demand data packs
Status: accepted (2026-11-05). Extends ADR-0010 (the bundle) and ADR-0005 (external state).

**Context.** The core bundle (ADR-0010) is about 41 MiB installed, plus `folio-fonts-extra`.
Any file outside them needs an installed TeX Live, otherwise `W0801`. The user wants folio
to need no TeX Live at all: fonts and other files are fetched **as required** from a CDN
into a local cache, with reproducible output and verified integrity.

## Measurements: TeX Live 2023 (tlpdb revision 70616)
From the frozen `texlive.tlpdb` (ADR-0010 §5) and the local TeX Live:

| | packages | size |
|---|---|---|
| TeX Live, data packages with run-time files | 4147 | 3868 MiB of run-time files; 1314 MiB as TL's `.tar.xz` |
| redistributable (licence on the allow-list) | 4080 | 3361 MiB of run-time files |
| left out for the licence | 67 | (no catalogue licence: the `hyphen-*` packages, `texlive-scripts`, …; `collection`) |
| packed (files folio can look up, see below) | 3877 → **4278 packs** | **2158 MiB** uncompressed, **1056 MiB** gzipped |

- Only files folio looks up go into packs: `tex/` (but not `tex/context/`), `fonts/{tfm,vf,
  type1,enc,map,pk,misc}/`, `bibtex/{bst,csf,bib}/`. Documentation, sources, scripts and
  TrueType/OpenType outlines are not packed: folio embeds Type 1 only (SPEC §8.2). The
  OpenType families (noto, junicode, roboto, …) are most of the difference between
  3361 MiB and 2158 MiB. When folio embeds OpenType, a new index version adds them.
- Pack sizes (uncompressed): median 24 KiB, p90 2.5 MiB, p99 4.4 MiB, max 6.6 MiB (one
  file). Compressed: median 5 KiB, p90 0.8 MiB, p99 3.8 MiB, max 4.6 MiB.
- Debian's TeX Live lacks files of 56 packages (cm-super's map files, part of lm,
  tex-gyre, newtx, …). `--tlnet DIR` takes a package from TeX Live's own container
  (`archive/<pkg>.tar.xz`, SHA-512-checked against the tlpdb) instead; the candidate took
  those 56 (148 MiB of containers) from the historic `tlnet-final`.
- Two independent builds give the same index and the same 4278 pack hashes.

## Decision

### 1. Packs
- **One pack per TeX Live package** (tlpdb `name`), holding its pack-relevant run-time
  files at their texmf-relative paths, plus a `FOLIO-PACK` notice (origin, revision,
  licence, where the complete work is: LPPL clause 6d).
- **Big packages are split** at 4 MiB: Type 1 outlines are grouped by font stem
  (`sfrm1000.pfb` → `sfrm`), the other files by directory, a directory larger than a pack by
  file; chunks are filled greedily in sorted order and named `<package>@<first stem>`.
  cm-super becomes `cm-super@sfbi`, `cm-super@sfbx`, …; a document using `sfxc` fetches
  1.6 MiB instead of 64 MiB. 401 packs are such parts; the largest shard has 299 packs.
- **One generated pack**, `pdftex-map`, holds `fonts/map/pdftex/updmap/pdftex.map`:
  `pdftex35.map` and the `addMap`/`addMixedMap` files of every packed package, in package
  order, as `updmap` concatenates them (4.8 MiB, 0.4 MiB gzipped). It is read only when a
  font has no entry in the data tree's map (SPEC §8.1), so a bundle-only document never
  fetches it.
- **Format: the canonical tar, gzipped.** A pack's identity is the SHA-256 of its
  *uncompressed* canonical tar: ustar, regular files sorted by path, mode 0644, uid/gid 0,
  mtime 0, two end blocks (`folio_packs::tar`). The same files give the same hash on any
  machine; a cached (extracted) pack is verified by writing its tar again
  (`folio cache verify`), without keeping the archive. The transport is gzip (RFC 1952):
  `miniz_oxide` is already linked (folio-pdf), so no new decompressor enters the binary,
  and `tar xzf` opens a pack by hand. zstd would save about 10–20 % on text, little on
  Type 1 outlines (encrypted), and would add a decoder crate. Because the hash is over the
  tar, a later index version can switch the transport without changing pack identities.

### 2. The index
One text file per **index version** (`tl2023.1`), `folio_data::packs`:

```text
folio-pack-index 1
index tl2023.1
texlive 2023 70616
packs 4278 / excluded 67 / dirs 6278 / files 150302
P<TAB>name<TAB>files<TAB>tar-size<TAB>tar-sha256<TAB>gz-size<TAB>licence<TAB>tlpkg@rev
X<TAB>tlpkg<TAB>reason                       left-out packages
D<TAB>dir                                    sorted directories
name<TAB>dir<TAB>pack|x<excluded>            sorted by name, then directory
```

- 5.4 MiB (5 692 715 bytes), **0.8 MiB gzipped** on the wire; it lists left-out files too, so a miss can
  say *why* (`W0806`).
- **Lookup.** The file is read line by line (never whole); each file becomes 16 bytes: the
  64-bit hash of its name (the `ls-R` hash), its directory and its pack, sorted by hash.
  A lookup is a binary search plus the kpathsea path rules of the data tree
  (`bundle_cnf_lines`: `tex/{latex,generic,}//`, `fonts/tfm//`, …; SPEC §8.1). **3.4 MiB in
  memory**, read only at the first lookup that misses the data trees; loading it costs
  about 10 ms. A warm Palatino document takes 66 ms of CPU against 55 ms when TeX Live
  answers the same lookups; a document the data tree satisfies never reads the index
  (7.9 MiB peak RSS, unchanged). A hash collision can
  only add a candidate; a cached file is checked to exist.
- Index versions are **immutable**; a new TeX Live snapshot, or a new packing rule, is a new
  version (`tl2024.1`, `tl2023.2`). Old versions stay on the mirrors.

### 3. Signatures and the pin
- **The index is signed with Minisign** (Ed25519, prehashed with BLAKE2b): the
  `index.fpi.minisig` file, whose trusted comment names the version and hash. The client
  verifies with `minisign-verify` (MIT/Apache, no dependencies). Packs need no
  signature: the index gives each pack's SHA-256.
- **Why Minisign and not the GPG key directly.** Verifying an OpenPGP signature in-process
  needs an OpenPGP packet parser and an Ed25519 implementation (sequoia or rPGP: dozens of
  crates) or a `gpg` subprocess (not on a minimal system, and its trust store is the
  user's). Minisign keys are 56 bytes of base64, trivially pinned in the binary.
- **Key scheme.** A dedicated Minisign release key, held offline like the GPG key. Its
  public key is published in `folio-apt` *signed by the GPG release key*
  (`B894610B…C874E8`), so the trust chain starts at the existing key. The trusted
  keys are compiled in from `dist/packs-pin.txt` (`key` lines).
- **Rotation.** The binary trusts every `key` line. To rotate: generate the next key, add
  it to the pin *one release ahead*, then sign new indexes with it; remove the old key a
  release later. A compromised key is removed in the next release; indexes it signed stay
  usable by older binaries only through their pin (below), which the attacker cannot change.
  `FOLIO_PACKS_PUBKEY` adds keys at run time (testing, private mirrors with their own index).
- **The pin.** Each folio release pins one index version and its SHA-256
  (`dist/packs-pin.txt`, compiled in; `folio --version` prints it). The pinned version is
  accepted only with that hash *and* a valid signature, so a compromised mirror or key
  cannot change what a released folio compiles with. The pin is independent of the key:
  the index is deterministic from the tlpdb and the TeX Live tree.

### 4. Reproducibility
- The index version is the pinned one, or the one in the project's `folio.lock`.
- **Output does not depend on the cache.** A run that needs uncached packs is a
  *discovery run*: its PDF and diagnostics are dropped, the packs are fetched, and the
  document is compiled again (at most 6 rounds: a fetched `.fd` can name fonts in another
  pack). The final run reads every file it needs, so the PDF is byte-identical whether the
  packs were cached before or not.
- `folio.lock` (optional, per project, in the working directory): `index <version>
  <sha256>` and `pack <name> <sha256>` lines. `folio fetch --lock doc.tex` writes it;
  `folio fetch --locked` installs exactly those packs (checking the index hash) for offline
  use and CI; a compile uses the locked index version.

### 5. Hosting
Layout under a mirror base URL, served as static files:

```text
<base>/<version>/index.fpi.gz        <base>/<version>/index.fpi.minisig
<base>/<version>-<h>/<sha256>.tar.gz   (h = the first hex digit of the hash: 16 shards)
<base>/licenses/<id>.txt
```

| host | limits | cost | fit |
|---|---|---|---|
| **GitHub release assets** (public `Flecart/folio-data`) | < 2 GiB per file; **1000 assets per release**; no total-size or bandwidth limit | free | **primary**: one release per shard (`tl2023.1-0` … `-f`, ≤ 293 assets each) plus `tl2023.1` for the index. Download URLs are `…/releases/download/<tag>/<asset>`, exactly the layout above. |
| **Cloudflare R2** | 10 GB-month, 1 M class-A and 10 M class-B operations a month free; egress free | free for up to about nine index versions (1.03 GiB each); $0.015/GB-month beyond | **mirror**: same layout in a bucket, with a public `r2.dev` or custom domain |
| GitHub Pages | 1 GB site, 100 GB/month soft bandwidth | free | too small for one index version (1.03 GiB) |
| jsDelivr (GitHub files) | 20 MB per file, repository-size limits; does not serve release assets | free | not for blobs this size |

- `FOLIO_PACKS_URL` (whitespace- or comma-separated base URLs) replaces the built-in list;
  mirrors are tried in order, per pack, and a mirror that serves a corrupt pack is skipped.
- **HTTPS only.** `http://` mirrors are refused unless `FOLIO_PACKS_ALLOW_HTTP=1` (a LAN
  mirror or the test server; integrity still holds, privacy does not).

### 6. Client
- **Lookup order** (SPEC §8.1): data tree → add-on trees → **pack cache** → system TeX Live
  (optional, as before) → **fetch on demand** → `W0801`. A pack that is not cached is a miss
  only when the system tree does not have the file either.
- **Cache:** `$FOLIO_CACHE`, else `$XDG_CACHE_HOME/folio`, else `~/.cache/folio`:
  `packs/<sha256>/` (extracted files), `index/<version>.fpi` (+ `.minisig`).
  Content-addressed, shared by every project and folio version. Installs extract into
  `packs/.tmp-<hash>-<pid>-<n>/` and `rename` into place: a directory under its hash is
  complete; when two processes install the same pack, the second rename fails on the
  existing directory and its copy is removed. No lock files.
- `folio cache list | verify | gc [--all] | dir`: `gc` removes the packs the index in use
  (and `./folio.lock`) does not list, and stale temporary directories; `--all` empties the
  cache. There is no LRU: recording use would write to the cache on every run.
- **Only the CLI fetches** (ADR-0005). `folio-data` reads the index and the cache and
  records misses (`Search::pack_misses`); it never writes, downloads or spawns. The
  fetcher is the crate `folio-packs`, which only `folio-cli` (and xtask, without its `net`
  feature) depends on.
- **Fetching is on by default in the CLI.** *Privacy:* each fetch reveals to the mirror
  (and, for GitHub, to Microsoft) which TeX Live package a document needs, and when — not
  the document. *Usability:* the alternative, an explicit `folio fetch` before the first
  compile of any document that leaves the bundle, makes the common case fail. pdfTeX users
  already accept the same trade for `mktexpk`-style on-demand behaviour, and package
  managers (tlmgr, MiKTeX's on-the-fly install) do the same. So: on by default,
  `--offline` / `FOLIO_OFFLINE=1` turns it off, `FOLIO_PACKS=never` turns the pack tier off
  entirely (as does a build whose pin has no trusted key and no index on disk, so an
  unpublished index never costs a failed download), and the bundle (which covers the corpus) never fetches anything.
- **Batches.** The discovery run collects every miss, then all packs are fetched in
  parallel (8 at a time), then the document is compiled again — not one blocking fetch per
  lookup mid-compile. Threads are spawned only for a fetch, so a warm run stays on glibc's
  single-threaded allocator path (ADR-0010 amendment).
- **Diagnostics:** `W0803` (pack not cached and fetching off, or no index offline; names
  the pack and the file), `W0804` (no mirror answered), `E0805` (a pack whose hash is wrong,
  or an index whose signature or pin does not check: rejected, nothing enters the cache),
  `W0806` (the file is only in a package left out of the packs, with the reason).
- **HTTP client: `ureq` 3 with rustls (ring) and webpki-roots**, no default features
  (22 crates, builds on 1.86, `cargo deny` clean with CDLA-Permissive-2.0 added for the
  Mozilla root list). Rejected: `curl` subprocess (absent from minimal images such as
  `ubuntu:24.04`, so the no-TeX-Live container would need it installed); `reqwest`
  (tokio, hyper: ~100 crates); native-tls/OpenSSL (a C library at run time and a
  version-dependent `.deb` dependency). Proxies come from `HTTPS_PROXY`/`ALL_PROXY`.

### 7. Licences
Only redistributable files are packed. A package's licence is its row in
`dist/licenses.tsv` (hand-checked, the bundle's) when it has one, else its tlpdb
`catalogue-license` mapped to an allow-list (`xtask/src/dist/packs.rs::classify`): LPPL (all
versions), GPL/LGPL/AGPL, MIT/X11/BSD/ISC, public domain, CC0, OFL, GFL/GFSL, Knuth,
Apache-2.0, Artistic, GFDL, CC-BY and CC-BY-SA, and TeX Live's `other-free`. Left out:
`nosell`, `nocommercial`, `other-nonfree`, `noinfo`, CC-NC/ND, unknown values, and packages
without a catalogue licence (they can be added with a hand-checked `licenses.tsv` row). Each
pack's notice names its licence and where the complete work is; the licence texts are on the
mirror under `licenses/` (from `dist/licenses`, LaTeX's own LPPL versions and Debian's
common licences; CC, ISC, X11, BSD-2/-4, GFSL and `other-free` texts are referenced by URL).
`pdftex35.map` comes from `texlive-scripts` (no catalogue licence) but its header says
public domain; it enters the generated map only.

### 8. The core bundle
**The core bundle stays as it is.** It makes the `.deb` usable offline and makes the corpus
and common papers compile with no network at all (the CI gate `dist check` keeps
guaranteeing it). Shrinking it to a tiny core would make every first compile a fetch and
make offline installs useless, for a saving of about 30 MiB once. `folio-fonts-extra`
stays too, for offline users; for everyone else its contents are in the packs. The core
`.deb` ships the pinned index (`/usr/share/folio/packs/<version>.fpi` and its signature,
0.8 MiB compressed), so an offline machine can still name the pack a file is in.

## Validation (2026-11-05)
`target/packs/tl2023.1/site` served by `python3 -m http.server` in a container on an
internal podman network (no Internet). The client is a clean `ubuntu:24.04` with only the
folio `.deb` (no TeX Live, no curl). The documents are the 28-document corpus, the
22 `tests/dist` documents and 9 more (Palatino, mathpazo, Charter, beamer, TikZ, the
`folio-fonts-extra` URW families, rare cm-super shapes, LM in LY1, TeX Gyre Pagella).
- **All 59 PDFs are byte-identical** to the TeX-Live-backed folio on the host (same
  binary, same data tree, `FOLIO_PACKS=never`); cold and warm runs give the same PDFs.
- Exactly the needed packs were fetched: 12 in all (25 MiB in the cache): charter, psnfss,
  pdftex-map; three cm-super parts (`sffs`, `sfso`, `sfxc`); palatino; five tex-gyre parts.
  The corpus and `tests/dist` fetched nothing (the bundle covers them), and the warm run
  fetched nothing.
- Cold vs warm: Palatino 138 vs 60 ms, Charter 258 vs 65 ms, the cm-super document 434 vs
  72 ms, TeX Gyre Pagella (5 packs, 2 rounds) 572 vs 85 ms; all 59 documents 4.2 vs 3.1 s.
  The cold time is mostly inflating and hashing the packs (one discovery round per
  dependency level: `.fd`, then fonts and the map together).
- Offline with an empty cache: `W0803` names `psnfss` and `tex/latex/psnfss/ot1ppl.fd`,
  exit 0; offline with a warm cache: the same PDF as online.
- A mirror serving a corrupted palatino pack: `E0805` with both hashes, nothing cached;
  with that mirror first and a good one second, the good one is used (same PDF).
- Shipped index removed: a tampered signature and a signature by an untrusted key are both
  rejected (`E0805`); with the right key the index is downloaded, verified and used (same
  PDF).
- Three concurrent processes on one empty cache (two the same document): all succeed with
  the reference PDFs, `folio cache verify` finds 3 good packs, no temporary directory is
  left.
- `folio fetch --lock` on two documents writes an 8-pack `folio.lock`; `folio fetch
  --locked` fills a new cache (8 packs, 15 MiB, 1.05 s); an offline compile then matches.
  `folio cache gc --all` frees 15.5 MiB; a byte appended to a cached file is reported by
  `folio cache verify`.

## Consequences
- The candidate index (`tl2023.1`, pinned in this tree) comes from the local Debian TeX
  Live 2023 plus 56 TeX Live containers, and is signed with a throwaway key. The release
  index should be built with `--tlnet` over *every* container of `tlnet-final`
  (1.3 GiB), so that it depends on nothing local: its pin will differ from the
  candidate's where Debian's files differ from TeX Live's.
- `folio-data` gains the pack tier (`TreeKind::Pack`, `DataConfig::packs`); every other
  library is unchanged.
- The binary grows by the TLS stack: about 2.2 MB (a stripped `ureq`+rustls+ring program is 2.6 MB against 0.4 MB without); the stripped alpha.2 binary is 7.4 MB.
- `cargo xtask dist packs` builds everything; RELEASING.md "Data packs" has the signing
  and upload steps.

## Rejected
- **One pack per file / per format:** 150 k objects exceed GitHub's per-release asset
  limit a hundred times over, and a font family would be dozens of requests.
- **Whole TeX Live packages unsplit:** cm-super would be one 64 MiB download.
- **Signing every pack:** the signed index already pins each pack's hash.
- **Fetching inside the libraries (mid-lookup):** breaks ADR-0005, serialises the
  downloads, and makes the output depend on timing.
- **A binary index format:** the text format is diffable, compresses to 0.8 MiB, and the
  in-memory table is built in one pass.
