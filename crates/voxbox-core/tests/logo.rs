//! The mark (`ui::logo`): its pixels, and `docs/logo.svg` (the README's and the web page's icon) drawn from them.

use std::path::Path;

use voxbox_core::ui::logo;

#[test]
fn the_art_is_the_size_it_says() {
    assert_eq!(logo::ART.len(), 2 * logo::H as usize);
    for row in logo::ART {
        assert_eq!(row.len(), logo::W as usize, "{row:?}");
    }
}

/// `docs/logo.svg` is `logo::svg()`. After changing the art, `VOXBOX_WRITE_LOGO=1 cargo test --test logo` writes it.
/// Skipped outside the repository (a crates.io download has no `docs/`).
#[test]
fn docs_logo_svg_is_drawn_from_the_art() {
    let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs");
    if !docs.is_dir() {
        eprintln!("no {} (not a checkout of the repository): skipped", docs.display());
        return;
    }
    let path = docs.join("logo.svg");
    let want = logo::svg();
    if std::env::var_os("VOXBOX_WRITE_LOGO").is_some() {
        std::fs::write(&path, &want).unwrap();
    }
    let have = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(have == want, "docs/logo.svg is out of date: run VOXBOX_WRITE_LOGO=1 cargo test --test logo");
}

/// In a browser (a canvas output) the mark is a picture over its cells, not half blocks: a browser font's half
/// blocks leave seams. It is painted once for a cell size.
#[test]
fn on_a_canvas_output_the_mark_is_a_picture() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use voxbox_core::app::App;
    use voxbox_core::render::cmap::ColorMode;
    use voxbox_core::render::gfx::{Gfx, LOGO_SLOT};

    let mut a = App::new(String::new(), ColorMode::TrueColor, 2.0);
    a.set_gfx(Some(Gfx::canvas((8, 16))), None);
    a.panels.show_about = true;
    let draw = |a: &App| {
        let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
        term.draw(|f| voxbox_core::ui::draw(f, a)).unwrap();
        let buf = term.backend().buffer().clone();
        let placed = a.display.gfx.as_ref().unwrap().take_placed();
        (buf, placed)
    };
    let (buf, placed) = draw(&a);
    let p = placed.iter().find(|p| p.slot == LOGO_SLOT).expect("the mark is placed");
    assert_eq!((p.rect.width, p.rect.height), (logo::W, logo::H));
    assert_eq!(p.image.dimensions(), (16 * 8, 8 * 16), "exactly its cells' pixels");
    assert!(!buf.content.iter().any(|c| matches!(c.symbol(), "▀" | "▄")), "no half blocks under it");
    // the lit voxel's top: the middle of the top face (row 4 of the art, a pixel = 8×8 here)
    assert_eq!(p.image.get_pixel(8 * 8, 4 * 8 + 4).0, voxbox_core::render::cmap::PLANE_RGB[0]);
    // the next frame shows the same picture (not painted again)
    let (_, again) = draw(&a);
    assert_eq!(again.iter().find(|q| q.slot == LOGO_SLOT).unwrap().version, p.version);
}
