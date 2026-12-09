# The folio image (ghcr.io/flecart/folio): Debian 12 slim with folio, its core data tree
# and folio-fonts-extra under /usr, the same paths the .deb packages use. Other images take
# folio from it with one line: COPY --from=ghcr.io/flecart/folio:<version> /usr/ /usr/
# (the binary needs glibc 2.35+; TLS roots are built in, so no ca-certificates).
#
# Built by dist/docker/build.sh from the release artifacts, one context directory per
# architecture (<arch>/usr/...), never from the source tree.
FROM docker.io/library/debian:bookworm-slim
ARG TARGETARCH
COPY ${TARGETARCH}/usr/ /usr/
WORKDIR /work
ENTRYPOINT ["folio"]
CMD ["--help"]
