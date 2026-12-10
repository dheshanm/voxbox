//! MRtrix `.mif` / `.mif.gz` / `.mih`: every layout, datatype and file arrangement of the same anatomy must give the
//! same canonical (RAS+) volume as NIfTI does, and a `dw_scheme` must come out as the same directions in the panes.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use voxbox_core::vol::orient::Affine;
use voxbox_core::vol::synth::{self, Spec};
use voxbox_core::vol::{DType, Source, Volume};

fn open(p: &Path) -> Volume {
    Volume::open(p, &Arc::new(AtomicU64::new(0))).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn try_open(p: &Path) -> Result<Volume, String> {
    Volume::open(p, &Arc::new(AtomicU64::new(0)))
}

/// Canonical grid (R, A, S), centred on the origin, as in `nrrd.rs`.
const CDIMS: [usize; 3] = [20, 24, 22];
const SP: f64 = 8.0;
const NT: usize = 2;

/// Voxel axis v runs along world axis `world[v]`, in direction `sign[v]`.
fn oriented(world: [usize; 3], sign: [f64; 3]) -> ([usize; 3], Affine) {
    let dims: [usize; 3] = std::array::from_fn(|v| CDIMS[world[v]]);
    let mut a = [[0.0; 4]; 3];
    for v in 0..3 {
        a[world[v]][v] = sign[v] * SP;
        a[world[v]][3] = -sign[v] * SP * (dims[v] as f64 - 1.0) / 2.0;
    }
    (dims, a)
}

#[derive(Clone, Copy, PartialEq)]
enum Ty {
    F32Le,
    F32Be,
    I16Le,
    I16Be,
    F64Le,
}

impl Ty {
    fn name(self) -> &'static str {
        match self {
            Ty::F32Le => "Float32LE",
            Ty::F32Be => "Float32BE",
            Ty::I16Le => "Int16LE",
            Ty::I16Be => "Int16BE",
            Ty::F64Le => "Float64LE",
        }
    }

    fn bytes(self, v: f64) -> Vec<u8> {
        match self {
            Ty::F32Le => (v as f32).to_le_bytes().to_vec(),
            Ty::F32Be => (v as f32).to_be_bytes().to_vec(),
            Ty::I16Le => (v.round() as i16).to_le_bytes().to_vec(),
            Ty::I16Be => (v.round() as i16).to_be_bytes().to_vec(),
            Ty::F64Le => v.to_le_bytes().to_vec(),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Files {
    /// Data after the header, in the `.mif` (`file: . N`).
    Attached,
    /// The same, gzipped as a whole (`.mif.gz`).
    Gzipped,
    /// A `.mih` and a `.dat` beside it, the data from byte 16.
    Detached,
    /// A `.mih` and two `.dat` files, each with half the data.
    Split,
}

struct Variant {
    name: &'static str,
    world: [usize; 3],
    sign: [f64; 3],
    /// Per axis (x, y, z, volume): its rank in memory and whether it is stored backwards.
    layout: [(usize, bool); 4],
    ty: Ty,
    files: Files,
    /// (offset, scale): stored = (value − offset) / scale.
    scaling: Option<(f64, f64)>,
}

const VARIANTS: &[Variant] = &[
    Variant {
        name: "plain",
        world: [0, 1, 2],
        sign: [1., 1., 1.],
        layout: [(0, false), (1, false), (2, false), (3, false)],
        ty: Ty::F32Le,
        files: Files::Attached,
        scaling: None,
    },
    Variant {
        // as MRtrix writes a DWI converted from DICOM
        name: "backwards_xy",
        world: [1, 2, 0],
        sign: [1., -1., 1.],
        layout: [(0, true), (1, true), (2, false), (3, false)],
        ty: Ty::I16Le,
        files: Files::Attached,
        scaling: None,
    },
    Variant {
        // the volumes fastest (as MRtrix writes spherical harmonics)
        name: "volumes_fastest",
        world: [2, 0, 1],
        sign: [1., 1., -1.],
        layout: [(1, false), (2, false), (3, false), (0, false)],
        ty: Ty::F32Be,
        files: Files::Gzipped,
        scaling: None,
    },
    Variant {
        name: "permuted_volumes_backwards",
        world: [0, 2, 1],
        sign: [-1., 1., 1.],
        layout: [(2, false), (0, true), (1, false), (3, true)],
        ty: Ty::I16Be,
        files: Files::Detached,
        scaling: Some((10.0, 0.5)),
    },
    Variant {
        name: "split",
        world: [0, 1, 2],
        sign: [1., 1., -1.],
        layout: [(0, false), (1, false), (2, true), (3, false)],
        ty: Ty::F64Le,
        files: Files::Split,
        scaling: None,
    },
];

fn gz(bytes: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    e.write_all(bytes).unwrap();
    e.finish().unwrap()
}

/// The values of a `dims` grid (x, y, z, t) in memory order for `layout`: element m holds voxel `voxel(m)`.
fn in_memory(dims: [usize; 4], layout: [(usize, bool); 4], value: impl Fn([usize; 4]) -> f64) -> Vec<f64> {
    let mut axes = [0usize, 1, 2, 3];
    axes.sort_by_key(|&a| layout[a].0);
    let n: usize = dims.iter().product();
    (0..n)
        .map(|m| {
            let mut rest = m;
            let mut idx = [0usize; 4];
            for &a in &axes {
                let s = rest % dims[a];
                rest /= dims[a];
                idx[a] = if layout[a].1 { dims[a] - 1 - s } else { s };
            }
            value(idx)
        })
        .collect()
}

/// The header lines (after `mrtrix image`, before the `file:` lines and `END`) for a 4D grid with affine `a`.
fn header_lines(dims: [usize; 4], a: &Affine, layout: [(usize, bool); 4], datatype: &str) -> String {
    let lay: Vec<String> = layout.iter().map(|(r, back)| format!("{}{r}", if *back { '-' } else { '+' })).collect();
    let mut h = format!(
        "dim: {},{},{},{}\nvox: {SP},{SP},{SP},nan\nlayout: {}\ndatatype: {datatype}\n",
        dims[0],
        dims[1],
        dims[2],
        dims[3],
        lay.join(",")
    );
    for row in a {
        h.push_str(&format!("transform: {}, {}, {}, {}\n", row[0] / SP, row[1] / SP, row[2] / SP, row[3]));
    }
    h.push_str("mrtrix_version: 3.0.4\ncomments: DOE^JANE\ncomments: DOB: 01/01/1970\n");
    h
}

/// The phantom as MRtrix, in the variant's storage. Returns the path to open.
fn write_variant(dir: &Path, v: &Variant) -> PathBuf {
    let (d, a) = oriented(v.world, v.sign);
    let dims = [d[0], d[1], d[2], NT];
    let value = |i: [usize; 4]| {
        let p =
            std::array::from_fn(|r| a[r][0] * i[0] as f64 + a[r][1] * i[1] as f64 + a[r][2] * i[2] as f64 + a[r][3]);
        synth::phantom(p, i[3])
    };
    let (off, scale) = v.scaling.unwrap_or((0.0, 1.0));
    let data: Vec<u8> =
        in_memory(dims, v.layout, value).into_iter().flat_map(|x| v.ty.bytes((x - off) / scale)).collect();
    let mut h = format!("mrtrix image\n{}", header_lines(dims, &a, v.layout, v.ty.name()));
    if let Some((o, s)) = v.scaling {
        h.push_str(&format!("scaling: {o},{s}\n"));
    }
    match v.files {
        Files::Attached | Files::Gzipped => {
            // `file: . N` with N past the header (MRtrix pads to a multiple of 4): leave a gap of padding
            let probe = format!("{h}file: . 00000\nEND\n");
            let offset = probe.len() + 7;
            h.push_str(&format!("file: . {offset:05}\nEND\n"));
            let mut bytes = h.into_bytes();
            bytes.resize(offset, 0);
            bytes.extend(&data);
            let (name, bytes) = match v.files {
                Files::Gzipped => (format!("{}.mif.gz", v.name), gz(&bytes)),
                _ => (format!("{}.mif", v.name), bytes),
            };
            let p = dir.join(name);
            std::fs::write(&p, bytes).unwrap();
            p
        }
        Files::Detached => {
            let mut dat = vec![0xEE; 16];
            dat.extend(&data);
            std::fs::write(dir.join(format!("{}.dat", v.name)), dat).unwrap();
            h.push_str(&format!("file: {}.dat 16\nEND\n", v.name));
            let p = dir.join(format!("{}.mih", v.name));
            std::fs::write(&p, h).unwrap();
            p
        }
        Files::Split => {
            let half = data.len() / 2;
            std::fs::write(dir.join(format!("{}_0.dat", v.name)), &data[..half]).unwrap();
            std::fs::write(dir.join(format!("{}_1.dat", v.name)), &data[half..]).unwrap();
            h.push_str(&format!("file: {0}_0.dat\nfile: {0}_1.dat 0\nEND\n", v.name));
            let p = dir.join(format!("{}.mih", v.name));
            std::fs::write(&p, h).unwrap();
            p
        }
    }
}

#[test]
fn every_mif_variant_canonicalises_to_the_same_volume_as_nifti() {
    let dir = tempfile::tempdir().unwrap();
    let (dims, a) = oriented([0, 1, 2], [1., 1., 1.]);
    let reference =
        synth::write_phantom(&dir.path().join("ref.nii"), &Spec::new([dims[0], dims[1], dims[2], NT], DType::F32, a))
            .unwrap();
    let reference = open(&reference);
    for v in VARIANTS {
        let p = write_variant(dir.path(), v);
        let vol = open(&p);
        assert_eq!(vol.hdr.source, Source::Mif, "{}", v.name);
        assert_eq!(vol.hdr.format_name(), "MRtrix", "{}", v.name);
        assert_eq!(vol.canon.dims, CDIMS, "{}", v.name);
        assert_eq!(vol.canon.spacing, [SP; 3], "{}", v.name);
        assert_eq!(vol.nt, NT, "{}", v.name);
        assert!(!vol.canon.oblique, "{}", v.name);
        // MRtrix copies a DICOM's patient details into `comments`: never shown
        let shown: String = vol.hdr.fields.iter().map(|(k, v)| format!("{k}: {v}\n")).collect();
        assert!(!shown.contains("DOE") && !shown.contains("1970"), "{}: {shown}", v.name);
        assert!(shown.contains("mrtrix_version: 3.0.4"), "{}: {shown}", v.name);
        let tol = if matches!(v.ty, Ty::I16Le | Ty::I16Be) { 0.5 * v.scaling.map_or(1.0, |s| s.1) + 0.5 } else { 1e-3 };
        for t in 0..NT {
            for k in 0..CDIMS[2] {
                for j in 0..CDIMS[1] {
                    for i in 0..CDIMS[0] {
                        let c = [i, j, k];
                        let (x, y) = (reference.at(c, t), vol.at(c, t));
                        assert!(((x - y).abs() as f64) <= tol, "{} at {c:?} t{t}: {x} vs {y}", v.name);
                        let w = vol.canon.world(c);
                        let e: [f64; 3] = std::array::from_fn(|r| (c[r] as f64 - (CDIMS[r] as f64 - 1.0) / 2.0) * SP);
                        for r in 0..3 {
                            assert!((w[r] - e[r]).abs() < 1e-9, "{} world of {c:?}: {w:?} vs {e:?}", v.name);
                        }
                    }
                }
            }
        }
    }
    // the files `vol::files` lists (the web viewer fetches them first)
    let files = voxbox_core::vol::files(&dir.path().join("permuted_volumes_backwards.mih"));
    assert_eq!(files.len(), 2, "{files:?}");
    assert!(files[1].ends_with("permuted_volumes_backwards.dat"), "{files:?}");
}

#[test]
fn a_bit_mask_unpacks_to_zeros_and_ones() {
    let dir = tempfile::tempdir().unwrap();
    let (d, a) = oriented([0, 1, 2], [1., 1., 1.]);
    let inside = |i: [usize; 4]| {
        let p: [f64; 3] = std::array::from_fn(|r| a[r][r] * i[r] as f64 + a[r][3]);
        p[0] * p[0] + p[1] * p[1] + p[2] * p[2] < 60.0 * 60.0
    };
    // bits in memory order (x stored backwards), most significant bit first
    let layout = [(0, true), (1, false), (2, false), (3, false)];
    let bits = in_memory([d[0], d[1], d[2], 1], layout, |i| if inside(i) { 1.0 } else { 0.0 });
    let mut packed = vec![0u8; bits.len().div_ceil(8)];
    for (m, b) in bits.iter().enumerate() {
        if *b > 0.0 {
            packed[m / 8] |= 0x80 >> (m % 8);
        }
    }
    let mut h = format!(
        "mrtrix image\ndim: {},{},{}\nvox: {SP},{SP},{SP}\nlayout: -0,+1,+2\ndatatype: Bit\n",
        d[0], d[1], d[2]
    );
    for row in &a {
        h.push_str(&format!("transform: {},{},{},{}\n", row[0] / SP, row[1] / SP, row[2] / SP, row[3]));
    }
    h.push_str("file: . 512\nEND\n");
    let mut bytes = h.into_bytes();
    bytes.resize(512, 0);
    bytes.extend(packed);
    let p = dir.path().join("mask.mif");
    std::fs::write(&p, bytes).unwrap();
    let v = open(&p);
    assert_eq!(v.dtype, DType::U8);
    for k in 0..d[2] {
        for j in 0..d[1] {
            for i in 0..d[0] {
                let want = if inside([i, j, k, 0]) { 1.0 } else { 0.0 };
                assert_eq!(v.at([i, j, k], 0), want, "at {:?}", [i, j, k]);
            }
        }
    }
}

#[test]
fn a_dw_scheme_gives_directions_in_the_panes_axes() {
    let dir = tempfile::tempdir().unwrap();
    // voxel axes along A, S, R, x stored backwards: the directions must come out in R, A, S all the same
    let (d, a) = oriented([1, 2, 0], [-1., 1., 1.]);
    let dims = [d[0], d[1], d[2], 3];
    let layout = [(0, true), (1, false), (2, false), (3, false)];
    let data: Vec<u8> = in_memory(dims, layout, |_| 1.0).into_iter().flat_map(|x| (x as f32).to_le_bytes()).collect();
    let mut h = format!("mrtrix image\n{}", header_lines(dims, &a, layout, "Float32LE"));
    h.push_str("dw_scheme: 0,0,0,0\ndw_scheme: 0.6,0.8,0,1000\ndw_scheme: 0,0.6,-0.8,2000\n");
    h.push_str("file: . 2048\nEND\n");
    let mut bytes = h.into_bytes();
    bytes.resize(2048, 0);
    bytes.extend(data);
    let p = dir.path().join("dwi.mif");
    std::fs::write(&p, bytes).unwrap();
    let v = open(&p);
    let g = v.gradients.as_ref().expect("gradients");
    assert!(g.errors.is_empty(), "{:?}", g.errors);
    assert_eq!(g.bvals, vec![0.0, 1000.0, 2000.0]);
    assert!(v.gradient_canon(0).is_none(), "b0");
    for (t, want) in [(1, [0.6, 0.8, 0.0]), (2, [0.0, 0.6, -0.8])] {
        let got = v.gradient_canon(t).unwrap();
        let dot: f64 = (0..3).map(|i| got[i] * want[i]).sum();
        assert!(dot.abs() > 0.999, "volume {t}: {got:?} vs {want:?}");
    }
    // the header panel counts the rows rather than listing them
    let dw = v.hdr.fields.iter().find(|(k, _)| k == "dw_scheme").unwrap();
    assert!(dw.1.starts_with("3 rows"), "{dw:?}");
}

#[test]
fn broken_headers_are_refused_with_a_reason() {
    let dir = tempfile::tempdir().unwrap();
    let cases = [
        ("no_end.mif", "mrtrix image\ndim: 2,2,2\ndatatype: UInt8\nfile: . 64\n", "END"),
        ("bad_type.mif", "mrtrix image\ndim: 2,2,2\ndatatype: Quaternion\nfile: . 128\nEND\n", "datatype"),
        ("bad_layout.mif", "mrtrix image\ndim: 2,2,2\nlayout: +0,+0,+1\ndatatype: UInt8\nfile: . 128\nEND\n", "layout"),
        ("short.mif", "mrtrix image\ndim: 8,8,8\ndatatype: UInt8\nfile: . 128\nEND\n", "ends early"),
        ("inside.mif", "mrtrix image\ndim: 2,2,2\ndatatype: UInt8\nfile: . 4\nEND\n", "inside the header"),
    ];
    for (name, text, why) in cases {
        let mut bytes = text.as_bytes().to_vec();
        bytes.resize(bytes.len().max(128) + 8, 0);
        let p = dir.path().join(name);
        std::fs::write(&p, bytes).unwrap();
        let e = try_open(&p).err().unwrap_or_else(|| panic!("{name} opened"));
        assert!(e.contains(why), "{name}: {e}");
    }
}
