#!/usr/bin/env bash
# Publish a release that `cargo xtask dist release` has built, in one go:
#   1. unlock the signing key (asks for the passphrase once, through pinentry)
#   2. signed tag v<semver> on HEAD, pushed
#   3. folio-apt: commit notes/<deb>.md if new, then publish.sh (GitHub release + APT)
#   4. PyPI: twine check + upload of the wheels
#   5. Lightleaf: `make upgrade-folio` in $FOLIO_LIGHTLEAF_DIR and push its commit
#
# Usage: dist/release-publish.sh <semver>        e.g. 0.1.0-alpha.5
#
# Every step is skipped when it is already done (tag pushed, release present, version on
# PyPI, Lightleaf already on it), so the script can be rerun after a failure.
# Environment:
#   FOLIO_RELEASE_KEY      signing key fingerprint (default: the release key, RELEASING.md)
#   FOLIO_APT_DIR          folio-apt checkout (default ~/folio-apt)
#   TWINE_PASSWORD         PyPI token (default: $PYPY); empty skips PyPI
#   FOLIO_LIGHTLEAF_DIR    Lightleaf infra checkout (default ~/infra/lightleaf); empty or
#                          missing skips Lightleaf
#   FOLIO_SKIP_CI_CHECK=1  publish even if GitHub CI has not passed on HEAD
set -euo pipefail

semver="${1:?usage: dist/release-publish.sh <semver>   (e.g. 0.1.0-alpha.5)}"
[[ $semver =~ ^[0-9]+\.[0-9]+\.[0-9]+(-(alpha|beta|rc)\.[0-9]+)?$ ]] || { echo "bad version $semver" >&2; exit 1; }
deb="$(sed -E 's/-(alpha|beta|rc)\.([0-9]+)$/~\1\2/' <<<"$semver")"
tag="v$semver"
key="${FOLIO_RELEASE_KEY:-B894610BF670F51C24A645CB5480C67127C874E8}"
apt="${FOLIO_APT_DIR:-$HOME/folio-apt}"
lightleaf="${FOLIO_LIGHTLEAF_DIR-$HOME/infra/lightleaf}"
pypi_token="${TWINE_PASSWORD:-${PYPY:-}}"

root="$(git rev-parse --show-toplevel)"
cd "$root"
art="$root/target/release-artifacts/$deb"
step() { printf '\n== %s\n' "$*"; }
die() { echo "release-publish: $*" >&2; exit 1; }

step "checks"
[[ -z $(git status --porcelain) ]] || die "working tree is dirty"
cargo_ver="$(sed -nE 's/^version = "([^"]+)"/\1/p' Cargo.toml | head -1)"
[[ $cargo_ver == "$semver" ]] || die "Cargo.toml is at $cargo_ver, not $semver"
[[ -f $art/folio_${deb}_amd64.deb ]] || die "no artifacts in $art (run cargo xtask dist release)"
head="$(git rev-parse HEAD)"
git fetch -q origin
[[ $(git rev-parse origin/main) == "$head" ]] || die "HEAD is not origin/main (push first)"
if [[ ${FOLIO_SKIP_CI_CHECK:-0} != 1 ]]; then
  ci="$(gh run list --commit "$head" --workflow ci --json status,conclusion -q '.[0] | "\(.status) \(.conclusion)"')"
  [[ $ci == "completed success" ]] || die "CI on HEAD is '${ci:-not found}' (FOLIO_SKIP_CI_CHECK=1 to override)"
fi
echo "ok: $semver ($deb) at ${head:0:12}"

step "unlock signing key"
export GPG_TTY="${GPG_TTY:-$(tty || true)}"
echo unlock | gpg --clearsign -u "$key" >/dev/null || die "could not unlock key $key"
echo ok

step "tag $tag"
if git rev-parse -q --verify "refs/tags/$tag" >/dev/null; then
  [[ $(git rev-parse "$tag^{commit}") == "$head" ]] || die "$tag exists on another commit"
else
  git tag -u "$key" -m "folio $semver" "$tag" "$head"
fi
git tag -v "$tag" 2>&1 | grep -q 'Good signature' || die "$tag has no good signature"
git push -q origin "$tag"
echo "ok: $tag pushed"

step "GitHub release + APT (folio-apt)"
if [[ -f $apt/notes/$deb.md ]] && [[ -n $(git -C "$apt" status --porcelain -- "notes/$deb.md") ]]; then
  git -C "$apt" add "notes/$deb.md"
  git -C "$apt" commit -q -m "notes: $deb" -- "notes/$deb.md"
  git -C "$apt" push -q
fi
if gh release view "$tag" -R Flecart/folio-apt >/dev/null 2>&1; then
  echo "release $tag already published"
else
  (cd "$apt" && ./publish.sh "$deb" "$art")
fi

step "PyPI"
pyver="$(sed -E 's/-alpha\./a/; s/-beta\./b/; s/-rc\./rc/' <<<"$semver")"
if [[ -z $pypi_token ]]; then
  echo "skipped: no TWINE_PASSWORD or PYPY"
elif curl -sfo /dev/null "https://pypi.org/pypi/folio-tex/$pyver/json"; then
  echo "folio-tex $pyver already on PyPI"
else
  uvx twine check "$art"/*.whl
  TWINE_USERNAME=__token__ TWINE_PASSWORD="$pypi_token" uvx twine upload --non-interactive "$art"/*.whl
fi

step "Lightleaf"
if [[ -n $lightleaf && -f $lightleaf/Makefile ]]; then
  /usr/bin/make -C "$lightleaf" upgrade-folio V="$semver"
  git -C "$lightleaf" push -q
  /usr/bin/make -s -C "$lightleaf" folio-version
else
  echo "skipped: no Lightleaf checkout at '${lightleaf}'"
fi

step "done: folio $semver is published"
echo "Remaining by hand: tick the release item in private/HUMAN.md."
