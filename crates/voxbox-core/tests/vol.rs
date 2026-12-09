//! Reading and orientation: every file variant of the same anatomy must give the same canonical (RAS+) volume.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use voxbox_core::render::Plane;
use voxbox_core::render::slice;
use voxbox_core::vol::orient::{Affine, Canon};
use voxbox_core::vol::synth::{self, Spec};
use voxbox_core::vol::{DType, Header, Volume};

fn open(p: &Path) -> Volume {
    Volume::open(p, &Arc::new(AtomicU64::new(0))).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// Canonical grid (R, A, S) of 20×24×22 voxels at 8 mm, centred on the origin.
const CDIMS: [usize; 3] = [20, 24, 22];
const SP: f64 = 8.0;

/// Affine whose voxel axis `v` points along world axis `world[v]` with sign `sign[v]`; returns voxel dims too.
fn oriented(world: [usize; 3], sign: [f64; 3]) -> ([usize; 3], Affine) {
    let dims: [usize; 3] = std::array::from_fn(|v| CDIMS[world[v]]);
    let mut a = [[0.0; 4]; 3];
    for v in 0..3 {
        a[world[v]][v] = sign[v] * SP;
        a[world[v]][3] = -sign[v] * SP * (dims[v] as f64 - 1.0) / 2.0;
    }
    (dims, a)
}

struct Variant {
    name: &'static str,
    world: [usize; 3],
    sign: [f64; 3],
    version: u8,
    be: bool,
    gzip: bool,
    pair: bool,
    dtype: DType,
}

const VARIANTS: &[Variant] = &[
    Variant {
        name: "ras",
        world: [0, 1, 2],
        sign: [1., 1., 1.],
        version: 1,
        be: false,
        gzip: false,
        pair: false,
        dtype: DType::F32,
    },
    Variant {
        name: "las_gz",
        world: [0, 1, 2],
        sign: [-1., 1., 1.],
        version: 1,
        be: false,
        gzip: true,
        pair: false,
        dtype: DType::I16,
    },
    Variant {
        name: "lps_be",
        world: [0, 1, 2],
        sign: [-1., -1., 1.],
        version: 1,
        be: true,
        gzip: false,
        pair: false,
        dtype: DType::I16,
    },
    Variant {
        name: "asr_n2",
        world: [1, 2, 0],
        sign: [1., 1., 1.],
        version: 2,
        be: false,
        gzip: false,
        pair: false,
        dtype: DType::F64,
    },
    Variant {
        name: "pil_n2_be_gz",
        world: [1, 2, 0],
        sign: [-1., -1., -1.],
        version: 2,
        be: true,
        gzip: true,
        pair: false,
        dtype: DType::U16,
    },
    Variant {
        name: "sla_pair",
        world: [2, 0, 1],
        sign: [1., -1., 1.],
        version: 1,
        be: false,
        gzip: false,
        pair: true,
        dtype: DType::I32,
    },
    Variant {
        name: "rai_pair_gz",
        world: [0, 1, 2],
        sign: [1., 1., -1.],
        version: 1,
        be: true,
        gzip: true,
        pair: true,
        dtype: DType::F32,
    },
];

fn write_variant(dir: &Path, v: &Variant) -> PathBuf {
    let (dims, a) = oriented(v.world, v.sign);
    let mut s = Spec::new([dims[0], dims[1], dims[2], 2], v.dtype, a);
    s.version = v.version;
    s.big_endian = v.be;
    s.gzip = v.gzip;
    s.pair = v.pair;
    let ext = match (v.pair, v.gzip) {
        (true, true) => "hdr.gz",
        (true, false) => "hdr",
        (false, true) => "nii.gz",
        (false, false) => "nii",
    };
    synth::write_phantom(&dir.join(format!("{}.{ext}", v.name)), &s).unwrap()
}

#[test]
fn every_variant_canonicalises_to_the_same_volume() {
    let dir = tempfile::tempdir().unwrap();
    let reference = open(&write_variant(dir.path(), &VARIANTS[0]));
    assert_eq!(reference.canon.dims, CDIMS);
    for v in VARIANTS {
        let vol = open(&write_variant(dir.path(), v));
        assert_eq!(vol.canon.dims, CDIMS, "{}", v.name);
        assert_eq!(vol.canon.spacing, [SP; 3], "{}", v.name);
        assert_eq!(vol.nt, 2, "{}", v.name);
        assert!(!vol.canon.oblique, "{}", v.name);
        for t in 0..2 {
            for k in 0..CDIMS[2] {
                for j in 0..CDIMS[1] {
                    for i in 0..CDIMS[0] {
                        let c = [i, j, k];
                        let (a, b) = (reference.at(c, t), vol.at(c, t));
                        // integer types round the phantom's noise
                        assert!((a - b).abs() <= 0.5, "{} at {c:?} t{t}: {a} vs {b}", v.name);
                        let w = vol.canon.world(c);
                        let e: [f64; 3] = std::array::from_fn(|r| (c[r] as f64 - (CDIMS[r] as f64 - 1.0) / 2.0) * SP);
                        assert_eq!(w, e, "{} world of {c:?}", v.name);
                    }
                }
            }
        }
    }
}

#[test]
fn axis_codes() {
    let dir = tempfile::tempdir().unwrap();
    let codes: Vec<String> = VARIANTS.iter().map(|v| open(&write_variant(dir.path(), v)).canon.code()).collect();
    assert_eq!(codes, ["RAS", "LAS", "LPS", "ASR", "PIL", "SLA", "RAI"]);
}

/// The phantom's bright marker sits in the LEFT superior hemisphere: it must show on screen left in
/// neurological axial/coronal views, on screen right in radiological ones.
#[test]
fn left_marker_lands_on_the_correct_side() {
    let dir = tempfile::tempdir().unwrap();
    for v in VARIANTS {
        let vol = open(&write_variant(dir.path(), v));
        // marker centre (-40, 0, 40) mm -> canonical index
        let c: [usize; 3] = std::array::from_fn(|r| {
            let w = [-40.0, 0.0, 40.0][r];
            (w / SP + (CDIMS[r] as f64 - 1.0) / 2.0).round() as usize
        });
        assert!(vol.at(c, 0) > 1300.0, "{}: marker missing at {c:?}", v.name);
        for p in [Plane::Axial, Plane::Coronal] {
            let s = slice::extract(&vol, p, c, 0, false);
            let (x, _) = p.cursor_xy(vol.canon.dims, c, false);
            assert!(x < s.w / 2, "{}: {p:?} neurological marker at x {x} of {}", v.name, s.w);
            let (xr, _) = p.cursor_xy(vol.canon.dims, c, true);
            assert!(xr > s.w / 2, "{}: {p:?} radiological marker at x {xr}", v.name);
            let sr = slice::extract(&vol, p, c, 0, true);
            assert!(sr.px[p.cursor_xy(vol.canon.dims, c, true).1 * sr.w + xr] > 1300.0, "{}", v.name);
        }
    }
}

#[test]
fn slices_are_displayed_with_superior_and_anterior_up() {
    let dir = tempfile::tempdir().unwrap();
    // value encodes the canonical index: 10000*i + 100*j + k
    let (dims, a) = oriented([0, 1, 2], [1., 1., 1.]);
    let s = Spec::new([dims[0], dims[1], dims[2], 1], DType::F64, a);
    let p = synth::write(&dir.path().join("idx.nii"), &s, |x, y, z, _| (x * 10000 + y * 100 + z) as f64).unwrap();
    let vol = open(&p);
    let c = [3, 5, 7];
    let decode = |v: f32| {
        let v = v as usize;
        (v / 10000, (v / 100) % 100, v % 100)
    };
    // axial (k fixed): top-left = (i 0, j max), x grows with i
    let ax = slice::extract(&vol, Plane::Axial, c, 0, false);
    assert_eq!((ax.w, ax.h), (20, 24));
    assert_eq!(decode(ax.px[0]), (0, 23, 7));
    assert_eq!(decode(ax.px[1]), (1, 23, 7));
    assert_eq!(decode(ax.px[ax.w]), (0, 22, 7));
    // coronal (j fixed): top-left = (i 0, k max)
    let co = slice::extract(&vol, Plane::Coronal, c, 0, false);
    assert_eq!(decode(co.px[0]), (0, 5, 21));
    // sagittal (i fixed): x = j (anterior to the right), top = k max
    let sa = slice::extract(&vol, Plane::Sagittal, c, 0, false);
    assert_eq!(decode(sa.px[0]), (3, 0, 21));
    assert_eq!(decode(sa.px[sa.w - 1]), (3, 23, 21));
    // radiological mirrors axial/coronal, not sagittal
    let axr = slice::extract(&vol, Plane::Axial, c, 0, true);
    assert_eq!(decode(axr.px[0]), (19, 23, 7));
    let sar = slice::extract(&vol, Plane::Sagittal, c, 0, true);
    assert_eq!(decode(sar.px[0]), (3, 0, 21));
    // cursor round-trips through screen coordinates
    for p in Plane::ALL {
        for radio in [false, true] {
            let (x, y) = p.cursor_xy(vol.canon.dims, c, radio);
            assert_eq!(p.from_xy(vol.canon.dims, c, x, y, radio), c);
        }
    }
}

#[test]
fn datatypes_scaling_and_volumes() {
    let dir = tempfile::tempdir().unwrap();
    let a = synth::diag([4, 3, 2], [1.0, 1.0, 1.0]);
    let f = |x: usize, y: usize, z: usize, t: usize| (x + 2 * y + 3 * z + 5 * t) as f64;
    let types = [
        DType::U8,
        DType::I8,
        DType::I16,
        DType::U16,
        DType::I32,
        DType::U32,
        DType::I64,
        DType::U64,
        DType::F32,
        DType::F64,
        DType::C64,
        DType::C128,
        DType::Rgb24,
        DType::Rgba32,
    ];
    for dt in types {
        for be in [false, true] {
            let mut s = Spec::new([4, 3, 2, 3], dt, a);
            s.big_endian = be;
            let p = synth::write(&dir.path().join(format!("{}_{be}.nii", dt.name())), &s, f).unwrap();
            let vol = open(&p);
            assert_eq!(vol.dtype, dt);
            assert_eq!(vol.nt, 3);
            for t in 0..3 {
                for c in [[0, 0, 0], [3, 2, 1], [1, 2, 0]] {
                    let want = f(c[0], c[1], c[2], t) as f32;
                    assert!((vol.at(c, t) - want).abs() < 0.02, "{} be={be} {c:?} t{t}: {}", dt.name(), vol.at(c, t));
                }
            }
        }
    }
    // scl_slope / scl_inter apply to stored values
    let mut s = Spec::new([4, 3, 2, 1], DType::I16, a);
    s.slope = 0.5;
    s.inter = -3.0;
    let p = synth::write(&dir.path().join("scaled.nii"), &s, f).unwrap();
    let vol = open(&p);
    assert_eq!(vol.at([3, 2, 1], 0), f(3, 2, 1, 0) as f32);
}

#[test]
fn errors_are_reported() {
    let dir = tempfile::tempdir().unwrap();
    let junk = dir.path().join("junk.nii");
    std::fs::write(&junk, b"this is not a nifti file at all").unwrap();
    let e = Volume::open(&junk, &Arc::new(AtomicU64::new(0))).err().unwrap();
    assert!(e.contains("not a NIfTI"), "{e}");

    let s = Spec::new([8, 8, 8, 1], DType::F32, synth::diag([8, 8, 8], [1.0; 3]));
    let p = synth::write(&dir.path().join("ok.nii"), &s, |_, _, _, _| 1.0).unwrap();
    let bytes = std::fs::read(&p).unwrap();
    let short = dir.path().join("short.nii");
    std::fs::write(&short, &bytes[..bytes.len() - 100]).unwrap();
    let e = Volume::open(&short, &Arc::new(AtomicU64::new(0))).err().unwrap();
    assert!(e.contains("ends early"), "{e}");

    let e = Volume::open(&dir.path().join("lonely.hdr"), &Arc::new(AtomicU64::new(0))).err().unwrap();
    assert!(e.contains("no .img"), "{e}");
}

fn header_with_quatern(d: f64, pixdim: [f64; 4]) -> Header {
    let mut h = Header { version: 1, qform_code: 1, ..Default::default() };
    h.dim = [3, 10, 10, 10, 1, 1, 1, 1];
    h.pixdim = [pixdim[0], pixdim[1], pixdim[2], pixdim[3], 0., 0., 0., 0.];
    h.quatern = [0.0, 0.0, d];
    h
}

#[test]
fn qform_rotation_and_oblique_flag() {
    // 90° about z: voxel x -> world +A, voxel y -> world -R (L)
    let h = header_with_quatern((45f64).to_radians().sin(), [1.0, 2.0, 3.0, 4.0]);
    let c = Canon::new(&h);
    assert_eq!(c.code(), "ALS");
    assert!(!c.oblique);
    assert_eq!(c.spacing, [3.0, 2.0, 4.0]);
    // qfac = -1 flips the third voxel axis
    let mut h2 = h.clone();
    h2.pixdim[0] = -1.0;
    assert_eq!(Canon::new(&h2).code(), "ALI");
    // 10° about z is oblique but still maps to RAS
    let h3 = header_with_quatern((5f64).to_radians().sin(), [1.0, 1.0, 1.0, 1.0]);
    let c3 = Canon::new(&h3);
    assert_eq!(c3.code(), "RAS");
    assert!(c3.oblique);
    assert!((c3.obliquity - 10.0).abs() < 1e-6, "{}", c3.obliquity);
    // no qform/sform: pixdim only
    let mut h4 = h.clone();
    h4.qform_code = 0;
    let c4 = Canon::new(&h4);
    assert_eq!(c4.code(), "RAS");
    assert_eq!(c4.spacing, [2.0, 3.0, 4.0]);
}

#[test]
fn display_range_is_robust() {
    let dir = tempfile::tempdir().unwrap();
    let s = Spec::new([10, 10, 10, 1], DType::F32, synth::diag([10, 10, 10], [1.0; 3]));
    // mostly 0..100 with one huge outlier
    let p = synth::write(
        &dir.path().join("r.nii"),
        &s,
        |x, y, z, _| if (x, y, z) == (0, 0, 0) { 1e6 } else { (x * 10 + y) as f64 },
    )
    .unwrap();
    let v = open(&p);
    assert_eq!(v.minmax, (0.0, 1e6));
    assert!(v.range.1 < 100.0, "{:?}", v.range);
    // a binary mask that is mostly zero falls back to min..max
    let p = synth::write(&dir.path().join("m.nii"), &s, |x, y, z, _| if (x, y, z) == (5, 5, 5) { 1.0 } else { 0.0 })
        .unwrap();
    assert_eq!(open(&p).range, (0.0, 1.0));
}

#[test]
fn shrinking_averages_instead_of_aliasing() {
    use ratatui::style::Color;
    use voxbox_core::render::cmap::{ColorMode, Window};
    use voxbox_core::render::halfblock::SliceView;
    use voxbox_core::render::view::Region;
    // 8×8 checkerboard of 0/1 shown in 4×4 pixels: every pixel covers 2×2 voxels -> mid gray, not black/white
    let px = (0..64).map(|i| ((i % 8 + i / 8) % 2) as f32).collect();
    let s = slice::Slice { w: 8, h: 8, sx: 1.0, sy: 1.0, px };
    let view = SliceView {
        slice: &s,
        region: Region { x0: 0.0, x1: 8.0, y0: 0.0, y1: 8.0 },
        window: Window { lo: 0.0, hi: 1.0 },
        cmap: voxbox_core::render::cmap::Colormap::Gray,
        mode: ColorMode::TrueColor,
        smooth: true,
        crosshair: None,
        cross_colors: [[0; 3]; 2],
        overview: None,
        overlay: None,
        jump: None,
    };
    for c in view.canvas(4, 2) {
        assert_eq!(c, Some(Color::Rgb(128, 128, 128)));
    }
}

#[test]
fn image_placement_keeps_mm_proportions_and_whole_cells() {
    use ratatui::layout::Rect;
    use voxbox_core::render::gfx::place;
    // 100×50 mm slice into 40×20 cells of 10×20 px (400×400 px): width-limited, 400×200 px content
    let p = place(Rect::new(5, 3, 40, 20), (10, 20), 100, 50, 1.0, 1.0).unwrap();
    assert_eq!((p.dw, p.dh), (400, 200));
    assert_eq!(p.rect, Rect::new(5, 8, 40, 10));
    assert_eq!((p.cw, p.ch), (400, 200));
    // anisotropic voxels: 50×50 voxels of 2×1 mm are 100×50 mm, same shape as above
    let q = place(Rect::new(5, 3, 40, 20), (10, 20), 50, 50, 2.0, 1.0).unwrap();
    assert_eq!((q.dw, q.dh), (400, 200));
    // canvas is whole cells, content centred in it
    let r = place(Rect::new(0, 0, 33, 17), (9, 19), 7, 5, 1.0, 1.0).unwrap();
    assert_eq!((r.cw, r.ch), (r.rect.width as u32 * 9, r.rect.height as u32 * 19));
    assert!(r.ox + r.dw <= r.cw && r.oy + r.dh <= r.ch);
}

#[test]
fn painted_crosshair_crosses_at_the_cursor_voxel() {
    use voxbox_core::render::cmap::{Colormap, Window};
    use voxbox_core::render::gfx::paint;
    use voxbox_core::render::view::Region;
    let crosshair = Colormap::Gray.crosshair();
    let s = slice::Slice { w: 10, h: 10, sx: 1.0, sy: 1.0, px: vec![0.5; 100] };
    let whole = Region { x0: 0.0, x1: 10.0, y0: 0.0, y1: 10.0 };
    let win = Window { lo: 0.0, hi: 1.0 };
    let img = paint(&s, (100, 100), whole, win, Colormap::Gray, true, Some((2, 7)), None, 10);
    let (cx, cy) = (25, 75); // centre of voxel (2, 7) at 10 px per voxel
    assert_eq!(img.get_pixel(cx, 5).0, crosshair, "vertical line");
    assert_eq!(img.get_pixel(95, cy).0, crosshair, "horizontal line");
    assert_eq!(img.get_pixel(cx, cy).0, [128, 128, 128], "gap keeps the cursor voxel visible");
    assert_eq!(img.get_pixel(60, 30).0, [128, 128, 128]);

    // zoomed ×2 on voxels 0..5: voxel (2, 7) is off-canvas vertically, so only the vertical line shows
    let zoomed = Region { x0: 0.0, x1: 5.0, y0: 0.0, y1: 5.0 };
    let img = paint(&s, (100, 100), zoomed, win, Colormap::Gray, true, Some((2, 7)), None, 10);
    assert_eq!(img.get_pixel(50, 10).0, crosshair);
    assert_eq!(img.get_pixel(10, 50).0, [128, 128, 128]);

    // overview box: the outline is drawn, outside it is dimmed, inside untouched
    let bx = Region { x0: 2.0, x1: 6.0, y0: 2.0, y1: 6.0 };
    let img = paint(&s, (100, 100), whole, win, Colormap::Gray, true, None, Some(bx), 10);
    assert_eq!(img.get_pixel(20, 40).0, Colormap::Gray.box_color(), "left edge");
    assert_eq!(img.get_pixel(40, 40).0, [128, 128, 128], "inside");
    assert_eq!(img.get_pixel(90, 90).0, [57, 57, 57], "outside, dimmed");
    // outside the slice is black
    let pad = Region { x0: -5.0, x1: 15.0, y0: 0.0, y1: 10.0 };
    let img = paint(&s, (100, 50), pad, win, Colormap::Gray, true, None, None, 10);
    assert_eq!(img.get_pixel(5, 25).0, [0, 0, 0]);
    assert_eq!(img.get_pixel(50, 25).0, [128, 128, 128]);
}

#[test]
fn enlarged_voxels_are_crisp_by_default() {
    use std::collections::BTreeSet;
    use voxbox_core::render::cmap::{ColorMode, Colormap, Window};
    use voxbox_core::render::gfx::paint;
    use voxbox_core::render::view::Region;
    // 3×3 checkerboard enlarged to 90×90 px (30 px per voxel, as when zoomed in)
    let px = (0..9).map(|i| (i % 2) as f32).collect();
    let s = slice::Slice { w: 3, h: 3, sx: 1.0, sy: 1.0, px };
    let whole = Region { x0: 0.0, x1: 3.0, y0: 0.0, y1: 3.0 };
    let win = Window { lo: 0.0, hi: 1.0 };
    let colours = |smooth| {
        let img = paint(&s, (90, 90), whole, win, Colormap::Gray, smooth, None, None, 10);
        img.pixels().map(|p| p.0).collect::<BTreeSet<_>>()
    };
    // the default (App::smooth = false): only the two voxel values, every voxel a flat 30×30 square
    let app = voxbox_core::app::App::new("x".into(), ColorMode::TrueColor, 2.0);
    assert!(!app.display.smooth);
    assert_eq!(colours(false), BTreeSet::from([[0, 0, 0], [255, 255, 255]]));
    let img = paint(&s, (90, 90), whole, win, Colormap::Gray, false, None, None, 10);
    for (x, y) in [(0, 0), (29, 29), (30, 0), (59, 29), (60, 60), (89, 89)] {
        let v = (x / 30 + 3 * (y / 30)) % 2;
        assert_eq!(img.get_pixel(x, y).0, [255 * v as u8; 3], "({x}, {y})");
    }
    // bilinear (s / --smooth) blends neighbours
    assert!(colours(true).len() > 2);
}

#[test]
fn world_positions_round_trip_to_the_same_voxel() {
    let dir = tempfile::tempdir().unwrap();
    for v in VARIANTS {
        let vol = open(&write_variant(dir.path(), v));
        let c = &vol.canon;
        for p in [[0, 0, 0], [3, 17, 9], [19, 23, 21], [10, 12, 11]] {
            let back = c.from_world(c.world(p)).unwrap();
            assert_eq!(c.nearest(back), p, "{} at {p:?}", v.name);
            assert!(back.iter().zip(p).all(|(b, p)| (b - p as f64).abs() < 1e-9), "{} {back:?}", v.name);
        }
        // outside the field of view: nearest voxel inside
        assert_eq!(
            c.nearest(c.from_world([1e4, -1e4, 0.0]).unwrap()),
            [CDIMS[0] - 1, 0, c.nearest(c.from_world([0.0; 3]).unwrap())[2]]
        );
    }
    // oblique (10° about z): still exact through the full affine
    let c = Canon::new(&header_with_quatern((5f64).to_radians().sin(), [1.0, 1.0, 1.0, 1.0]));
    for p in [[0.0, 0.0, 0.0], [2.5, 7.0, 3.25]] {
        let back = c.from_world(c.world_f(p)).unwrap();
        assert!(back.iter().zip(p).all(|(b, p)| (b - p).abs() < 1e-9), "{back:?} vs {p:?}");
    }
    // a singular sform is never used (pixdim fallback), so positions still map
    let mut h = header_with_quatern(0.0, [1.0, 1.0, 1.0, 1.0]);
    h.qform_code = 0;
    h.sform_code = 1;
    h.srow = [[1.0, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
    let c = Canon::new(&h);
    assert_eq!(c.nearest(c.from_world([2.0, 3.0, 4.0]).unwrap()), [2, 3, 4]);
}

#[test]
fn time_series_at_a_voxel() {
    let dir = tempfile::tempdir().unwrap();
    let s = Spec::new([24, 28, 26, 8], DType::I16, synth::diag([24, 28, 26], [6.0, 7.0, 6.5]));
    let v = open(&synth::write_phantom(&dir.path().join("bold.nii"), &s).unwrap());
    // inside the blob at the back, which pulses with t
    let c = v.canon.nearest(v.canon.from_world([0.0, -62.0, 8.0]).unwrap());
    let ts = v.series(c);
    assert_eq!(ts.len(), 8);
    for (t, x) in ts.iter().enumerate() {
        assert_eq!(*x, v.at(c, t));
    }
    let st = voxbox_core::vol::series_stats(&ts).unwrap();
    assert!(st.sd > 10.0, "the blob voxel varies over time: {st:?}");
    assert_eq!(v.tr_seconds(), Some(2.0), "pixdim[4] in seconds");
}

#[test]
fn series_stats_mean_sd_tsnr() {
    use voxbox_core::vol::series_stats;
    let s = series_stats(&[2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0]).unwrap();
    assert_eq!((s.mean, s.min, s.max, s.n), (5.0, 2.0, 9.0, 8));
    assert!((s.sd - (32.0f64 / 7.0).sqrt()).abs() < 1e-12, "sample SD (n − 1)");
    assert!((s.tsnr().unwrap() - 5.0 / s.sd).abs() < 1e-12);
    // flat: no tSNR; NaN and infinities are skipped; nothing finite: no stats
    assert_eq!(series_stats(&[3.0; 5]).unwrap().tsnr(), None);
    let s = series_stats(&[1.0, f32::NAN, 3.0, f32::INFINITY]).unwrap();
    assert_eq!((s.mean, s.n), (2.0, 2));
    assert_eq!(series_stats(&[f32::NAN]), None);
    assert_eq!(series_stats(&[]), None);
}

#[test]
fn plane_colours_draw_each_crosshair_line_in_the_colour_of_the_plane_it_shows() {
    use voxbox_core::render::Plane;
    use voxbox_core::render::cmap::{Colormap, PLANE_RGB, Window};
    use voxbox_core::render::gfx::{Look, Marks, paint_with};
    use voxbox_core::render::view::Region;
    // off: both lines in the colour map's crosshair colour
    assert_eq!(Colormap::Gray.cross_colors(Plane::Axial, false), [Colormap::Gray.crosshair(); 2]);
    // an axial pane: its vertical line is a sagittal slice (red), its horizontal one a coronal slice (green);
    // a sagittal pane: coronal (green) and axial (blue)
    let [red, green, blue] = PLANE_RGB;
    assert_eq!(Colormap::Gray.cross_colors(Plane::Axial, true), [red, green]);
    assert_eq!(Colormap::Gray.cross_colors(Plane::Coronal, true), [red, blue]);
    assert_eq!(Colormap::Gray.cross_colors(Plane::Sagittal, true), [green, blue]);

    let s = slice::Slice { w: 10, h: 10, sx: 1.0, sy: 1.0, px: vec![0.5; 100] };
    let whole = Region { x0: 0.0, x1: 10.0, y0: 0.0, y1: 10.0 };
    let look = Look { window: Window { lo: 0.0, hi: 1.0 }, cmap: Colormap::Gray, smooth: false };
    let marks = Marks {
        cursor: Some((2, 7)),
        cross_colors: Some(Colormap::Gray.cross_colors(Plane::Axial, true)),
        ..Marks::default()
    };
    let img = paint_with(&s, (100, 100), whole, look, marks, None, 10);
    assert_eq!(img.get_pixel(25, 5).0, red, "vertical line: the sagittal slice");
    assert_eq!(img.get_pixel(95, 75).0, green, "horizontal line: the coronal slice");
}
