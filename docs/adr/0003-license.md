# ADR-0003: License
Status: accepted (2026-11-05)

folio links `slimtex-fonts` and `slimtex-images`. Both are ports of GPL pdfTeX code, so the
combined work is **GPL-2.0-or-later**. If a permissive license is wanted later, those two
crates must be replaced by clean-room implementations; the kpse crate is also derived from
kpathsea behaviour. Record the change here if that happens.
