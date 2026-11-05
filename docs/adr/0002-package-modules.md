# ADR-0002: Package modules
Status: accepted (2026-11-05)

**Decision.** Packages are native Rust modules that implement a `Package` trait:
they register signatures, environments, counters and layout hooks (SPEC §5.8).
A declarative format is planned for P5: signature plus template, as TOML or a folio-macro
file. Simple packages (aliases, text macros, environments made of existing pieces) can
then be described without Rust.

**Why.** Rust modules give full control for the complex packages, such as amsmath,
hyperref and siunitx. The declarative layer covers the long tail cheaply.
