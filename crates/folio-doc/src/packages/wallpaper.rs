//! wallpaper (SPEC §5.8): `\ThisLLCornerWallPaper{scale}{file}` and its relatives put an
//! image behind the page's material, scaled to fit `scale\paperwidth` by
//! `scale\paperheight` (keeping its aspect ratio) at a corner or the centre of the
//! paper; the `This` forms on the page they land on, the others on every page until
//! `\ClearWallPaper`. Lowered to `Node::Image` with an `@wallpaper` key; the
//! typesetter turns it into a `PageMarker::Wallpaper` (`typeset/inline.rs::image_node`)
//! and `typeset/pages.rs` draws it when the page is composed. Tiled wallpapers are not
//! modelled (W0301).

use super::api::prelude::*;

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["wallpaper"],
    commands: &[
        (
            &[
                "LLCornerWallPaper",
                "ThisLLCornerWallPaper",
                "ULCornerWallPaper",
                "ThisULCornerWallPaper",
                "LRCornerWallPaper",
                "ThisLRCornerWallPaper",
                "URCornerWallPaper",
                "ThisURCornerWallPaper",
                "CenterWallPaper",
                "ThisCenterWallPaper",
            ],
            wallpaper,
        ),
        (
            &[
                "TileWallPaper",
                "ThisTileWallPaper",
                "TileSquareWallPaper",
                "ThisTileSquareWallPaper",
            ],
            tile,
        ),
        (&["ClearWallPaper"], clear),
    ],
    signatures: SIGNATURES,
    ..Module::EMPTY
};

/// `signatures/wallpaper.sig`, generated from here
/// (`FOLIO_REGEN_SIGS=1 cargo test -p folio-doc --lib s5_8_module_signatures`).
const SIGNATURES: &str = r"\LLCornerWallPaper  m m
\ThisLLCornerWallPaper  m m
\ULCornerWallPaper  m m
\ThisULCornerWallPaper  m m
\LRCornerWallPaper  m m
\ThisLRCornerWallPaper  m m
\URCornerWallPaper  m m
\ThisURCornerWallPaper  m m
\CenterWallPaper  m m
\ThisCenterWallPaper  m m
\TileWallPaper  m m m
\ThisTileWallPaper  m m m
\TileSquareWallPaper  m m
\ThisTileSquareWallPaper  m m
\ClearWallPaper
";

/// `\[This]<corner>WallPaper{scale}{file}`.
fn wallpaper(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let this = call.name.starts_with("This");
    let name = call.name.trim_start_matches("This");
    let corner = name
        .trim_end_matches("WallPaper")
        .trim_end_matches("Corner");
    let scale = call.text_or(b, 0, "1");
    let file = call.text_or(b, 1, "");
    let scale = scale.trim();
    out.push(Node::Image {
        path: file,
        opts: vec![
            ("width".into(), format!("{scale}\\paperwidth")),
            ("height".into(), format!("{scale}\\paperheight")),
            ("keepaspectratio".into(), String::new()),
            (
                "@wallpaper".into(),
                format!("{corner}{}", if this { "" } else { "*" }),
            ),
        ],
    });
    true
}

/// Tiled wallpapers: not modelled.
fn tile(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    warn_unsupported(
        b,
        "wallpaper-tile",
        call.span(),
        "tiled wallpapers are not supported (SPEC §5.8); the page has none",
    );
    true
}

/// `\ClearWallPaper`: no wallpaper from the next page on.
fn clear(_b: &mut Builder<'_>, _call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    out.push(Node::Image {
        path: String::new(),
        opts: vec![("@wallpaper".into(), "clear".into())],
    });
    true
}

#[cfg(test)]
mod tests {
    use crate::testing::compile_body;

    /// SPEC §5.8: a wallpaper takes no room on the page and is not reported as unknown.
    #[test]
    fn s5_8_wallpaper_takes_no_room() {
        let c = compile_body(
            "wallpaper",
            r"\ThisLLCornerWallPaper{0.5}{example-image}\ClearWallPaper Text after.",
        );
        assert!(
            !c.codes().iter().any(|c| c.starts_with("W000")),
            "{:?}",
            c.codes()
        );
        if let Some(t) = c.text() {
            assert!(t.contains("Text after"), "{t}");
        }
    }
}
