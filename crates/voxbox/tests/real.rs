//! Opt-in check against real data: every NIfTI, MGH and NRRD under $VOXBOX_DATA must load and render every plane.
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
        if p.is_dir() {
            walk(&p, out);
        } else if voxbox_core::files::is_image(&p) {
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
    assert!(!files.is_empty(), "no images under {root}");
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

/// A NRRD's own `DWMRI_*` gradient table must say what the FSL `.bval` / `.bvec` files beside it say (pnlpipe writes
/// both): the same b-values, and the same directions (up to sign, which diffusion doesn't see) once turned into the
/// voxel frame.
#[test]
fn nrrd_gradient_tables_agree_with_the_bvec_files_beside_them() {
    let Ok(root) = std::env::var("VOXBOX_DATA") else {
        eprintln!("VOXBOX_DATA not set; skipping");
        return;
    };
    let mut files = Vec::new();
    walk(Path::new(&root), &mut files);
    files.retain(|f| f.extension().is_some_and(|e| e == "nrrd" || e == "nhdr"));
    let mut checked = 0;
    let mut failures = Vec::new();
    for f in &files {
        let Ok(v) = Volume::open(f, &Arc::new(AtomicU64::new(0))) else { continue };
        let (Some(beside), Some(own)) = (&v.gradients, voxbox_core::vol::nrrd::gradients(&v.hdr, v.nt, f)) else {
            continue;
        };
        if !beside.sources.iter().any(|s| s.extension().is_some_and(|e| e == "bvec")) {
            continue;
        }
        checked += 1;
        for (t, (a, b)) in beside.bvals.iter().zip(&own.bvals).enumerate() {
            if (a - b).abs() > 0.01 * a.max(*b) + 5.0 {
                failures.push(format!("{}: volume {t}: b {a} in the .bval, {b} in the header", f.display()));
            }
        }
        let (Some(fsl), Some(hdr)) = (&beside.bvecs, &own.bvecs) else { continue };
        for (t, (a, b)) in fsl.iter().zip(hdr).enumerate() {
            let n = |v: &[f64; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            if n(a) < 1e-6 || n(b) < 1e-6 {
                continue;
            }
            let cos = (a[0] * b[0] + a[1] * b[1] + a[2] * b[2]) / (n(a) * n(b));
            if cos.abs() < 0.999 {
                failures.push(format!("{}: volume {t}: {a:?} in the .bvec, {b:?} from the header", f.display()));
            }
        }
    }
    eprintln!("{checked} NRRD gradient tables checked against .bvec files, {} failed", failures.len());
    assert!(failures.is_empty(), "{failures:#?}");
}
