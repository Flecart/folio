<!-- See CONTRIBUTING.md and AGENTS.md "Hard rules". -->

## What and why


## Checklist

- [ ] A behaviour change updates `spec/SPEC.md` (and `spec/DEVIATIONS.md` if it departs from LaTeX).
- [ ] New tests are spec-traced (`s<sec>_<sub>_` names or a `SPEC §x.y` comment).
- [ ] Changed golden snapshots are intended, and each changed document is explained below.
- [ ] `cargo xtask ci` passes locally.
- [ ] No private documents, or anything derived from them, are included.
