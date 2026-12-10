//! DICOM series: classic slices, echoes, rescaling, Siemens mosaics and enhanced multi-frame files, stored as is,
//! deflated or RLE-compressed, written here with dicom-rs. Each image is the synthetic phantom sampled at its voxels' world positions, so a voxel's value
//! must be the phantom at the world position voxbox gives it: that checks the geometry and the values at once.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use dicom_core::value::{DataSetSequence, PixelFragmentSequence, Value};
use dicom_core::{DataElement, PrimitiveValue, Tag, VR};
use dicom_object::{FileMetaTableBuilder, InMemDicomObject};
use voxbox_core::vol::synth::phantom;
use voxbox_core::vol::{DType, Source, Volume};

const EXPLICIT_LE: &str = "1.2.840.10008.1.2.1";
const IMPLICIT_LE: &str = "1.2.840.10008.1.2";
const DEFLATED_LE: &str = "1.2.840.10008.1.2.1.99";
const RLE: &str = "1.2.840.10008.1.2.5";
const MR: &str = "1.2.840.10008.5.1.4.1.1.4";
const ENHANCED_MR: &str = "1.2.840.10008.5.1.4.1.1.4.1";

fn open(p: &Path) -> Volume {
    Volume::open(p, &Arc::new(AtomicU64::new(0))).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn try_open(p: &Path) -> Result<Volume, String> {
    Volume::open(p, &Arc::new(AtomicU64::new(0)))
}

fn s(obj: &mut InMemDicomObject, tag: (u16, u16), vr: VR, v: &str) {
    obj.put(DataElement::new(Tag(tag.0, tag.1), vr, PrimitiveValue::from(v)));
}

fn us(obj: &mut InMemDicomObject, tag: (u16, u16), v: u16) {
    obj.put(DataElement::new(Tag(tag.0, tag.1), VR::US, PrimitiveValue::from(v)));
}

fn seq(obj: &mut InMemDicomObject, tag: (u16, u16), items: Vec<InMemDicomObject>) {
    obj.put(DataElement::new(Tag(tag.0, tag.1), VR::SQ, DataSetSequence::from(items)));
}

fn ds(v: &[f64]) -> String {
    v.iter().map(|x| format!("{x}")).collect::<Vec<_>>().join("\\")
}

/// Geometry of a stack (LPS): row direction, column direction, the first slice's corner, spacing.
#[derive(Clone, Copy)]
struct Geom {
    rows: usize,
    cols: usize,
    row_dir: [f64; 3],
    col_dir: [f64; 3],
    normal: [f64; 3],
    origin: [f64; 3],
    /// Row spacing, column spacing, slice spacing.
    spacing: [f64; 3],
}

impl Geom {
    /// LPS position of pixel (i = column, j = row) of slice `k`.
    fn lps(&self, i: usize, j: usize, k: usize) -> [f64; 3] {
        let [sr, sc, ss] = self.spacing;
        std::array::from_fn(|a| {
            self.origin[a]
                + self.row_dir[a] * sc * i as f64
                + self.col_dir[a] * sr * j as f64
                + self.normal[a] * ss * k as f64
        })
    }

    fn corner(&self, k: usize) -> [f64; 3] {
        self.lps(0, 0, k)
    }

    /// The phantom's value at pixel (i, j) of slice k, volume t (RAS = LPS with x and y negated), as stored.
    fn value(&self, i: usize, j: usize, k: usize, t: usize) -> i16 {
        let p = self.lps(i, j, k);
        phantom([-p[0], -p[1], p[2]], t).round() as i16
    }
}

/// An oblique-free axial stack: 20 × 24 pixels at 8 mm, 22 slices, centred near the origin.
fn axial() -> Geom {
    Geom {
        rows: 24,
        cols: 20,
        row_dir: [1.0, 0.0, 0.0],
        col_dir: [0.0, 1.0, 0.0],
        normal: [0.0, 0.0, 1.0],
        origin: [-76.0, -92.0, -84.0],
        spacing: [8.0, 8.0, 8.0],
    }
}

/// A sagittal, slightly rotated stack (row along A, column down S, slices along L).
fn sagittal() -> Geom {
    let (c, s_) = (0.98f64, (1.0 - 0.98f64 * 0.98).sqrt());
    Geom {
        rows: 22,
        cols: 24,
        row_dir: [0.0, -c, -s_],
        col_dir: [0.0, -s_, c].map(|v: f64| -v),
        normal: [1.0, 0.0, 0.0],
        origin: [-80.0, 92.0, 84.0],
        spacing: [8.0, 8.0, 8.0],
    }
}

fn base(series: &str, g: &Geom, sop_class: &str) -> InMemDicomObject {
    let mut o = InMemDicomObject::new_empty();
    s(&mut o, (0x0008, 0x0016), VR::UI, sop_class);
    s(&mut o, (0x0008, 0x0060), VR::CS, "MR");
    s(&mut o, (0x0008, 0x0070), VR::LO, "VOXBOX");
    s(&mut o, (0x0008, 0x103E), VR::LO, "phantom");
    s(&mut o, (0x0010, 0x0010), VR::PN, "SECRET^PATIENT");
    s(&mut o, (0x0018, 0x0080), VR::DS, "2000");
    s(&mut o, (0x0020, 0x000E), VR::UI, series);
    s(&mut o, (0x0020, 0x0011), VR::IS, "7");
    us(&mut o, (0x0028, 0x0002), 1);
    s(&mut o, (0x0028, 0x0004), VR::CS, "MONOCHROME2");
    us(&mut o, (0x0028, 0x0010), g.rows as u16);
    us(&mut o, (0x0028, 0x0011), g.cols as u16);
    us(&mut o, (0x0028, 0x0100), 16);
    us(&mut o, (0x0028, 0x0101), 16);
    us(&mut o, (0x0028, 0x0102), 15);
    us(&mut o, (0x0028, 0x0103), 1);
    s(&mut o, (0x0028, 0x0030), VR::DS, &ds(&[g.spacing[0], g.spacing[1]]));
    s(&mut o, (0x0018, 0x0050), VR::DS, &format!("{}", g.spacing[2]));
    s(&mut o, (0x0020, 0x0037), VR::DS, &ds(&[g.row_dir, g.col_dir].concat()));
    o
}

fn pixels(o: &mut InMemDicomObject, v: &[i16]) {
    let bytes: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
    o.put(DataElement::new(Tag(0x7FE0, 0x0010), VR::OW, PrimitiveValue::from(bytes)));
}

/// RLE Lossless (PS3.5 annex G): a 64-byte header of segment offsets, then one PackBits segment per byte plane of the
/// 16-bit values, most significant first. Runs of one byte are replicated, the rest written as literals.
fn rle_frame(v: &[i16]) -> Vec<u8> {
    let planes = [v.iter().map(|x| (*x as u16 >> 8) as u8).collect::<Vec<_>>(), v.iter().map(|x| *x as u8).collect()];
    let segs: Vec<Vec<u8>> = planes
        .iter()
        .map(|plane| {
            let mut seg = Vec::new();
            for c in plane.chunks(128) {
                if c.len() > 1 && c.iter().all(|b| *b == c[0]) {
                    seg.extend([(257 - c.len()) as u8, c[0]]);
                } else {
                    seg.push((c.len() - 1) as u8);
                    seg.extend_from_slice(c);
                }
            }
            if seg.len() % 2 == 1 {
                seg.push(0x80); // a no-op, to keep the segment even
            }
            seg
        })
        .collect();
    let mut out = vec![0u8; 64];
    out[..4].copy_from_slice(&(segs.len() as u32).to_le_bytes());
    let mut offset = 64u32;
    for (i, seg) in segs.iter().enumerate() {
        out[4 + 4 * i..8 + 4 * i].copy_from_slice(&offset.to_le_bytes());
        offset += seg.len() as u32;
    }
    segs.into_iter().for_each(|s| out.extend(s));
    out
}

/// Encapsulated pixel data: one fragment per frame.
fn fragments(o: &mut InMemDicomObject, frames: Vec<Vec<u8>>) {
    let seq = PixelFragmentSequence::new(Vec::<u32>::new(), frames);
    o.put(DataElement::new(Tag(0x7FE0, 0x0010), VR::OB, Value::from(seq)));
}

/// Write `o` with a fresh SOP Instance UID (the meta group checks it is a UID: digits and dots).
fn write(o: InMemDicomObject, path: &Path, ts: &str, _what: &str) {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let uid = format!("1.2.826.0.1.3680043.10.{}", NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    let mut o = o;
    s(&mut o, (0x0008, 0x0018), VR::UI, &uid);
    let f = o.with_meta(FileMetaTableBuilder::new().transfer_syntax(ts)).unwrap();
    f.write_to_file(path).unwrap();
}

/// One classic file per slice and volume: `values(i, j, k, t)` stored (before rescaling).
#[allow(clippy::too_many_arguments)]
fn classic(
    dir: &Path,
    name: impl Fn(usize, usize) -> String,
    series: &str,
    g: &Geom,
    nt: usize,
    extra: impl Fn(&mut InMemDicomObject, usize, usize),
    values: impl Fn(usize, usize, usize, usize) -> i16,
    ts: &str,
) -> Vec<PathBuf> {
    let nz = 22;
    let mut out = Vec::new();
    for t in 0..nt {
        for k in 0..nz {
            let mut o = base(series, g, MR);
            s(&mut o, (0x0020, 0x0032), VR::DS, &ds(&g.corner(k)));
            // instance numbers run through the volumes, slices backwards (the sort must not trust them)
            s(&mut o, (0x0020, 0x0013), VR::IS, &format!("{}", t * nz + (nz - k)));
            extra(&mut o, k, t);
            let v: Vec<i16> =
                (0..g.rows).flat_map(|j| (0..g.cols).map(move |i| (i, j))).map(|(i, j)| values(i, j, k, t)).collect();
            if ts == RLE {
                fragments(&mut o, vec![rle_frame(&v)]);
            } else {
                pixels(&mut o, &v);
            }
            let p = dir.join(name(k, t));
            write(o, &p, ts, &format!("1.2.3.{series}.{t}.{k}"));
            out.push(p);
        }
    }
    out
}

/// Every voxel of volume `t` is the phantom at the world position voxbox gives it.
fn matches_phantom(v: &Volume, t: usize, what: &str) {
    let d = v.canon.dims;
    for k in 0..d[2] {
        for j in 0..d[1] {
            for i in 0..d[0] {
                let w = v.canon.world([i, j, k]);
                let want = phantom(w, t).round() as f32;
                let got = v.at([i, j, k], t);
                assert!((got - want).abs() <= 1.0, "{what} t{t} at {:?} (world {w:?}): {got} vs {want}", [i, j, k]);
            }
        }
    }
}

#[test]
fn a_classic_series_opens_from_any_of_its_files() {
    let dir = tempfile::tempdir().unwrap();
    for (name, g, ts) in [("axial", axial(), EXPLICIT_LE), ("sagittal", sagittal(), IMPLICIT_LE)] {
        let sub = dir.path().join(name);
        std::fs::create_dir(&sub).unwrap();
        // file names in no particular order, without extensions (as many scanners write them)
        let files = classic(
            &sub,
            |k, _| format!("{}", 1000 + (k * 7919) % 22),
            name,
            &g,
            1,
            |_, _, _| {},
            |i, j, k, t| g.value(i, j, k, t),
            ts,
        );
        for f in [&files[0], &files[11], &files[21]] {
            let v = open(f);
            assert_eq!(v.hdr.source, Source::Dicom);
            assert_eq!(v.hdr.format_name(), "DICOM");
            assert_eq!((v.nt, v.dtype), (1, DType::I16), "{name}");
            assert_eq!(v.canon.spacing, [8.0; 3], "{name}");
            matches_phantom(&v, 0, name);
        }
        let v = open(&files[0]);
        let field = |k: &str| v.hdr.fields.iter().find(|(n, _)| n == k).map(|(_, x)| x.clone());
        assert_eq!(field("SeriesDescription").as_deref(), Some("phantom"));
        assert_eq!(field("Files").as_deref(), Some("22 (one image per file)"));
        assert!(!v.hdr.fields.iter().any(|(_, x)| x.contains("SECRET")), "patient name shown: {:?}", v.hdr.fields);
        // the folder lists as one image, opened from its first file
        let listed = voxbox_core::files::expand(&sub.to_string_lossy()).unwrap();
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert_eq!(voxbox_core::vol::files(&files[3]).len(), 22);
    }
}

#[test]
fn echoes_and_time_points_become_volumes() {
    let dir = tempfile::tempdir().unwrap();
    let g = axial();
    // two echoes, the second written first; volume order follows the echo number
    let files = classic(
        dir.path(),
        |k, t| format!("IM_{}_{k:03}.dcm", 1 - t),
        "echo",
        &g,
        2,
        |o, _, t| s(o, (0x0018, 0x0086), VR::IS, &format!("{}", t + 1)),
        |i, j, k, t| g.value(i, j, k, t),
        EXPLICIT_LE,
    );
    let v = open(&files[5]);
    assert_eq!(v.nt, 2);
    matches_phantom(&v, 0, "echo 1");
    matches_phantom(&v, 1, "echo 2");
    assert!(v.hdr.fields.iter().any(|(k, x)| k == "Volumes" && x.contains("2 echoes")), "{:?}", v.hdr.fields);
    // an echo missing one slice doesn't stack
    std::fs::remove_file(&files[30]).unwrap();
    let e = try_open(&files[0]).err().unwrap();
    assert!(e.contains("43 images at 22 slice positions"), "{e}");
}

#[test]
fn a_rescale_that_differs_between_slices_gives_float_values() {
    let dir = tempfile::tempdir().unwrap();
    let g = axial();
    // slice k stores (value - k) / (k + 1): rescaled, every voxel is the phantom again
    let files = classic(
        dir.path(),
        |k, _| format!("{k}.dcm"),
        "scaled",
        &g,
        1,
        |o, k, _| {
            s(o, (0x0028, 0x1053), VR::DS, &format!("{}", k + 1));
            s(o, (0x0028, 0x1052), VR::DS, &format!("{k}"));
        },
        |i, j, k, t| ((g.value(i, j, k, t) as f64 - k as f64) / (k + 1) as f64).round() as i16,
        EXPLICIT_LE,
    );
    let v = open(&files[0]);
    assert_eq!(v.dtype, DType::F32);
    let d = v.canon.dims;
    for k in 0..d[2] {
        for j in 0..d[1] {
            for i in 0..d[0] {
                let want = phantom(v.canon.world([i, j, k]), 0).round() as f32;
                // rounding before rescaling loses up to half a step of slope k + 1
                assert!((v.at([i, j, k], 0) - want).abs() <= 0.5 * d[2] as f32 + 1.0);
            }
        }
    }
}

#[test]
fn a_siemens_mosaic_is_cut_into_its_slices() {
    let dir = tempfile::tempdir().unwrap();
    let g = Geom { rows: 20, cols: 20, origin: [-76.0, -76.0, -84.0], ..axial() };
    let (n, side, nt) = (22usize, 5usize, 3usize);
    let (mr, mc) = (g.rows * side, g.cols * side);
    // the stored position is the mosaic's corner: the first tile's, moved back by half the mosaic's extra size
    let [sr, sc, _] = g.spacing;
    let first = g.corner(0);
    let corner: [f64; 3] = std::array::from_fn(|a| {
        first[a] - g.row_dir[a] * sc * (mc - g.cols) as f64 / 2.0 - g.col_dir[a] * sr * (mr - g.rows) as f64 / 2.0
    });
    let mut files = Vec::new();
    for t in 0..nt {
        let mut o = base("mosaic", &Geom { rows: mr, cols: mc, ..g }, MR);
        s(&mut o, (0x0008, 0x0008), VR::CS, "ORIGINAL\\PRIMARY\\M\\ND\\MOSAIC");
        s(&mut o, (0x0020, 0x0032), VR::DS, &ds(&corner));
        s(&mut o, (0x0020, 0x0013), VR::IS, &format!("{}", t + 1));
        s(&mut o, (0x0018, 0x0088), VR::DS, "8");
        o.put(DataElement::new(Tag(0x0019, 0x100A), VR::US, PrimitiveValue::from(n as u16)));
        let mut v = vec![0i16; mr * mc];
        for k in 0..n {
            let (br, bc) = (k / side, k % side);
            for j in 0..g.rows {
                for i in 0..g.cols {
                    v[(br * g.rows + j) * mc + bc * g.cols + i] = g.value(i, j, k, t);
                }
            }
        }
        pixels(&mut o, &v);
        let p = dir.path().join(format!("MR.{t:04}.dcm"));
        write(o, &p, EXPLICIT_LE, &format!("1.2.3.m.{t}"));
        files.push(p);
    }
    let v = open(&files[1]);
    assert_eq!((v.canon.dims, v.nt), ([20, 20, 22], nt));
    for t in 0..nt {
        matches_phantom(&v, t, "mosaic");
    }
    assert!(v.hdr.fields.iter().any(|(k, x)| k == "Files" && x.contains("mosaic, 22 slices")), "{:?}", v.hdr.fields);
}

/// One enhanced file: frames for 2 volumes × 22 slices in a scrambled order, with per-frame position and
/// diffusion encoding, and the orientation and spacing shared.
#[test]
fn an_enhanced_file_holds_a_whole_series() {
    let dir = tempfile::tempdir().unwrap();
    let g = sagittal();
    let nz = 22;
    let mut o = base("enhanced", &g, ENHANCED_MR);
    let mut shared = InMemDicomObject::new_empty();
    let mut orient = InMemDicomObject::new_empty();
    s(&mut orient, (0x0020, 0x0037), VR::DS, &ds(&[g.row_dir, g.col_dir].concat()));
    seq(&mut shared, (0x0020, 0x9116), vec![orient]);
    let mut measures = InMemDicomObject::new_empty();
    s(&mut measures, (0x0028, 0x0030), VR::DS, &ds(&[g.spacing[0], g.spacing[1]]));
    seq(&mut shared, (0x0028, 0x9110), vec![measures]);
    seq(&mut o, (0x5200, 0x9229), vec![shared]);
    // volume 0: b = 0; volume 1: b = 1000 along the patient's left (+x in LPS)
    let order: Vec<(usize, usize)> = (0..2 * nz).map(|f| ((f * 17) % (2 * nz) / nz, (f * 17) % nz)).collect();
    let mut per_frame = Vec::new();
    let mut px = Vec::new();
    for &(t, k) in &order {
        let mut item = InMemDicomObject::new_empty();
        let mut pos = InMemDicomObject::new_empty();
        s(&mut pos, (0x0020, 0x0032), VR::DS, &ds(&g.corner(k)));
        seq(&mut item, (0x0020, 0x9113), vec![pos]);
        let mut content = InMemDicomObject::new_empty();
        content.put(DataElement::new(Tag(0x0020, 0x9128), VR::UL, PrimitiveValue::from(t as u32 + 1)));
        seq(&mut item, (0x0020, 0x9111), vec![content]);
        let mut diff = InMemDicomObject::new_empty();
        diff.put(DataElement::new(
            Tag(0x0018, 0x9087),
            VR::FD,
            PrimitiveValue::from(if t == 0 { 0.0 } else { 1000.0 }),
        ));
        if t == 1 {
            let mut dirn = InMemDicomObject::new_empty();
            dirn.put(DataElement::new(
                Tag(0x0018, 0x9089),
                VR::FD,
                PrimitiveValue::F64(dicom_core::smallvec::SmallVec::from_slice(&[1.0, 0.0, 0.0])),
            ));
            seq(&mut diff, (0x0018, 0x9076), vec![dirn]);
        }
        seq(&mut item, (0x0018, 0x9117), vec![diff]);
        per_frame.push(item);
        px.extend((0..g.rows).flat_map(|j| (0..g.cols).map(move |i| (i, j))).map(|(i, j)| g.value(i, j, k, t)));
    }
    seq(&mut o, (0x5200, 0x9230), per_frame);
    s(&mut o, (0x0028, 0x0008), VR::IS, &format!("{}", 2 * nz));
    pixels(&mut o, &px);
    let p = dir.path().join("enhanced.dcm");
    write(o, &p, EXPLICIT_LE, "1.2.3.e");
    let v = open(&p);
    assert_eq!((v.canon.dims[2] * v.canon.dims[1] * v.canon.dims[0], v.nt), (24 * 22 * 22, 2));
    matches_phantom(&v, 0, "enhanced");
    matches_phantom(&v, 1, "enhanced");
    let gr = v.gradients.as_ref().expect("gradients");
    assert_eq!(gr.shells, vec![(0, 1), (1000, 1)]);
    // +L is −R in the displayed axes
    let d = v.gradient_canon(1).unwrap();
    assert!((d[0] + 1.0).abs() < 1e-6 && d[1].abs() < 1e-6 && d[2].abs() < 1e-6, "{d:?}");
    assert!(v.hdr.fields.iter().any(|(k, x)| k == "Files" && x.contains("enhanced")), "{:?}", v.hdr.fields);
}

#[test]
fn several_series_in_one_folder_and_what_isnt_dicom() {
    let dir = tempfile::tempdir().unwrap();
    let g = axial();
    let a = classic(
        dir.path(),
        |k, _| format!("a{k:02}"),
        "11",
        &g,
        1,
        |_, _, _| {},
        |i, j, k, t| g.value(i, j, k, t),
        EXPLICIT_LE,
    );
    let b = classic(
        dir.path(),
        |k, _| format!("b{k:02}"),
        "22",
        &g,
        1,
        |o, _, _| s(o, (0x0020, 0x0011), VR::IS, "3"),
        |i, j, k, t| g.value(i, j, k, t) / 2,
        EXPLICIT_LE,
    );
    std::fs::write(dir.path().join("README"), "not an image").unwrap();
    std::fs::write(dir.path().join("notes.txt"), "not an image").unwrap();
    // each opens as itself, though they share the folder
    let (va, vb) = (open(&a[4]), open(&b[4]));
    assert_eq!(va.canon.dims, vb.canon.dims);
    assert!((va.at([10, 12, 11], 0) / 2.0 - vb.at([10, 12, 11], 0)).abs() <= 1.0);
    // listed once each, series 3 (b) before series 7 (a)
    let listed = voxbox_core::files::expand(&dir.path().to_string_lossy()).unwrap();
    assert_eq!(listed.len(), 2, "{listed:?}");
    assert!(listed[0].file_name().unwrap().to_string_lossy().starts_with('b'), "{listed:?}");
    assert!(!voxbox_core::vol::dicom::is_dicom(&dir.path().join("README")));
}

/// Every voxel of `a`, all volumes, is the same as `b`'s.
fn same_voxels(a: &Volume, b: &Volume, what: &str) {
    assert_eq!((a.canon.dims, a.nt), (b.canon.dims, b.nt), "{what}");
    let d = a.canon.dims;
    for t in 0..a.nt {
        for k in 0..d[2] {
            for j in 0..d[1] {
                for i in 0..d[0] {
                    assert_eq!(a.at([i, j, k], t), b.at([i, j, k], t), "{what} at {:?} t{t}", [i, j, k]);
                }
            }
        }
    }
}

#[test]
fn rle_compressed_and_deflated_series_read_as_the_stored_one() {
    let dir = tempfile::tempdir().unwrap();
    let g = axial();
    // negative values too, so a sign is carried through the byte planes
    let values = |i, j, k, t| g.value(i, j, k, t) - 300;
    let series = |name: &str, ts| {
        let sub = dir.path().join(name);
        std::fs::create_dir(&sub).unwrap();
        classic(&sub, |k, t| format!("{t}_{k:02}.dcm"), name, &g, 2, |_, _, _| {}, values, ts)
    };
    let native = open(&series("native", EXPLICIT_LE)[0]);
    for (name, ts) in [("rle", RLE), ("deflated", DEFLATED_LE)] {
        let v = open(&series(name, ts)[5]);
        assert_eq!(v.nt, 2, "{name}");
        same_voxels(&v, &native, name);
        assert!(!v.hdr.fields.iter().any(|(k, _)| k == "Lossy"), "{name}: lossless");
        let syntax = v.hdr.fields.iter().find(|(k, _)| k == "TransferSyntax").unwrap();
        assert!(syntax.1.contains(ts), "{name}: {syntax:?}");
    }
}

#[test]
fn decoded_signed_values_below_bits_allocated_get_their_sign() {
    // a decoder of JPEG gives 12 stored bits of a signed value as their unsigned pattern: -5 as 0xFFB
    let dir = tempfile::tempdir().unwrap();
    let g = axial();
    let values = |i, j, k, t| (g.value(i, j, k, t) - 300).clamp(-2048, 2047);
    let stored = dir.path().join("stored");
    let coded = dir.path().join("coded");
    std::fs::create_dir(&stored).unwrap();
    std::fs::create_dir(&coded).unwrap();
    let twelve = |o: &mut InMemDicomObject, _: usize, _: usize| {
        us(o, (0x0028, 0x0101), 12);
        us(o, (0x0028, 0x0102), 11);
    };
    let a = classic(&stored, |k, _| format!("{k:02}.dcm"), "s", &g, 1, twelve, values, EXPLICIT_LE);
    let b = classic(
        &coded,
        |k, _| format!("{k:02}.dcm"),
        "c",
        &g,
        1,
        twelve,
        |i, j, k, t| values(i, j, k, t) & 0x0FFF,
        RLE,
    );
    let (a, b) = (open(&a[0]), open(&b[0]));
    assert!((0..20).any(|i| a.at([i, 0, 0], 0) < 0.0), "the test needs negative values");
    same_voxels(&b, &a, "12-bit signed RLE");
}

#[test]
fn a_lossy_file_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let g = axial();
    let lossy = |o: &mut InMemDicomObject, _: usize, _: usize| s(o, (0x0028, 0x2110), VR::CS, "01");
    let f = classic(dir.path(), |k, _| format!("{k:02}.dcm"), "l", &g, 1, lossy, |i, j, k, t| g.value(i, j, k, t), RLE);
    let v = open(&f[0]);
    assert!(v.hdr.fields.iter().any(|(k, _)| k == "Lossy"), "{:?}", v.hdr.fields);
}

#[test]
fn frames_without_their_own_geometry_become_volumes() {
    // a multi-frame file without functional groups (a cine): three frames at one position
    let dir = tempfile::tempdir().unwrap();
    let g = axial();
    let mut o = base("cine", &g, MR);
    s(&mut o, (0x0020, 0x0032), VR::DS, &ds(&g.corner(3)));
    s(&mut o, (0x0028, 0x0008), VR::IS, "3");
    let frame = |t: usize| -> Vec<i16> {
        (0..g.rows).flat_map(|j| (0..g.cols).map(move |i| (i, j))).map(|(i, j)| g.value(i, j, 3, t)).collect()
    };
    let frames: Vec<i16> = (0..3).flat_map(frame).collect();
    pixels(&mut o, &frames);
    let p = dir.path().join("cine.dcm");
    write(o, &p, EXPLICIT_LE, "");
    let v = open(&p);
    assert_eq!((v.nt, v.canon.dims[2]), (3, 1));
    // the same frames, RLE-compressed (one fragment each)
    let mut o = base("cine2", &g, MR);
    s(&mut o, (0x0020, 0x0032), VR::DS, &ds(&g.corner(3)));
    s(&mut o, (0x0028, 0x0008), VR::IS, "3");
    fragments(&mut o, (0..3).map(|t| rle_frame(&frame(t))).collect());
    let q = dir.path().join("sub");
    std::fs::create_dir(&q).unwrap();
    let q = q.join("cine.dcm");
    write(o, &q, RLE, "");
    same_voxels(&open(&q), &v, "RLE cine");
}

#[test]
fn undecodable_syntaxes_and_dicomdirs_are_refused_with_a_reason() {
    let dir = tempfile::tempdir().unwrap();
    let g = axial();
    let refused = |name: &str, ts: &str, extra: &dyn Fn(&mut InMemDicomObject)| -> String {
        let mut o = base(name, &g, MR);
        s(&mut o, (0x0020, 0x0032), VR::DS, &ds(&g.corner(0)));
        extra(&mut o);
        fragments(&mut o, vec![vec![0xFF, 0xD8, 0xFF, 0xD9]]);
        let sub = dir.path().join(name);
        std::fs::create_dir(&sub).unwrap();
        let p = sub.join(format!("{name}.dcm"));
        write(o, &p, ts, "");
        try_open(&p).err().unwrap()
    };
    let e = refused("jpegls", "1.2.840.10008.1.2.4.80", &|_| {});
    assert!(e.contains("compressed DICOM (JPEG-LS) is not supported") && e.contains("C++"), "{e}");
    let e = refused("jpeg12", "1.2.840.10008.1.2.4.51", &|o| us(o, (0x0028, 0x0101), 12));
    assert!(e.contains("12-bit JPEG Extended"), "{e}");

    let mut d = InMemDicomObject::new_empty();
    s(&mut d, (0x0008, 0x0016), VR::UI, "1.2.840.10008.1.3.10");
    let p = dir.path().join("DICOMDIR.dcm");
    write(d, &p, EXPLICIT_LE, "1.2.3.d");
    let e = try_open(&p).err().unwrap();
    assert!(e.contains("DICOMDIR"), "{e}");
}

/// A flat folder of three series (one without file extensions) and a file that isn't DICOM.
fn three_series(dir: &Path) -> [Vec<PathBuf>; 3] {
    let g = axial();
    let desc = |d: &'static str, n: &'static str| {
        move |o: &mut InMemDicomObject, _: usize, _: usize| {
            s(o, (0x0008, 0x103E), VR::LO, d);
            s(o, (0x0020, 0x0011), VR::IS, n);
        }
    };
    let a = classic(
        dir,
        |k, _| format!("A_{k:02}.dcm"),
        "1.2.3.7",
        &g,
        1,
        desc("T1 sagittal", "7"),
        |i, j, k, t| g.value(i, j, k, t),
        EXPLICIT_LE,
    );
    let b = classic(
        dir,
        |k, _| format!("B_{k:02}.dcm"),
        "1.2.3.3",
        &g,
        1,
        desc("T2 axial", "3"),
        |i, j, k, t| g.value(i, j, k, t),
        EXPLICIT_LE,
    );
    let c = classic(
        dir,
        |k, _| format!("{}", 9000 + k),
        "1.2.3.12",
        &g,
        1,
        desc("rest bold", "12"),
        |i, j, k, t| g.value(i, j, k, t),
        EXPLICIT_LE,
    );
    std::fs::write(dir.join("notes.txt"), "not an image").unwrap();
    [a, b, c]
}

#[test]
fn a_folders_series_are_found_and_remembered() {
    use voxbox_core::vol::dicom::series_in;
    let dir = tempfile::tempdir().unwrap();
    let [a, b, c] = three_series(dir.path());
    let files: Vec<PathBuf> = std::fs::read_dir(dir.path()).unwrap().flatten().map(|e| e.path()).collect();
    let groups = series_in(dir.path(), &files);
    let summary: Vec<(i64, &str, usize)> =
        groups.iter().map(|g| (g.number, g.description.as_str(), g.files.len())).collect();
    assert_eq!(summary, [(3, "T2 axial", 22), (7, "T1 sagittal", 22), (12, "rest bold", 22)]);
    assert_eq!(groups[0].files[0], *b.iter().min().unwrap());
    assert_eq!(groups[1].files.iter().collect::<std::collections::HashSet<_>>(), a.iter().collect());
    assert_eq!(groups[2].files.len(), c.len());
    assert_eq!(groups[1].label(), "#7 T1 sagittal · 22 files");
    // asked again: the same (remembered); a series added to the folder is found
    assert_eq!(series_in(dir.path(), &files), groups);
    let g = axial();
    let d = classic(
        dir.path(),
        |k, _| format!("D_{k:02}.dcm"),
        "1.2.3.1",
        &g,
        1,
        |o, _, _| s(o, (0x0020, 0x0011), VR::IS, "1"),
        |i, j, k, t| g.value(i, j, k, t),
        EXPLICIT_LE,
    );
    let files: Vec<PathBuf> = std::fs::read_dir(dir.path()).unwrap().flatten().map(|e| e.path()).collect();
    let again = series_in(dir.path(), &files);
    assert_eq!(again.len(), 4);
    assert_eq!(again[0].files.len(), d.len());
}

/// The browser lists a row per series (not the first file of the folder only): each opens its own series, and a
/// typed filter finds a series by its description.
#[test]
fn the_browser_lists_a_row_per_series() {
    use voxbox_core::app::{App, Purpose, Row};
    use voxbox_core::input::{KeyCode, KeyEvent};
    let dir = tempfile::tempdir().unwrap();
    let root = voxbox_core::app::absolute(&dir.path().join("scans"));
    std::fs::create_dir(&root).unwrap();
    let [_, b, _] = three_series(&root);
    std::fs::write(root.join("t1.nii"), "").unwrap();

    let mut a = App::new(String::new(), voxbox_core::render::cmap::ColorMode::TrueColor, 2.0);
    a.set_files(Vec::new());
    a.open_picker(Purpose::Open);
    let list = |a: &mut App| {
        let (d, id) = a.req.listing.take().expect("a listing was asked for");
        let (tx, rx) = crossbeam_channel::unbounded();
        voxbox_core::load::start_listing(d, id, tx);
        a.on_msg(rx.recv().unwrap());
    };
    list(&mut a);
    for c in format!("{}/", root.display()).chars() {
        a.handle_key(KeyEvent::from(KeyCode::Char(c)));
    }
    a.handle_key(KeyEvent::from(KeyCode::Enter));
    list(&mut a);
    let labels = |a: &App| -> Vec<String> {
        let p = a.files.picker.as_ref().unwrap();
        let entries = p.browse.entries.as_deref().unwrap_or_default();
        a.browse_rows()
            .iter()
            .map(|r| match r {
                Row::Series(k) => a.browse_series().unwrap()[*k].label(),
                Row::Entry(i) => entries[*i].name.clone(),
                Row::Parent => "../".into(),
                _ => "?".into(),
            })
            .collect()
    };
    assert_eq!(
        labels(&a),
        ["../", "#3 T2 axial · 22 files", "#7 T1 sagittal · 22 files", "#12 rest bold · 22 files", "t1.nii"]
    );
    // a description finds its series
    for c in "bold".chars() {
        a.handle_key(KeyEvent::from(KeyCode::Char(c)));
    }
    assert_eq!(labels(&a), ["#12 rest bold · 22 files"]);
    for _ in 0..4 {
        a.handle_key(KeyEvent::from(KeyCode::Backspace));
    }
    // Enter on series 3 opens it (by its first file)
    let i = labels(&a).iter().position(|l| l.starts_with("#3 ")).unwrap();
    a.files.picker.as_mut().unwrap().sel = i;
    a.handle_key(KeyEvent::from(KeyCode::Enter));
    assert!(a.files.picker.is_none());
    assert_eq!(a.files.list, [b.iter().min().unwrap().clone()]);
    // and the series' files are known: opening reads them, not the folder
    assert_eq!(voxbox_core::vol::files(&a.files.list[0]).len(), 22);
    let v = open(&a.files.list[0]);
    assert!(v.hdr.fields.iter().any(|(k, x)| k == "SeriesDescription" && x == "T2 axial"));
}

/// The browser's series come from the server's listing (the page can't read the files): as JSON.
#[test]
fn series_from_a_server_listing() {
    use voxbox_core::vol::dicom::{dir_series, known_series, set_dir_series_json};
    let dir = Path::new("/srv/scans-from-json");
    set_dir_series_json(
        dir,
        r#"[{"number":2,"description":"AAHScout","files":["s.2.1.dcm"]},
        {"number":null,"description":"","files":["x.1","x.2"]},{"number":5,"files":[]},"junk"]"#,
    );
    let g = dir_series(dir).unwrap();
    assert_eq!(g.len(), 2, "the empty and malformed ones are left out");
    assert_eq!(g[0].label(), "#2 AAHScout · 1 file");
    assert_eq!(g[1].label(), "#? (no description) · 2 files");
    assert_eq!(known_series(&dir.join("x.1")).unwrap(), [dir.join("x.1"), dir.join("x.2")]);
    set_dir_series_json(Path::new("/srv/other"), "not json");
    assert!(dir_series(Path::new("/srv/other")).is_none());
}
