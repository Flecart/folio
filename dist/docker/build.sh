#!/bin/sh
# Builds the folio image from release artifacts (RELEASING.md "Container image").
#   dist/docker/build.sh <artifacts-dir> [--push]
# <artifacts-dir> is target/release-artifacts/<debian-version>/; it must hold
# folio-<v>-<arch>-linux.tar.zst for each architecture to build (x86_64 -> amd64,
# aarch64 -> arm64) and folio-fonts-extra-<v>.tar.zst. Without --push the image is
# kept in local storage as the manifest list <image>:<version>. Tags: <version> and, with --latest, latest.
set -eu
art=$(cd "$1" && pwd); shift
push=; latest=
for a in "$@"; do case $a in --push) push=1;; --latest) latest=1;; *) echo "unknown $a" >&2; exit 2;; esac; done
here=$(cd "$(dirname "$0")" && pwd)
ctx=$(mktemp -d); trap 'rm -rf "$ctx"' EXIT
extra=$(ls "$art"/folio-fonts-extra-*.tar.zst)
debv=${extra##*/folio-fonts-extra-}; debv=${debv%.tar.zst}
ver=$(echo "$debv" | sed 's/~alpha/-alpha./; s/~beta/-beta./; s/~rc/-rc./')
platforms=
for t in "$art"/folio-"$debv"-*-linux.tar.zst; do
  arch=${t%-linux.tar.zst}; arch=${arch##*-}
  case $arch in x86_64) d=amd64;; aarch64) d=arm64;; *) continue;; esac
  mkdir -p "$ctx/$d/usr"
  tar --zstd -xf "$t" -C "$ctx/$d/usr" --strip-components=1
  tar --zstd -xf "$extra" -C "$ctx/$d/usr" --strip-components=1
  platforms="$platforms${platforms:+,}linux/$d"
done
[ -n "$platforms" ] || { echo "no folio-$debv-<arch>-linux.tar.zst in $art" >&2; exit 1; }
img=ghcr.io/flecart/folio
epoch=$(git -C "$here" log -1 --format=%ct "v$ver" 2>/dev/null || date +%s)
man="$img:$ver"
podman manifest rm "$man" >/dev/null 2>&1 || true
podman build --platform "$platforms" --manifest "$man" --timestamp "$epoch" \
  --label org.opencontainers.image.source=https://github.com/Flecart/folio-apt \
  --label org.opencontainers.image.version="$ver" \
  --label "org.opencontainers.image.licenses=MIT OR Apache-2.0" \
  -f "$here/Dockerfile" "$ctx"
if [ -n "$push" ]; then
  podman manifest push --all "$man" "docker://$img:$ver"
  [ -z "$latest" ] || podman manifest push --all "$man" "docker://$img:latest"
fi
