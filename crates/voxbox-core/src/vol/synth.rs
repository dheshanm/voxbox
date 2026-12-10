//! Write small synthetic NIfTI files: for tests, screenshots, and trying voxbox without data.
//! Supports NIfTI-1 and -2, single file or `.hdr`/`.img` pair, either endianness, gzip, scl scaling.

use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use flate2::Compression;
use flate2::write::GzEncoder;

use super::nifti::DType;
use super::orient::Affine;

#[derive(Debug, Clone)]
pub struct Spec {
    /// x, y, z, t (t = 1 writes a 3D file).
    pub dims: [usize; 4],
    pub dtype: DType,
    pub affine: Affine,
    pub version: u8,
    pub big_endian: bool,
    pub gzip: bool,
    /// Write `name.hdr` + `name.img` instead of a single `.nii`.
    pub pair: bool,
    pub slope: f64,
    pub inter: f64,
    /// Repetition time (`pixdim[4]`, seconds) for 4D files.
    pub tr: f64,
    pub descrip: String,
}

impl Spec {
    pub fn new(dims: [usize; 4], dtype: DType, affine: Affine) -> Self {
        Spec {
            dims,
            dtype,
            affine,
            version: 1,
            big_endian: false,
            gzip: false,
            pair: false,
            slope: 1.0,
            inter: 0.0,
            tr: 2.0,
            descrip: "voxbox synthetic".into(),
        }
    }
}

/// Diagonal affine with the given spacing, origin at the grid centre; negative spacing flips that axis.
pub fn diag(dims: [usize; 3], sp: [f64; 3]) -> Affine {
    std::array::from_fn(|r| {
        let mut row = [0.0; 4];
        row[r] = sp[r];
        row[3] = -sp[r] * (dims[r] as f64 - 1.0) / 2.0;
        row
    })
}

struct Buf {
    b: Vec<u8>,
    be: bool,
}

impl Buf {
    fn put(&mut self, o: usize, bytes: &[u8]) {
        let mut v = bytes.to_vec();
        if self.be {
            v.reverse();
        }
        self.b[o..o + v.len()].copy_from_slice(&v);
    }
    fn i16(&mut self, o: usize, v: i16) {
        self.put(o, &v.to_le_bytes());
    }
    fn i32(&mut self, o: usize, v: i32) {
        self.put(o, &v.to_le_bytes());
    }
    fn i64(&mut self, o: usize, v: i64) {
        self.put(o, &v.to_le_bytes());
    }
    fn f32(&mut self, o: usize, v: f64) {
        self.put(o, &(v as f32).to_le_bytes());
    }
    fn f64(&mut self, o: usize, v: f64) {
        self.put(o, &v.to_le_bytes());
    }
    fn str(&mut self, o: usize, s: &str, n: usize) {
        let b = s.as_bytes();
        let k = b.len().min(n - 1);
        self.b[o..o + k].copy_from_slice(&b[..k]);
    }
}

fn header(s: &Spec) -> Vec<u8> {
    let ndim = if s.dims[3] > 1 { 4 } else { 3 };
    let mut dim = [1i64; 8];
    dim[0] = ndim;
    for i in 0..4 {
        dim[i + 1] = s.dims[i] as i64;
    }
    let mut pixdim = [0.0f64; 8];
    pixdim[0] = 1.0;
    for c in 0..3 {
        pixdim[c + 1] = (0..3).map(|r| s.affine[r][c].powi(2)).sum::<f64>().sqrt();
    }
    pixdim[4] = if ndim == 4 { s.tr } else { 0.0 };
    let code = s.dtype.code();
    let bitpix = (s.dtype.size() * 8) as i16;
    let units = 2 | 8; // mm, s
    if s.version == 2 {
        let mut b = Buf { b: vec![0; 540], be: s.big_endian };
        b.i32(0, 540);
        let magic: &[u8] = if s.pair { b"ni2\0\r\n\x1a\n" } else { b"n+2\0\r\n\x1a\n" };
        b.b[4..12].copy_from_slice(magic);
        b.i16(12, code);
        b.i16(14, bitpix);
        for i in 0..8 {
            b.i64(16 + 8 * i, dim[i]);
            b.f64(104 + 8 * i, pixdim[i]);
        }
        b.i64(168, if s.pair { 0 } else { 544 });
        b.f64(176, s.slope);
        b.f64(184, s.inter);
        b.str(240, &s.descrip, 80);
        b.i32(344, 0);
        b.i32(348, 1);
        for r in 0..3 {
            for c in 0..4 {
                b.f64(400 + 32 * r + 8 * c, s.affine[r][c]);
            }
        }
        b.i32(500, units);
        b.b
    } else {
        let mut b = Buf { b: vec![0; 348], be: s.big_endian };
        b.i32(0, 348);
        b.b[38] = b'r';
        b.i16(70, code);
        b.i16(72, bitpix);
        for i in 0..8 {
            b.i16(40 + 2 * i, dim[i] as i16);
            b.f32(76 + 4 * i, pixdim[i]);
        }
        b.f32(108, if s.pair { 0.0 } else { 352.0 });
        b.f32(112, s.slope);
        b.f32(116, s.inter);
        b.b[123] = units as u8;
        b.str(148, &s.descrip, 80);
        b.i16(252, 0);
        b.i16(254, 1);
        for r in 0..3 {
            for c in 0..4 {
                b.f32(280 + 16 * r + 4 * c, s.affine[r][c]);
            }
        }
        b.b[344..348].copy_from_slice(if s.pair { b"ni1\0" } else { b"n+1\0" });
        b.b
    }
}

fn encode(dtype: DType, v: f64, be: bool, out: &mut Vec<u8>) {
    let mut b: Vec<u8> = match dtype {
        DType::U8 => vec![v.round().clamp(0.0, 255.0) as u8],
        DType::I8 => (v.round().clamp(-128.0, 127.0) as i8).to_le_bytes().to_vec(),
        DType::I16 => (v.round().clamp(-32768.0, 32767.0) as i16).to_le_bytes().to_vec(),
        DType::U16 => (v.round().clamp(0.0, 65535.0) as u16).to_le_bytes().to_vec(),
        DType::I32 => (v.round() as i32).to_le_bytes().to_vec(),
        DType::U32 => (v.round().max(0.0) as u32).to_le_bytes().to_vec(),
        DType::I64 => (v.round() as i64).to_le_bytes().to_vec(),
        DType::U64 => (v.round().max(0.0) as u64).to_le_bytes().to_vec(),
        DType::F32 => (v as f32).to_le_bytes().to_vec(),
        DType::F64 => v.to_le_bytes().to_vec(),
        DType::C64 => [(v as f32).to_le_bytes(), 0f32.to_le_bytes()].concat(),
        DType::C128 => [v.to_le_bytes(), 0f64.to_le_bytes()].concat(),
        DType::Rgb24 => vec![v.round().clamp(0.0, 255.0) as u8; 3],
        DType::Rgba32 => {
            let g = v.round().clamp(0.0, 255.0) as u8;
            vec![g, g, g, 255]
        }
    };
    if be {
        let c = dtype.component();
        if c > 1 {
            for ch in b.chunks_exact_mut(c) {
                ch.reverse();
            }
        }
    }
    out.extend_from_slice(&b);
}

fn sink(path: &Path, gzip: bool) -> io::Result<Box<dyn Write>> {
    let f = BufWriter::new(File::create(path)?);
    Ok(if gzip { Box::new(GzEncoder::new(f, Compression::fast())) } else { Box::new(f) })
}

/// Write `path` (for pairs, `path` is the `.hdr`; the `.img` goes next to it). `f(x, y, z, t)` gives the stored value
/// (before scaling: the file stores `(f - inter) / slope`). Returns the path to open.
pub fn write(path: &Path, s: &Spec, f: impl Fn(usize, usize, usize, usize) -> f64) -> io::Result<PathBuf> {
    let hdr = header(s);
    let [nx, ny, nz, nt] = s.dims;
    let mut data = Vec::with_capacity(nx * ny * nz * nt * s.dtype.size());
    for t in 0..nt {
        for z in 0..nz {
            for y in 0..ny {
                for x in 0..nx {
                    encode(s.dtype, (f(x, y, z, t) - s.inter) / s.slope, s.big_endian, &mut data);
                }
            }
        }
    }
    if s.pair {
        let ps = path.to_string_lossy();
        let base = ps.strip_suffix(".gz").unwrap_or(&ps);
        let base = base.strip_suffix(".hdr").unwrap_or(base);
        let gz = if s.gzip { ".gz" } else { "" };
        let hp = PathBuf::from(format!("{base}.hdr{gz}"));
        let mut h = sink(&hp, s.gzip)?;
        h.write_all(&hdr)?;
        h.write_all(&[0; 4])?;
        h.flush()?;
        drop(h);
        let mut i = sink(Path::new(&format!("{base}.img{gz}")), s.gzip)?;
        i.write_all(&data)?;
        i.flush()?;
        Ok(hp)
    } else {
        let mut w = sink(path, s.gzip)?;
        w.write_all(&hdr)?;
        w.write_all(&[0; 4])?;
        w.write_all(&data)?;
        w.flush()?;
        Ok(path.to_path_buf())
    }
}

fn ellipsoid(p: [f64; 3], c: [f64; 3], r: [f64; 3]) -> f64 {
    (0..3).map(|i| ((p[i] - c[i]) / r[i]).powi(2)).sum::<f64>().sqrt()
}

/// A head-like phantom at world position `p` (mm, RAS, centred on the origin): scalp, skull, CSF, grey and white
/// matter, ventricles, a nose (anterior), a bright marker in the LEFT superior hemisphere, and in 4D a blob at the
/// back that pulses with `t`.
pub fn phantom(p: [f64; 3], t: usize) -> f64 {
    let hash = {
        let h = (p[0] * 12.9898 + p[1] * 78.233 + p[2] * 37.719).sin() * 43758.5453;
        h - h.floor()
    };
    let noise = (hash - 0.5) * 40.0;
    if ellipsoid(p, [-40.0, 0.0, 40.0], [8.0; 3]) < 1.0 {
        return 1400.0;
    }
    if ellipsoid(p, [0.0, 92.0, -25.0], [10.0, 14.0, 18.0]) < 1.0 {
        return 500.0 + noise;
    }
    let r = ellipsoid(p, [0.0, 0.0, 0.0], [72.0, 92.0, 80.0]);
    if r > 1.0 {
        return 0.0;
    }
    if r > 0.93 {
        return 500.0 + noise;
    }
    if r > 0.87 {
        return 60.0 + noise / 4.0;
    }
    if r > 0.82 {
        return 180.0 + noise;
    }
    if ellipsoid(p, [-12.0, 5.0, 12.0], [6.0, 24.0, 10.0]) < 1.0
        || ellipsoid(p, [12.0, 5.0, 12.0], [6.0, 24.0, 10.0]) < 1.0
    {
        return 160.0 + noise;
    }
    let blob =
        if ellipsoid(p, [0.0, -62.0, 8.0], [14.0; 3]) < 1.0 { 250.0 * (t as f64 * 0.6).sin().max(0.0) } else { 0.0 };
    let wm = ellipsoid(p, [0.0, -4.0, 8.0], [42.0, 58.0, 44.0]);
    (if wm < 1.0 { 900.0 } else { 650.0 }) + noise + blob
}

/// Write the phantom with any affine: values come from each voxel's world position, so every orientation shows the
/// same anatomy once canonicalised.
pub fn write_phantom(path: &Path, s: &Spec) -> io::Result<PathBuf> {
    let a = s.affine;
    write(path, s, |x, y, z, t| {
        let v = [x as f64, y as f64, z as f64];
        let p = std::array::from_fn(|r| a[r][0] * v[0] + a[r][1] * v[1] + a[r][2] * v[2] + a[r][3]);
        phantom(p, t)
    })
}
