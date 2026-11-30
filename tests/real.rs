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
use voxbox::app::App;
use voxbox::render::cmap::ColorMode;
use voxbox::vol::Volume;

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
    for f in &files {
        match Volume::open(f, &Arc::new(AtomicU64::new(0))) {
            Ok(v) => {
                let nt = v.nt;
                let mut app = App::new(f.display().to_string(), ColorMode::TrueColor, 2.0);
                app.set_volume(Box::new(v));
                app.t = nt - 1;
                let mut term = Terminal::new(TestBackend::new(160, 48)).unwrap();
                for zoom in [false, true] {
                    app.maximized = zoom.then_some(app.active);
                    term.draw(|fr| voxbox::ui::draw(fr, &app)).unwrap();
                }
            }
            Err(e) => failures.push(format!("{}: {e}", f.display())),
        }
    }
    eprintln!("{} files, {} failed", files.len(), failures.len());
    assert!(failures.is_empty(), "{failures:#?}");
}
