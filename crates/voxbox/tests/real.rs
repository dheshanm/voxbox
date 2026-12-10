//! Opt-in check against real data: every image under $VOXBOX_DATA must load and render every plane (or be refused
//! for a stated reason: a format voxbox deliberately doesn't read, "… is not supported").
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
    let mut refused = Vec::new();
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
            Err(e) if e.contains("is not supported") || e.contains("are not supported") => refused.push(e),
            Err(e) => failures.push(format!("{}: {e}", f.display())),
        }
    }
    for e in &refused {
        eprintln!("refused: {e}");
    }
    eprintln!(
        "{} files ({} with sidecars), {} refused (unsupported), {} failed",
        files.len(),
        sidecars,
        refused.len(),
        failures.len()
    );
    assert!(failures.is_empty(), "{failures:#?}");
}

/// A NRRD's own `DWMRI_*` gradient table must say what the FSL `.bval` / `.bvec` files beside it say (some pipelines
/// write both): the same b-values, and the same directions (up to sign, which diffusion doesn't see) once turned into the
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

/// Every DICOM series under $VOXBOX_DATA that has dcm2niix's conversion in a `dcm2niix/` folder beside it (named
/// `<series number>_…`, one file per echo when dcm2niix split them) must read as the same image: the same canonical
/// grid in the same place, the same values in every voxel of the first and last volume, and the same gradients.
#[test]
fn dicom_series_match_dcm2niix() {
    let Ok(root) = std::env::var("VOXBOX_DATA") else {
        eprintln!("VOXBOX_DATA not set; skipping");
        return;
    };
    let mut truth_dirs = Vec::new();
    find_dirs(Path::new(&root), "dcm2niix", &mut truth_dirs);
    let (mut checked, mut failures) = (0, Vec::new());
    for truth in &truth_dirs {
        let sample = truth.parent().unwrap();
        // the series under the sample (outside dcm2niix/), one file each
        let mut dirs = Vec::new();
        all_dirs(sample, &mut dirs);
        dirs.retain(|d| !d.starts_with(truth));
        for dir in dirs {
            let files: Vec<PathBuf> = std::fs::read_dir(&dir)
                .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect())
                .unwrap_or_default();
            let mut files = files;
            files.sort();
            for f in voxbox_core::vol::dicom::one_per_series(&files) {
                let v = match Volume::open(&f, &Arc::new(AtomicU64::new(0))) {
                    Ok(v) => v,
                    Err(e) => {
                        failures.push(format!("{}: {e}", f.display()));
                        continue;
                    }
                };
                let field = |k: &str| v.hdr.fields.iter().find(|(n, _)| n == k).map(|(_, x)| x.clone());
                let Some(number) = field("SeriesNumber") else { continue };
                let mut niis: Vec<PathBuf> = std::fs::read_dir(truth)
                    .unwrap()
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        let n = p.file_name().unwrap().to_string_lossy().to_string();
                        n.starts_with(&format!("{number}_")) && n.ends_with(".nii.gz")
                    })
                    .collect();
                niis.sort();
                // dcm2niix splits echoes into files (voxbox keeps them as volumes), and a series' orientations
                // (voxbox shows the one of the file opened: compare with the file in the same place)
                let same_place = |p: &PathBuf| {
                    let n = Volume::open(p, &Arc::new(AtomicU64::new(0))).unwrap();
                    n.canon.dims == v.canon.dims
                        && (0..3).all(|i| (n.canon.world([0, 0, 0])[i] - v.canon.world([0, 0, 0])[i]).abs() < 0.05)
                };
                let pairs: Vec<(usize, PathBuf)> = match niis.len() {
                    0 => continue,
                    1 => vec![(0, niis[0].clone())],
                    n if n == v.nt => niis.iter().cloned().enumerate().collect(),
                    n => match niis.iter().find(|p| same_place(p)) {
                        Some(p) => vec![(0, p.clone())],
                        None => {
                            failures.push(format!("{}: {} volumes, {n} dcm2niix files", f.display(), v.nt));
                            continue;
                        }
                    },
                };
                let split = niis.len() == v.nt && v.nt > 1;
                for (t0, nii) in pairs {
                    checked += 1;
                    let n = Volume::open(&nii, &Arc::new(AtomicU64::new(0))).unwrap();
                    let tag =
                        format!("{} (series {number}) vs {}", f.display(), nii.file_name().unwrap().to_string_lossy());
                    if v.canon.dims != n.canon.dims {
                        failures.push(format!("{tag}: canonical dims {:?} vs {:?}", v.canon.dims, n.canon.dims));
                        continue;
                    }
                    let d = v.canon.dims;
                    for c in [[0, 0, 0], [d[0] - 1, d[1] - 1, d[2] - 1], [d[0] - 1, 0, 0], [0, d[1] - 1, d[2] - 1]] {
                        let (a, b) = (v.canon.world(c), n.canon.world(c));
                        if (0..3).any(|i| (a[i] - b[i]).abs() > 0.05) {
                            failures.push(format!("{tag}: voxel {c:?} at {a:?} vs {b:?}"));
                        }
                    }
                    let vols = if split { vec![(t0, 0)] } else { vec![(0, 0), (v.nt - 1, n.nt - 1)] };
                    for (tv, tn) in vols {
                        let mut bad = 0usize;
                        for k in 0..d[2] {
                            for j in 0..d[1] {
                                for i in 0..d[0] {
                                    let (a, b) = (v.at([i, j, k], tv), n.at([i, j, k], tn));
                                    if (a - b).abs() > 1e-3 * a.abs().max(b.abs()).max(1.0) {
                                        bad += 1;
                                    }
                                }
                            }
                        }
                        if bad > 0 {
                            failures.push(format!("{tag}: volume {tv}: {bad} voxels differ"));
                        }
                    }
                    if let (Some(g), Some(h)) = (&v.gradients, &n.gradients) {
                        let close = g.bvals.iter().zip(&h.bvals).all(|(a, b)| (a - b).abs() <= 0.01 * a.max(*b) + 5.0);
                        if !close || g.bvals.len() != h.bvals.len() {
                            failures.push(format!("{tag}: b-values {:?} vs {:?}", g.bvals, h.bvals));
                        }
                        if let (Some(a), Some(b)) = (&g.bvecs, &h.bvecs) {
                            for (t, (x, y)) in a.iter().zip(b).enumerate() {
                                let (nx, ny) = (
                                    (x[0] * x[0] + x[1] * x[1] + x[2] * x[2]).sqrt(),
                                    (y[0] * y[0] + y[1] * y[1] + y[2] * y[2]).sqrt(),
                                );
                                if nx > 1e-6
                                    && ny > 1e-6
                                    && ((x[0] * y[0] + x[1] * y[1] + x[2] * y[2]) / (nx * ny)).abs() < 0.999
                                {
                                    failures.push(format!("{tag}: volume {t}: direction {x:?} vs {y:?}"));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    eprintln!("{checked} DICOM series checked against dcm2niix, {} failed", failures.len());
    assert!(failures.is_empty(), "{failures:#?}");
}

/// A DICOM file compressed losslessly (or stored big endian) must read as exactly the same image as its twin stored as
/// is, found by name anywhere under $VOXBOX_DATA (pydicom's test files: `MR_small_RLE.dcm` and `MR_small.dcm`,
/// `MR2_J2KR.dcm` and `MR2_UNCR.dcm`, …).
#[test]
fn lossless_dicom_matches_its_native_twin() {
    let Ok(root) = std::env::var("VOXBOX_DATA") else {
        eprintln!("VOXBOX_DATA not set; skipping");
        return;
    };
    let mut files = Vec::new();
    walk(Path::new(&root), &mut files);
    files.retain(|f| f.extension().is_some_and(|e| e == "dcm"));
    let name = |p: &PathBuf| p.file_stem().unwrap().to_string_lossy().to_string();
    let twin_of = |n: &str| -> Option<String> {
        for marker in ["_RLE", "_jp2klossless", "_jpeg_2k_lossless", "_big_endian", "_bigendian"] {
            if let Some(base) = n.strip_suffix(marker) {
                return Some(base.to_string());
            }
        }
        n.strip_suffix("_J2KR").map(|b| format!("{b}_UNCR"))
    };
    let (mut checked, mut failures) = (0, Vec::new());
    for f in &files {
        let Some(twin) = twin_of(&name(f)) else { continue };
        let Some(native) = files.iter().find(|g| name(g) == twin) else { continue };
        let open = |p: &PathBuf| Volume::open(p, &Arc::new(AtomicU64::new(0)));
        let (a, b) = match (open(f), open(native)) {
            (Ok(a), Ok(b)) => (a, b),
            (Err(e), _) | (_, Err(e)) => {
                failures.push(format!("{}: {e}", f.display()));
                continue;
            }
        };
        checked += 1;
        if a.canon.dims != b.canon.dims || a.nt != b.nt {
            failures.push(format!("{}: {:?}×{} vs {:?}×{}", f.display(), a.canon.dims, a.nt, b.canon.dims, b.nt));
            continue;
        }
        let d = a.canon.dims;
        let mut bad = 0usize;
        for t in 0..a.nt {
            for k in 0..d[2] {
                for j in 0..d[1] {
                    for i in 0..d[0] {
                        if a.at([i, j, k], t) != b.at([i, j, k], t) {
                            bad += 1;
                        }
                    }
                }
            }
        }
        if bad > 0 {
            failures.push(format!("{}: {bad} voxels differ from {}", f.display(), native.display()));
        }
    }
    eprintln!("{checked} lossless DICOM files checked against their native twins, {} failed", failures.len());
    assert!(failures.is_empty(), "{failures:#?}");
}

fn find_dirs(dir: &Path, name: &str, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if p.file_name().is_some_and(|n| n == name) {
                out.push(p);
            } else {
                find_dirs(&p, name, out);
            }
        }
    }
}

fn all_dirs(dir: &Path, out: &mut Vec<PathBuf>) {
    out.push(dir.to_path_buf());
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        if e.path().is_dir() {
            all_dirs(&e.path(), out);
        }
    }
}
