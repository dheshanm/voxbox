//! NRRD / NHDR: every storage variant of the same anatomy must give the same canonical (RAS+) volume as NIfTI does,
//! and a DWI's `DWMRI_*` table must come out as the same gradients.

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

/// Canonical grid (R, A, S), centred on the origin, as in `vol.rs`.
const CDIMS: [usize; 3] = [20, 24, 22];
const SP: f64 = 8.0;
const NT: usize = 2;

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
enum Enc {
    Raw,
    Gzip,
    Ascii,
}

struct Variant {
    name: &'static str,
    world: [usize; 3],
    sign: [f64; 3],
    /// NRRD `space`, and whether directions/origin are written in it (LPS: x and y negated).
    space: &'static str,
    enc: Enc,
    big_endian: bool,
    /// Data in a file of its own (`.nhdr`).
    detached: bool,
    /// The volume axis first (`kinds: list space space space`, as Slicer writes).
    list_first: bool,
    float: bool,
}

const VARIANTS: &[Variant] = &[
    Variant {
        name: "ras_raw",
        world: [0, 1, 2],
        sign: [1., 1., 1.],
        space: "right-anterior-superior",
        enc: Enc::Raw,
        big_endian: false,
        detached: false,
        list_first: false,
        float: false,
    },
    Variant {
        name: "lps_gzip",
        world: [0, 1, 2],
        sign: [-1., -1., 1.],
        space: "left-posterior-superior",
        enc: Enc::Gzip,
        big_endian: false,
        detached: false,
        list_first: false,
        float: true,
    },
    Variant {
        name: "las_be_detached",
        world: [1, 2, 0],
        sign: [1., -1., 1.],
        space: "LAS",
        enc: Enc::Gzip,
        big_endian: true,
        detached: true,
        list_first: false,
        float: false,
    },
    Variant {
        name: "lps_list_first",
        world: [2, 0, 1],
        sign: [1., 1., -1.],
        space: "left-posterior-superior",
        enc: Enc::Gzip,
        big_endian: false,
        detached: false,
        list_first: true,
        float: true,
    },
    Variant {
        name: "ras_ascii_detached",
        world: [0, 1, 2],
        sign: [1., 1., -1.],
        space: "RAS",
        enc: Enc::Ascii,
        big_endian: false,
        detached: true,
        list_first: true,
        float: false,
    },
];

fn vec3(v: [f64; 3]) -> String {
    format!("({},{},{})", v[0], v[1], v[2])
}

fn gz(bytes: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    e.write_all(bytes).unwrap();
    e.finish().unwrap()
}

/// The phantom as NRRD, in the variant's storage. Returns the path to open.
fn write_variant(dir: &Path, v: &Variant) -> PathBuf {
    let (dims, a) = oriented(v.world, v.sign);
    let lps = v.space.starts_with("left-posterior") || v.space == "LPS";
    let las = v.space.starts_with("left-anterior") || v.space == "LAS";
    let to_space = |mut x: [f64; 3]| {
        if lps || las {
            x[0] = -x[0];
        }
        if lps {
            x[1] = -x[1];
        }
        x
    };
    let dirs: Vec<String> = (0..3).map(|c| vec3(to_space([a[0][c], a[1][c], a[2][c]]))).collect();
    let origin = vec3(to_space([a[0][3], a[1][3], a[2][3]]));

    // values, in file order: x fastest, or the volume axis fastest when it comes first
    let value = |x: usize, y: usize, z: usize, t: usize| {
        let p = std::array::from_fn(|r| a[r][0] * x as f64 + a[r][1] * y as f64 + a[r][2] * z as f64 + a[r][3]);
        synth::phantom(p, t)
    };
    let mut vals = Vec::new();
    if v.list_first {
        for z in 0..dims[2] {
            for y in 0..dims[1] {
                for x in 0..dims[0] {
                    for t in 0..NT {
                        vals.push(value(x, y, z, t));
                    }
                }
            }
        }
    } else {
        for t in 0..NT {
            for z in 0..dims[2] {
                for y in 0..dims[1] {
                    for x in 0..dims[0] {
                        vals.push(value(x, y, z, t));
                    }
                }
            }
        }
    }
    let data: Vec<u8> = match v.enc {
        Enc::Ascii => vals.iter().map(|x| format!("{}\n", x.round() as i16)).collect::<String>().into_bytes(),
        _ => {
            let mut b = Vec::new();
            for x in &vals {
                match (v.float, v.big_endian) {
                    (true, false) => b.extend((*x as f32).to_le_bytes()),
                    (true, true) => b.extend((*x as f32).to_be_bytes()),
                    (false, false) => b.extend((x.round() as i16).to_le_bytes()),
                    (false, true) => b.extend((x.round() as i16).to_be_bytes()),
                }
            }
            if v.enc == Enc::Gzip { gz(&b) } else { b }
        }
    };

    let (sizes, kinds, directions) = if v.list_first {
        (
            format!("{NT} {} {} {}", dims[0], dims[1], dims[2]),
            "list space space space",
            format!("none {} {} {}", dirs[0], dirs[1], dirs[2]),
        )
    } else {
        (
            format!("{} {} {} {NT}", dims[0], dims[1], dims[2]),
            "space space space list",
            format!("{} {} {} none", dirs[0], dirs[1], dirs[2]),
        )
    };
    let enc = match v.enc {
        Enc::Raw => "raw",
        Enc::Gzip => "gzip",
        Enc::Ascii => "ascii",
    };
    let mut h = format!(
        "NRRD0004\n# a comment\ntype: {}\ndimension: 4\nspace: {}\nsizes: {sizes}\nspace directions: {directions}\n\
         kinds: {kinds}\nendian: {}\nencoding: {enc}\nspace origin: {origin}\ncontent: phantom {}\n",
        if v.float { "float" } else { "short" },
        v.space,
        if v.big_endian { "big" } else { "little" },
        v.name,
    );
    if v.detached {
        let data_name = format!("{}.data", v.name);
        h.push_str(&format!("data file: ./{data_name}\n"));
        std::fs::write(dir.join(&data_name), &data).unwrap();
        let p = dir.join(format!("{}.nhdr", v.name));
        std::fs::write(&p, h).unwrap();
        p
    } else {
        h.push('\n');
        let mut bytes = h.into_bytes();
        bytes.extend(data);
        let p = dir.join(format!("{}.nrrd", v.name));
        std::fs::write(&p, bytes).unwrap();
        p
    }
}

#[test]
fn every_nrrd_variant_canonicalises_to_the_same_volume_as_nifti() {
    let dir = tempfile::tempdir().unwrap();
    let (dims, a) = oriented([0, 1, 2], [1., 1., 1.]);
    let reference =
        synth::write_phantom(&dir.path().join("ref.nii"), &Spec::new([dims[0], dims[1], dims[2], NT], DType::F32, a))
            .unwrap();
    let reference = open(&reference);
    for v in VARIANTS {
        let p = write_variant(dir.path(), v);
        let vol = open(&p);
        assert_eq!(vol.hdr.source, Source::Nrrd, "{}", v.name);
        assert_eq!(vol.hdr.format_name(), "NRRD", "{}", v.name);
        assert_eq!(vol.hdr.descrip, format!("phantom {}", v.name));
        assert_eq!(vol.canon.dims, CDIMS, "{}", v.name);
        assert_eq!(vol.canon.spacing, [SP; 3], "{}", v.name);
        assert_eq!(vol.nt, NT, "{}", v.name);
        assert!(!vol.canon.oblique, "{}", v.name);
        for t in 0..NT {
            for k in 0..CDIMS[2] {
                for j in 0..CDIMS[1] {
                    for i in 0..CDIMS[0] {
                        let c = [i, j, k];
                        let (x, y) = (reference.at(c, t), vol.at(c, t));
                        assert!((x - y).abs() <= 0.5, "{} at {c:?} t{t}: {x} vs {y}", v.name);
                        let w = vol.canon.world(c);
                        let e: [f64; 3] = std::array::from_fn(|r| (c[r] as f64 - (CDIMS[r] as f64 - 1.0) / 2.0) * SP);
                        for r in 0..3 {
                            assert!((w[r] - e[r]).abs() < 1e-9, "{} world of {c:?}: {w:?} vs {e:?}", v.name);
                        }
                    }
                }
            }
        }
        assert!(voxbox_core::files::is_image(&p), "{}", v.name);
        assert_eq!(voxbox_core::vol::sidecar::stem(&p).as_deref(), Some(v.name));
    }
}

/// A `.nhdr` over a `.nii.gz` (pnlpipe's): `byteskip: -1` with gzip takes the last bytes of the decompressed file,
/// skipping the NIfTI header. And `resolve` names the data file, so it is fetched and counted for progress.
#[test]
fn nhdr_over_a_gzipped_nifti_skips_its_header() {
    let dir = tempfile::tempdir().unwrap();
    let (dims, a) = oriented([0, 1, 2], [-1., 1., 1.]);
    let mut s = Spec::new([dims[0], dims[1], dims[2], 1], DType::I16, a);
    s.gzip = true;
    let nii = synth::write_phantom(&dir.path().join("t1.nii.gz"), &s).unwrap();
    let h = format!(
        "NRRD0005\ntype: short\ndimension: 3\nspace: right-anterior-superior\nsizes: {} {} {}\nbyteskip: -1\n\
         endian: little\nencoding: gzip\nspace origin: ({},{},{})\ndata file: t1.nii.gz\n\
         space directions: ({},0,0) (0,{},0) (0,0,{})\nkinds: space space space\n",
        dims[0], dims[1], dims[2], a[0][3], a[1][3], a[2][3], a[0][0], a[1][1], a[2][2]
    );
    let nhdr = dir.path().join("t1.nhdr");
    std::fs::write(&nhdr, h).unwrap();
    let (n, w) = (open(&nii), open(&nhdr));
    assert_eq!(n.canon.affine, w.canon.affine);
    assert_eq!(n.canon.dims, w.canon.dims);
    for k in 0..CDIMS[2] {
        for j in 0..CDIMS[1] {
            for i in 0..CDIMS[0] {
                assert_eq!(n.at([i, j, k], 0), w.at([i, j, k], 0), "at {i} {j} {k}");
            }
        }
    }
    let (hdr, data) = voxbox_core::vol::nifti::resolve(&nhdr).unwrap();
    assert_eq!((hdr, data), (nhdr.clone(), Some(dir.path().join("t1.nii.gz"))));
    assert_eq!(
        voxbox_core::vol::nifti::disk_size(&nhdr),
        std::fs::metadata(&nhdr).unwrap().len() + std::fs::metadata(&nii).unwrap().len()
    );
}

/// `DWMRI_*` pairs: b = b-value × |g|², NEX repeats a gradient, and a direction given in the measurement frame comes
/// out pointing the same way in the displayed axes.
#[test]
fn dwmri_gradients_from_the_header() {
    let dir = tempfile::tempdir().unwrap();
    // LPS space, voxel x along +L (so displayed flipped), y along +P, z along +S; measurement frame = space
    let h = "NRRD0005\ntype: short\ndimension: 4\nspace: left-posterior-superior\nsizes: 4 4 4 5\n\
             space directions: (2,0,0) (0,2,0) (0,0,2) none\nkinds: space space space list\nendian: little\n\
             encoding: raw\nspace origin: (0,0,0)\nmeasurement frame: (1,0,0) (0,1,0) (0,0,1)\nmodality:=DWMRI\n\
             DWMRI_b-value:=1000\nDWMRI_gradient_0000:=0 0 0\nDWMRI_NEX_0000:=2\nDWMRI_gradient_0002:=1 0 0\n\
             DWMRI_gradient_0003:=0 0.70710678 0\nDWMRI_gradient_0004:=0 0 -1\n\n";
    let mut bytes = h.as_bytes().to_vec();
    bytes.extend(std::iter::repeat_n(0u8, 4 * 4 * 4 * 5 * 2));
    let p = dir.path().join("dwi.nrrd");
    std::fs::write(&p, bytes).unwrap();
    let v = open(&p);
    let g = v.gradients.as_ref().expect("a gradient table");
    assert!(g.errors.is_empty(), "{:?}", g.errors);
    assert_eq!(g.sources, vec![p.clone()]);
    let b: Vec<f64> = g.bvals.iter().map(|b| b.round()).collect();
    assert_eq!(b, vec![0.0, 0.0, 1000.0, 500.0, 1000.0]);
    assert_eq!(g.shells, vec![(0, 2), (500, 1), (1000, 2)]);
    assert_eq!(v.canon.code(), "LPS"); // stored: voxel x → L, y → P; shown as RAS
    let close = |a: [f64; 3], e: [f64; 3]| (0..3).all(|i| (a[i] - e[i]).abs() < 1e-6);
    // +L is −R; +P is −A; −S
    assert!(close(v.gradient_canon(2).unwrap(), [-1.0, 0.0, 0.0]), "{:?}", v.gradient_canon(2));
    assert!(close(v.gradient_canon(3).unwrap(), [0.0, -1.0, 0.0]), "{:?}", v.gradient_canon(3));
    assert!(close(v.gradient_canon(4).unwrap(), [0.0, 0.0, -1.0]), "{:?}", v.gradient_canon(4));
    assert_eq!(v.gradient_canon(0), None);

    // a .bval / .bvec pair beside the image wins
    std::fs::write(dir.path().join("dwi.bval"), "0 0 2000 2000 2000\n").unwrap();
    let v = open(&p);
    assert_eq!(v.gradients.as_ref().unwrap().shells, vec![(0, 2), (2000, 3)]);

    // a table that doesn't match the volumes is reported, not fatal
    std::fs::remove_file(dir.path().join("dwi.bval")).unwrap();
    let mut bytes = h.replace("sizes: 4 4 4 5", "sizes: 4 4 4 6").into_bytes();
    bytes.extend(std::iter::repeat_n(0u8, 4 * 4 * 4 * 6 * 2));
    std::fs::write(&p, bytes).unwrap();
    let v = open(&p);
    let g = v.gradients.as_ref().unwrap();
    assert!(!g.has_bvals() && g.errors.iter().any(|e| e.contains("5 DWMRI gradients for 6 volumes")), "{:?}", g.errors);
}

#[test]
fn errors_are_reported() {
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, h: &str, data: &[u8]| {
        let p = dir.path().join(name);
        let mut b = h.as_bytes().to_vec();
        b.extend_from_slice(data);
        std::fs::write(&p, b).unwrap();
        p
    };
    let base = "NRRD0004\ntype: short\ndimension: 3\nsizes: 2 2 2\nendian: little\n";
    let cases = [
        (write("bz.nrrd", &format!("{base}encoding: bzip2\n\n"), &[]), "unsupported NRRD encoding"),
        (write("short.nrrd", &format!("{base}encoding: raw\n\n"), &[0; 10]), "data ends early"),
        (
            write("type.nrrd", "NRRD0004\ntype: block\ndimension: 1\nsizes: 2\nencoding: raw\n\n", &[0; 4]),
            "unsupported NRRD type",
        ),
        (
            write("dims.nrrd", "NRRD0004\ntype: short\ndimension: 3\nsizes: 2 2\nencoding: raw\n\n", &[0; 8]),
            "dimension 3 but 2 sizes",
        ),
        (write("list.nhdr", &format!("{base}encoding: raw\ndata file: LIST\na.raw\n"), &[]), "several files"),
        (write("missing.nhdr", &format!("{base}encoding: raw\ndata file: nowhere.raw\n"), &[]), "nowhere.raw"),
    ];
    for (p, want) in cases {
        let e = try_open(&p).err().unwrap_or_else(|| panic!("{} opened", p.display()));
        assert!(e.contains(want), "{}: {e}", p.display());
    }
    // ASCII and 2D work; a 2D image gets a third axis
    let p = write(
        "flat.nrrd",
        "NRRD0004\ntype: uchar\ndimension: 2\nsizes: 3 2\nencoding: ascii\nspace: RAS\nspace directions: (1,0,0) (0,1,0)\n\n",
        b"1 2 3\n4 5 6\n",
    );
    let v = open(&p);
    assert_eq!((v.canon.dims, v.nt), ([3, 2, 1], 1));
    assert_eq!(v.at([2, 1, 0], 0), 6.0);
}

#[test]
fn permute_reorders_axes() {
    use voxbox_core::vol::nrrd::permute;
    // 2 × 3 × 4 of u16, value = its index
    let sizes = [2, 3, 4];
    let data: Vec<u8> = (0..24u16).flat_map(|v| v.to_le_bytes()).collect();
    let out = permute(&data, &sizes, &[1, 2, 0], 2).unwrap();
    let at = |b: &[u8], i: usize| u16::from_le_bytes([b[2 * i], b[2 * i + 1]]);
    // output (j, k, i) with j fastest: element (j, k, i) is input index i + 2j + 6k
    for i in 0..2 {
        for k in 0..4 {
            for j in 0..3 {
                assert_eq!(at(&out, j + 3 * k + 12 * i), (i + 2 * j + 6 * k) as u16);
            }
        }
    }
}
