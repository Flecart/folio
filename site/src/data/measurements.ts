// Every number on the page comes from here. Measured on 2026-11-30 with folio
// 0.1.0-alpha.2 (commit 82ab22c) by `cargo xtask goal` (G1, G2) and
// `cargo xtask goal --corpus` (G3, G4, G6), on an Intel i7-1280P pinned to its
// performance cores, minimum of 3 warm runs per engine (docs/GOAL.md).
// Refresh them with those commands before changing the text that quotes them.

export const measured = { date: "2026-11-30", version: "0.1.0-alpha.2", commit: "82ab22c" };

/** The maintainer's conference papers (private, so only labelled). */
export const papers = [
  { name: "Paper A", pages: 49, folio: 0.70, pdflatex: 12.41, folioMB: 74.6, pdflatexMB: 100.8 },
  { name: "Paper B", pages: 42, folio: 0.81, pdflatex: 12.95, folioMB: 76.4, pdflatexMB: 101.7 },
  { name: "Paper C", pages: 44, folio: 0.62, pdflatex: 12.31, folioMB: 72.1, pdflatexMB: 100.5 },
  { name: "Paper D", pages: 43, folio: 0.71, pdflatex: 12.26, folioMB: 69.1, pdflatexMB: 100.4 },
  { name: "Paper E", pages: 41, folio: 0.61, pdflatex: 10.56, folioMB: 67.6, pdflatexMB: 94.5 },
  { name: "Paper F", pages: 33, folio: 0.91, pdflatex: 11.08, folioMB: 86.7, pdflatexMB: 96.8 },
];

export const paperSpeedupGeomean = 16.5;
/** Paper A built the pdflatex way: three runs plus BibTeX. */
export const fullBuild = { paper: "Paper A", pdflatexSecs: 42 };
export const parbreak = { min: 97.6, max: 99.2 };

export const corpus = {
  documents: 99,
  compared: 81,
  withinOnePage: 79,
  unsupportedRoutedToPdflatex: 13,
  referenceErrors: 5,
  speedupGeomean: 9.6,
  atLeast5x: 89,
  rssRatioGeomean: 0.52,
  rssMaxMB: 241,
  bigBook: { pages: 492, folioMB: 234, pdflatexMB: 75 },
};

export const difftest = { documents: 1500, maxMismatchPct: 2 };

export const pkg = { downloadMB: 39, installedMB: 56 };

/**
 * Parallel throughput on the six papers, `cargo xtask throughput --pdflatex` on
 * 2026-12-02 (same machine, 14 cores, not pinned). folio's jobs are complete builds;
 * pdflatex's are single runs, and a complete build is three of them plus BibTeX.
 */
export const throughput = {
  date: "2026-12-02",
  cores: 14,
  folio: { perMin: 190, jobs: 4, totalMB: 350, jobMB: 75 },
  pdflatex: { runsPerMin: 37, jobs: 12, totalMB: 1200, jobMB: 97, buildsPerMin: 11 },
};

/** Lightleaf, the self-hosted editor that uses folio by default (its README). */
export const lightleaf = { url: "https://github.com/Flecart/lightleaf", binaryMB: 10, idleMB: "30–50" };
