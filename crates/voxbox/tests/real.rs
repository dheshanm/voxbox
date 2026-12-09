//! Opt-in check against real data: every NIfTI under $VOXBOX_DATA must load and render every plane.
//!
//!   VOXBOX_DATA=/path/to/bids cargo test --release --test real -- --nocapture
//!
//! Skipped (passes) when VOXBOX_DATA is unset. Real data never goes into the repo.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use voxbox_core::app::App;
use voxbox_core::render::cmap::ColorMode;
use voxbox_core::vol::Volume;

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let n = p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        if p.is_dir() {
            walk(&p, out);
        } else if n.ends_with(".nii") || n.ends_with(".nii.gz") || n.ends_with(".hdr") || n.ends_with(".hdr.gz") {
            out.push(p);
        }
    }
}

#[test]
fn every_real_image_loads_and_renders() {
    let Ok(root) = std::env::var("VOXBOX_DATA") else {
        eprintln!("VOXBOX_DATA not set; skipping");
        return;
    };
    let mut files = Vec::new();
    walk(Path::new(&root), &mut files);
    files.sort();
    assert!(!files.is_empty(), "no NIfTI files under {root}");
    let mut failures = Vec::new();
    let mut sidecars = 0;
    for f in &files {
        match Volume::open(f, &Arc::new(AtomicU64::new(0))) {
            Ok(v) => {
                let nt = v.nt;
                if let Some(sc) = &v.sidecar {
                    sidecars += 1;
                    if !sc.errors.is_empty() {
                        failures.push(format!("{}: sidecar errors {:?}", f.display(), sc.errors));
                    }
                }
                let mut app = App::new(f.display().to_string(), ColorMode::TrueColor, 2.0);
                app.set_volume(Box::new(v));
                app.nav.t = nt - 1;
                let mut term = Terminal::new(TestBackend::new(160, 48)).unwrap();
                for zoom in [false, true] {
                    app.layout.zoom = zoom.then_some(app.nav.active);
                    term.draw(|fr| voxbox_core::ui::draw(fr, &app)).unwrap();
                }
                // zoom view: zoom in ×4, pan, step, and check the view stays on the slice
                use voxbox_core::input::{KeyCode, KeyEvent, KeyModifiers};
                for _ in 0..6 {
                    app.handle_key(KeyEvent::from(KeyCode::Char('+')));
                    term.draw(|fr| voxbox_core::ui::draw(fr, &app)).unwrap();
                }
                app.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
                app.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::SHIFT));
                app.handle_key(KeyEvent::from(KeyCode::Up));
                term.draw(|fr| voxbox_core::ui::draw(fr, &app)).unwrap();
                if let Some(v) = app.pointer.hits.borrow().zoom_main {
                    let r = v.region;
                    let (w, h) = (v.frame.w as f64, v.frame.h as f64);
                    let off_x = r.width() < w && (r.x0 < -1e-6 || r.x1 > w + 1e-6);
                    let off_y = r.height() < h && (r.y0 < -1e-6 || r.y1 > h + 1e-6);
                    if off_x || off_y {
                        failures.push(format!("{}: zoomed view left the slice {r:?}", f.display()));
                    }
                } else {
                    failures.push(format!("{}: no zoom view drawn", f.display()));
                }
                app.layout.zoom = None;
                // and through the image renderer (resample + encode every pane)
                let mut picker = ratatui_image::picker::Picker::halfblocks();
                picker.set_protocol_type(ratatui_image::picker::ProtocolType::Iterm2);
                app.set_gfx(Some(voxbox::term::gfx(picker)), None);
                app.layout.zoom = None;
                term.draw(|fr| voxbox_core::ui::draw(fr, &app)).unwrap();
                let images = (0..48u16)
                    .flat_map(|y| (0..160u16).map(move |x| (x, y)))
                    .filter(|&(x, y)| term.backend().buffer()[(x, y)].symbol().contains("]1337;File="))
                    .count();
                if images != app.shown().len() {
                    failures.push(format!("{}: {images} images for {} panes", f.display(), app.shown().len()));
                }
                // both metadata panels, scrolled to the end, plus a colormap
                for key in ['i', 'J'] {
                    app.handle_key(voxbox_core::input::KeyEvent::from(voxbox_core::input::KeyCode::Char(key)));
                    app.handle_key(voxbox_core::input::KeyEvent::from(voxbox_core::input::KeyCode::End));
                    app.handle_key(voxbox_core::input::KeyEvent::from(voxbox_core::input::KeyCode::Char('c')));
                    term.draw(|fr| voxbox_core::ui::draw(fr, &app)).unwrap();
                }
            }
            Err(e) => failures.push(format!("{}: {e}", f.display())),
        }
    }
    eprintln!("{} files ({} with sidecars), {} failed", files.len(), sidecars, failures.len());
    assert!(failures.is_empty(), "{failures:#?}");
}
