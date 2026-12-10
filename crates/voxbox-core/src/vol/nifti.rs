//! NIfTI-1 / NIfTI-2 (and plain Analyze 7.5) reading: `.nii`, `.hdr` + `.img` pairs, any of them gzipped.
//! Gzip is detected from the file's magic bytes, not its name.

use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use flate2::read::MultiGzDecoder;

/// Voxel datatypes voxbox can show. Complex types show their magnitude, RGB its luminance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DType {
    U8,
    I8,
    I16,
    U16,
    I32,
    U32,
    I64,
    U64,
    F32,
    F64,
    C64,
    C128,
    Rgb24,
    Rgba32,
}

impl DType {
    pub fn from_code(c: i16) -> Option<Self> {
        Some(match c {
            2 => DType::U8,
            4 => DType::I16,
            8 => DType::I32,
            16 => DType::F32,
            32 => DType::C64,
            64 => DType::F64,
            128 => DType::Rgb24,
            256 => DType::I8,
            512 => DType::U16,
            768 => DType::U32,
            1024 => DType::I64,
            1280 => DType::U64,
            1792 => DType::C128,
            2304 => DType::Rgba32,
            _ => return None,
        })
    }

    pub fn code(self) -> i16 {
        match self {
            DType::U8 => 2,
            DType::I16 => 4,
            DType::I32 => 8,
            DType::F32 => 16,
            DType::C64 => 32,
            DType::F64 => 64,
            DType::Rgb24 => 128,
            DType::I8 => 256,
            DType::U16 => 512,
            DType::U32 => 768,
            DType::I64 => 1024,
            DType::U64 => 1280,
            DType::C128 => 1792,
            DType::Rgba32 => 2304,
        }
    }

    /// Bytes per voxel.
    pub fn size(self) -> usize {
        match self {
            DType::U8 | DType::I8 => 1,
            DType::I16 | DType::U16 => 2,
            DType::Rgb24 => 3,
            DType::I32 | DType::U32 | DType::F32 | DType::Rgba32 => 4,
            DType::I64 | DType::U64 | DType::F64 | DType::C64 => 8,
            DType::C128 => 16,
        }
    }

    /// Size of one scalar component (for byte swapping); 1 for colour types, which are never swapped.
    pub fn component(self) -> usize {
        match self {
            DType::C64 => 4,
            DType::C128 => 8,
            DType::Rgb24 | DType::Rgba32 => 1,
            t => t.size(),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            DType::U8 => "uint8",
            DType::I8 => "int8",
            DType::I16 => "int16",
            DType::U16 => "uint16",
            DType::I32 => "int32",
            DType::U32 => "uint32",
            DType::I64 => "int64",
            DType::U64 => "uint64",
            DType::F32 => "float32",
            DType::F64 => "float64",
            DType::C64 => "complex64",
            DType::C128 => "complex128",
            DType::Rgb24 => "rgb24",
            DType::Rgba32 => "rgba32",
        }
    }

    pub fn is_color(self) -> bool {
        matches!(self, DType::Rgb24 | DType::Rgba32)
    }
}

/// One header extension (`esize`/`ecode` block after the header).
#[derive(Debug, Clone)]
pub struct Extension {
    pub code: i32,
    pub data: Vec<u8>,
}

/// The file format a `Header` was read from. Other formats than NIfTI / Analyze have their fields derived from
/// their own headers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Source {
    /// NIfTI-1, NIfTI-2 or Analyze 7.5.
    #[default]
    Nifti,
    /// FreeSurfer MGH / MGZ (see `mgh`).
    Mgh,
    /// NRRD / NHDR (see `nrrd`).
    Nrrd,
    /// A DICOM series (see `dicom`).
    Dicom,
    /// MRtrix `.mif` / `.mih` (see `mif`).
    Mif,
}

/// NIfTI-1 and NIfTI-2 headers, widened to one shape (NIfTI-1 floats become f64, shorts become i64/i32).
#[derive(Debug, Clone, Default)]
pub struct Header {
    /// 1 or 2; 0 for an Analyze 7.5 header without a NIfTI magic. (For other formats, theirs: NRRD0005 → 5.)
    pub version: u8,
    /// The format the header was read from.
    pub source: Source,
    pub big_endian: bool,
    pub sizeof_hdr: i32,
    pub magic: String,
    pub dim_info: u8,
    pub dim: [i64; 8],
    pub intent_p: [f64; 3],
    pub intent_code: i32,
    pub intent_name: String,
    pub datatype: i16,
    pub bitpix: i16,
    pub slice_start: i64,
    pub slice_end: i64,
    pub slice_code: i32,
    pub slice_duration: f64,
    pub pixdim: [f64; 8],
    pub vox_offset: u64,
    pub scl_slope: f64,
    pub scl_inter: f64,
    pub cal_max: f64,
    pub cal_min: f64,
    pub toffset: f64,
    pub xyzt_units: i32,
    pub descrip: String,
    pub aux_file: String,
    pub qform_code: i32,
    pub sform_code: i32,
    pub quatern: [f64; 3],
    pub qoffset: [f64; 3],
    pub srow: [[f64; 4]; 3],
    pub extensions: Vec<Extension>,
    /// Another format's own header fields, in file order (a NRRD's fields and `key:=value` pairs, a DICOM series'
    /// main attributes, an MRtrix header's keys).
    pub fields: Vec<(String, String)>,
}

impl Header {
    /// Is this a `.hdr`/`.img` pair (magic `ni1`/`ni2`, or Analyze)?
    pub fn is_pair(&self) -> bool {
        self.version == 0 || self.magic.starts_with("ni")
    }

    /// "NIfTI-1", "NIfTI-2", "Analyze 7.5", "MGH" (FreeSurfer), "NRRD", "DICOM" or "MRtrix".
    pub fn format_name(&self) -> String {
        match (self.source, self.version) {
            (Source::Mgh, _) => "MGH".into(),
            (Source::Nrrd, _) => "NRRD".into(),
            (Source::Dicom, _) => "DICOM".into(),
            (Source::Mif, _) => "MRtrix".into(),
            (Source::Nifti, 0) => "Analyze 7.5".into(),
            (Source::Nifti, v) => format!("NIfTI-{v}"),
        }
    }

    /// Read from a NIfTI-1 or NIfTI-2 file (not Analyze, nor another format).
    pub fn is_nifti(&self) -> bool {
        self.source == Source::Nifti && self.version > 0
    }

    pub fn ndim(&self) -> usize {
        self.dim[0].clamp(0, 7) as usize
    }

    /// `dim[1..=7]`, with unused or non-positive entries as 1.
    pub fn shape(&self) -> [usize; 7] {
        let n = self.ndim();
        std::array::from_fn(|i| if i < n && self.dim[i + 1] > 0 { self.dim[i + 1] as usize } else { 1 })
    }

    pub fn space_unit(&self) -> &'static str {
        match self.xyzt_units & 0x07 {
            1 => "m",
            2 => "mm",
            3 => "µm",
            _ => "",
        }
    }

    pub fn time_unit(&self) -> &'static str {
        match self.xyzt_units & 0x38 {
            8 => "s",
            16 => "ms",
            24 => "µs",
            32 => "Hz",
            40 => "ppm",
            48 => "rad/s",
            _ => "",
        }
    }
}

/// Little helper for reading fixed-offset fields of either endianness.
struct Fields<'a> {
    b: &'a [u8],
    be: bool,
}

impl Fields<'_> {
    fn arr<const N: usize>(&self, o: usize) -> [u8; N] {
        let mut a = [0u8; N];
        a.copy_from_slice(&self.b[o..o + N]);
        if self.be {
            a.reverse();
        }
        a
    }
    fn i16(&self, o: usize) -> i16 {
        i16::from_le_bytes(self.arr(o))
    }
    fn i32(&self, o: usize) -> i32 {
        i32::from_le_bytes(self.arr(o))
    }
    fn i64(&self, o: usize) -> i64 {
        i64::from_le_bytes(self.arr(o))
    }
    fn f32(&self, o: usize) -> f64 {
        f32::from_le_bytes(self.arr(o)) as f64
    }
    fn f64(&self, o: usize) -> f64 {
        f64::from_le_bytes(self.arr(o))
    }
    fn str(&self, o: usize, n: usize) -> String {
        let s = &self.b[o..o + n];
        let end = s.iter().position(|&c| c == 0).unwrap_or(n);
        String::from_utf8_lossy(&s[..end]).trim_end().to_string()
    }
}

/// Header size and endianness from the first 4 bytes: (version-ish size 348/540, big endian).
fn sniff(first: [u8; 4]) -> Option<(i32, bool)> {
    let le = i32::from_le_bytes(first);
    let be = i32::from_be_bytes(first);
    match (le, be) {
        (348 | 540, _) => Some((le, false)),
        (_, 348 | 540) => Some((be, true)),
        _ => None,
    }
}

/// Parse a complete header block (`sizeof_hdr` bytes).
pub fn parse_header(b: &[u8]) -> Result<Header, String> {
    if b.len() < 4 {
        return Err("file is too short for a NIfTI header".into());
    }
    let (size, be) =
        sniff([b[0], b[1], b[2], b[3]]).ok_or("not a NIfTI or Analyze file (sizeof_hdr is neither 348 nor 540)")?;
    if b.len() < size as usize {
        return Err(format!("header is truncated ({} of {size} bytes)", b.len()));
    }
    let f = Fields { b, be };
    let mut h = Header { big_endian: be, sizeof_hdr: size, ..Default::default() };
    if size == 348 {
        h.magic = f.str(344, 4);
        h.version = if h.magic == "n+1" || h.magic == "ni1" { 1 } else { 0 };
        h.dim_info = b[39];
        for i in 0..8 {
            h.dim[i] = f.i16(40 + 2 * i) as i64;
            h.pixdim[i] = f.f32(76 + 4 * i);
        }
        h.intent_p = [f.f32(56), f.f32(60), f.f32(64)];
        h.intent_code = f.i16(68) as i32;
        h.datatype = f.i16(70);
        h.bitpix = f.i16(72);
        h.slice_start = f.i16(74) as i64;
        let vo = f.f32(108);
        h.vox_offset = if vo.is_finite() && vo > 0.0 { vo as u64 } else { 0 };
        h.scl_slope = f.f32(112);
        h.scl_inter = f.f32(116);
        h.slice_end = f.i16(120) as i64;
        h.slice_code = b[122] as i32;
        h.xyzt_units = b[123] as i32;
        h.cal_max = f.f32(124);
        h.cal_min = f.f32(128);
        h.slice_duration = f.f32(132);
        h.toffset = f.f32(136);
        h.descrip = f.str(148, 80);
        h.aux_file = f.str(228, 24);
        if h.version == 1 {
            h.qform_code = f.i16(252) as i32;
            h.sform_code = f.i16(254) as i32;
            h.quatern = [f.f32(256), f.f32(260), f.f32(264)];
            h.qoffset = [f.f32(268), f.f32(272), f.f32(276)];
            for r in 0..3 {
                for c in 0..4 {
                    h.srow[r][c] = f.f32(280 + 16 * r + 4 * c);
                }
            }
            h.intent_name = f.str(328, 16);
        }
    } else {
        h.magic = f.str(4, 8);
        if !(h.magic.starts_with("n+2") || h.magic.starts_with("ni2")) {
            return Err(format!("540-byte header without a NIfTI-2 magic ({:?})", h.magic));
        }
        h.magic.truncate(3);
        h.version = 2;
        h.datatype = f.i16(12);
        h.bitpix = f.i16(14);
        for i in 0..8 {
            h.dim[i] = f.i64(16 + 8 * i);
            h.pixdim[i] = f.f64(104 + 8 * i);
        }
        h.intent_p = [f.f64(80), f.f64(88), f.f64(96)];
        h.vox_offset = f.i64(168).max(0) as u64;
        h.scl_slope = f.f64(176);
        h.scl_inter = f.f64(184);
        h.cal_max = f.f64(192);
        h.cal_min = f.f64(200);
        h.slice_duration = f.f64(208);
        h.toffset = f.f64(216);
        h.slice_start = f.i64(224);
        h.slice_end = f.i64(232);
        h.descrip = f.str(240, 80);
        h.aux_file = f.str(320, 24);
        h.qform_code = f.i32(344);
        h.sform_code = f.i32(348);
        h.quatern = [f.f64(352), f.f64(360), f.f64(368)];
        h.qoffset = [f.f64(376), f.f64(384), f.f64(392)];
        for r in 0..3 {
            for c in 0..4 {
                h.srow[r][c] = f.f64(400 + 32 * r + 8 * c);
            }
        }
        h.slice_code = f.i32(496);
        h.xyzt_units = f.i32(500);
        h.intent_code = f.i32(504);
        h.intent_name = f.str(508, 16);
        h.dim_info = b[524];
    }
    if !(1..=7).contains(&h.dim[0]) {
        return Err(format!("dim[0] = {} is outside 1..7", h.dim[0]));
    }
    Ok(h)
}

/// Parse the extension list that follows the header (`bytes` starts at the 4-byte extender).
fn parse_extensions(bytes: &[u8], be: bool) -> Vec<Extension> {
    let mut out = Vec::new();
    if bytes.len() < 4 || bytes[0] == 0 {
        return out;
    }
    let f = Fields { b: bytes, be };
    let mut o = 4;
    while o + 8 <= bytes.len() {
        let size = f.i32(o);
        let code = f.i32(o + 4);
        if size < 8 || o + size as usize > bytes.len() {
            break;
        }
        out.push(Extension { code, data: bytes[o + 8..o + size as usize].to_vec() });
        o += size as usize;
    }
    out
}

/// A reader that counts the (compressed, on-disk) bytes read through it, for a progress bar.
struct Counting<R> {
    inner: R,
    n: Arc<AtomicU64>,
}

impl<R: Read> Read for Counting<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let k = self.inner.read(buf)?;
        self.n.fetch_add(k as u64, Ordering::Relaxed);
        Ok(k)
    }
}

/// The file at `path`, decompressed if it is gzip (by its magic bytes), counting the bytes read in `counter`.
pub(super) fn open(path: &Path, counter: &Arc<AtomicU64>) -> Result<Box<dyn Read + Send>, String> {
    let f = crate::vfs::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut br = BufReader::with_capacity(1 << 20, Counting { inner: f, n: counter.clone() });
    let gz = br.fill_buf().map_err(|e| format!("{}: {e}", path.display()))?.starts_with(&[0x1f, 0x8b]);
    Ok(if gz { Box::new(BufReader::with_capacity(1 << 20, MultiGzDecoder::new(br))) } else { Box::new(br) })
}

/// The file at `path` as it is (never decompressed), counting the bytes read in `counter`.
pub(super) fn open_plain(path: &Path, counter: &Arc<AtomicU64>) -> Result<Box<dyn Read + Send>, String> {
    open_buffered(path, counter, 1 << 20)
}

/// The same, read `capacity` bytes at a time: small for reading only a header (on a network mount each read
/// fetches what it asks for, so a large buffer fetches much of the file).
pub(super) fn open_buffered(
    path: &Path,
    counter: &Arc<AtomicU64>,
    capacity: usize,
) -> Result<Box<dyn Read + Send>, String> {
    let f = crate::vfs::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(Box::new(BufReader::with_capacity(capacity, Counting { inner: f, n: counter.clone() })))
}

fn lower_name(p: &Path) -> String {
    p.file_name().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// `foo.img.gz` -> `foo` + (".img", ".gz").
fn split_ext(p: &Path) -> Option<(String, &'static str, bool)> {
    let full = p.to_string_lossy().to_string();
    let name = lower_name(p);
    let (gz, stem_len) = if name.ends_with(".gz") { (true, full.len() - 3) } else { (false, full.len()) };
    let base = &full[..stem_len];
    let lb = base.to_lowercase();
    for ext in [".hdr", ".img"] {
        if lb.ends_with(ext) {
            return Some((base[..base.len() - 4].to_string(), ext, gz));
        }
    }
    None
}

fn first_existing(base: &str, ext: &str, prefer_gz: bool) -> Option<PathBuf> {
    let cands = if prefer_gz {
        [format!("{base}{ext}.gz"), format!("{base}{ext}")]
    } else {
        [format!("{base}{ext}"), format!("{base}{ext}.gz")]
    };
    let upper = ext.to_uppercase();
    cands
        .into_iter()
        .chain([format!("{base}{upper}"), format!("{base}{upper}.gz")])
        .map(PathBuf::from)
        .find(|p| crate::vfs::is_file(p))
}

/// Header file and (for pairs) image file for a path the user gave. For a NRRD or MRtrix header whose data is in a
/// file of its own, that file, once the header can be read (the browser may have to fetch the header first).
pub fn resolve(path: &Path) -> Result<(PathBuf, Option<PathBuf>), String> {
    let name = lower_name(path);
    if name.ends_with(".nhdr") || name.ends_with(".nrrd") {
        return Ok((path.to_path_buf(), super::nrrd::data_file(path)));
    }
    if name.ends_with(".mih") {
        return Ok((path.to_path_buf(), super::mif::data_file(path)));
    }
    if name.ends_with(".mif") || name.ends_with(".mif.gz") {
        return Ok((path.to_path_buf(), None));
    }
    match split_ext(path) {
        Some((base, ".hdr", gz)) => {
            let img = first_existing(&base, ".img", gz).ok_or_else(|| format!("no .img next to {}", path.display()))?;
            Ok((path.to_path_buf(), Some(img)))
        }
        Some((base, _, gz)) => {
            let hdr = first_existing(&base, ".hdr", gz).ok_or_else(|| format!("no .hdr next to {}", path.display()))?;
            Ok((hdr, Some(path.to_path_buf())))
        }
        None => Ok((path.to_path_buf(), None)),
    }
}

/// Total on-disk size of the file(s) behind `path`, for progress.
pub fn disk_size(path: &Path) -> u64 {
    super::files(path).iter().filter_map(|p| crate::vfs::len(p)).sum()
}

/// Read a header and its voxel bytes (as stored: file endianness). `counter` accumulates on-disk bytes read.
pub fn read(path: &Path, counter: &Arc<AtomicU64>) -> Result<(Header, Vec<u8>), String> {
    let (hdr_path, img_path) = resolve(path)?;
    let ctx = |e: io::Error| format!("{}: {e}", hdr_path.display());
    let mut r = open(&hdr_path, counter)?;
    let mut first = [0u8; 4];
    r.read_exact(&mut first).map_err(ctx)?;
    if super::nrrd::sniff(first) {
        return super::nrrd::read(first, r, &hdr_path, counter).map_err(|e| format!("{}: {e}", hdr_path.display()));
    }
    if super::mif::sniff(first) {
        return super::mif::read(first, r, &hdr_path, counter).map_err(|e| format!("{}: {e}", hdr_path.display()));
    }
    if sniff(first).is_none() && img_path.is_none() && super::mgh::sniff(first) {
        return super::mgh::read(first, &mut r).map_err(|e| format!("{}: {e}", hdr_path.display()));
    }
    let (size, _) = sniff(first).ok_or_else(|| {
        format!(
            "{}: not a NIfTI, Analyze, MGH, NRRD or MRtrix file (sizeof_hdr is neither 348 nor 540)",
            hdr_path.display()
        )
    })?;
    let mut block = vec![0u8; size as usize];
    block[..4].copy_from_slice(&first);
    r.read_exact(&mut block[4..]).map_err(|e| format!("{}: header: {e}", hdr_path.display()))?;
    let mut h = parse_header(&block).map_err(|e| format!("{}: {e}", hdr_path.display()))?;
    let dtype = DType::from_code(h.datatype)
        .ok_or_else(|| format!("unsupported datatype {} (bitpix {})", h.datatype, h.bitpix))?;

    // Extensions sit between the header and the data (single file), or after the header in a .hdr.
    let mut data_reader = match &img_path {
        Some(img) => {
            let mut rest = Vec::new();
            let _ = r.take(16 << 20).read_to_end(&mut rest);
            h.extensions = parse_extensions(&rest, h.big_endian);
            let mut ir = open(img, counter)?;
            io::copy(&mut (&mut ir).take(h.vox_offset), &mut io::sink())
                .map_err(|e| format!("{}: {e}", img.display()))?;
            ir
        }
        _ => {
            let gap = h.vox_offset.saturating_sub(size as u64);
            if h.vox_offset != 0 && h.vox_offset < size as u64 {
                return Err(format!("vox_offset {} lies inside the header", h.vox_offset));
            }
            let mut ext = Vec::with_capacity(gap.min(16 << 20) as usize);
            (&mut r).take(gap).read_to_end(&mut ext).map_err(ctx)?;
            h.extensions = parse_extensions(&ext, h.big_endian);
            r
        }
    };

    let shape = h.shape();
    let nvox = shape.iter().try_fold(1usize, |a, &d| a.checked_mul(d)).ok_or("dimensions overflow")?;
    let nbytes = nvox.checked_mul(dtype.size()).ok_or("dimensions overflow")?;
    let mut data = Vec::new();
    data.try_reserve_exact(nbytes).map_err(|_| format!("cannot allocate {nbytes} bytes for the voxel data"))?;
    let got = (&mut data_reader)
        .take(nbytes as u64)
        .read_to_end(&mut data)
        .map_err(|e| format!("{}: voxel data: {e}", img_path.as_deref().unwrap_or(&hdr_path).display()))?;
    if got < nbytes {
        return Err(format!("file ends early: {got} of {nbytes} voxel bytes"));
    }
    Ok((h, data))
}

/// Convert voxel bytes from big/little endian to native, in place.
pub fn to_native(data: &mut [u8], dtype: DType, big_endian: bool) {
    let c = dtype.component();
    if c == 1 || big_endian == cfg!(target_endian = "big") {
        return;
    }
    for chunk in data.chunks_exact_mut(c) {
        chunk.reverse();
    }
}
