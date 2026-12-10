//! NRRD (`.nrrd`, or a `.nhdr` header whose data sits in a file of its own): read into a NIfTI-shaped `Header`.
//!
//! The header is text: a `NRRD000N` line, then `field: value` lines and `key:=value` pairs up to a blank line (or
//! the end of a `.nhdr`). The data follows the blank line, or is in the file `data file:` names (relative to the
//! header). Encodings `raw`, `gzip` and `ascii` are read; `bzip2` and `hex`, and data split over several files, are
//! not.
//!
//! The axes with a `space directions` vector are the image's x, y and z (in order); any others (a DWI's gradient
//! `list`, `time`) follow as dim 4 and up, the bytes reordered if one came first (Slicer writes `list` first). The
//! voxel-to-world transform is `space directions` with `space origin`, turned into RAS from the header's `space`
//! (LPS, LAS) and kept as the sform. A DWI's `DWMRI_gradient_NNNN` / `DWMRI_b-value` pairs give its gradient table
//! (`gradients`).

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use flate2::read::MultiGzDecoder;

use super::gradients::{self, Gradients};
use super::nifti::{self, DType, Header, Source};

/// Give up looking for the blank line that ends an attached header after this many bytes.
const MAX_HEADER: usize = 1 << 20;

/// Is this the start of a NRRD header?
pub fn sniff(first: [u8; 4]) -> bool {
    &first == b"NRRD"
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Raw,
    Gzip,
    Ascii,
}

/// The world frame `space` names, as far as turning it into RAS goes.
#[derive(Debug, Clone, PartialEq)]
pub enum Space {
    /// Right-anterior-superior (with or without `-time`): as RAS is.
    Ras,
    /// Left-anterior-superior: x negated.
    Las,
    /// Left-posterior-superior (DICOM's, ITK's): x and y negated.
    Lps,
    /// Some other frame (`scanner-xyz`, `3D-right-handed`, …) or only a `space dimension`: used as it is.
    Other(String),
}

/// The fields of a NRRD header voxbox uses.
#[derive(Debug, Clone)]
pub struct Nrrd {
    pub version: u8,
    pub dtype: DType,
    pub sizes: Vec<usize>,
    pub encoding: Encoding,
    pub big_endian: bool,
    pub space: Option<Space>,
    /// Per axis: its direction vector (`space dimension` components), None for `none`.
    pub directions: Option<Vec<Option<Vec<f64>>>>,
    pub origin: Option<Vec<f64>>,
    /// Per axis (`spacings`), NaN where not given; used only without `space directions`.
    pub spacings: Option<Vec<f64>>,
    pub kinds: Option<Vec<String>>,
    /// Columns of the measurement frame (the frame DWMRI gradients are given in).
    pub measurement_frame: Option<[[f64; 3]; 3]>,
    pub data_file: Option<String>,
    pub line_skip: u64,
    /// Bytes to skip before the data (after decompression); -1: the data is the last bytes (of the decompressed
    /// stream, for gzip).
    pub byte_skip: i64,
}

fn field<'a>(fields: &'a [(String, String)], names: &[&str]) -> Option<&'a str> {
    fields.iter().find(|(k, _)| names.contains(&k.as_str())).map(|(_, v)| v.as_str())
}

fn dtype(t: &str) -> Result<DType, String> {
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    Ok(match t.as_str() {
        "signed char" | "int8" | "int8_t" => DType::I8,
        "uchar" | "unsigned char" | "uint8" | "uint8_t" => DType::U8,
        "short" | "short int" | "signed short" | "signed short int" | "int16" | "int16_t" => DType::I16,
        "ushort" | "unsigned short" | "unsigned short int" | "uint16" | "uint16_t" => DType::U16,
        "int" | "signed int" | "int32" | "int32_t" => DType::I32,
        "uint" | "unsigned int" | "uint32" | "uint32_t" => DType::U32,
        "longlong"
        | "long long"
        | "long long int"
        | "signed long long"
        | "signed long long int"
        | "int64"
        | "int64_t" => DType::I64,
        "ulonglong" | "unsigned long long" | "unsigned long long int" | "uint64" | "uint64_t" => DType::U64,
        "float" => DType::F32,
        "double" => DType::F64,
        _ => return Err(format!("unsupported NRRD type {t:?}")),
    })
}

fn number(s: &str) -> Result<f64, String> {
    match s.trim().to_lowercase().as_str() {
        "nan" => Ok(f64::NAN),
        t => t.parse::<f64>().map_err(|_| format!("not a number: {s:?}")),
    }
}

/// `(1,0,0) (0, 1, 0) none` → one entry per vector, None for `none`.
fn vectors(s: &str) -> Result<Vec<Option<Vec<f64>>>, String> {
    let mut out = Vec::new();
    let mut rest = s.trim();
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix('(') {
            let end = r.find(')').ok_or_else(|| format!("unclosed vector in {s:?}"))?;
            let v = r[..end].split(',').map(number).collect::<Result<Vec<f64>, _>>()?;
            out.push(Some(v));
            rest = r[end + 1..].trim_start();
        } else {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            match rest[..end].to_lowercase().as_str() {
                "none" => out.push(None),
                w => return Err(format!("expected a vector or none, found {w:?}")),
            }
            rest = rest[end..].trim_start();
        }
    }
    Ok(out)
}

impl Nrrd {
    /// The header's fields from `fields` (lower-case field names, `key:=value` pairs alongside, as `parse_text`
    /// gives them).
    pub fn from_fields(version: u8, fields: &[(String, String)]) -> Result<Nrrd, String> {
        let req =
            |names: &[&str]| field(fields, names).ok_or_else(|| format!("NRRD header has no {:?} field", names[0]));
        let dtype = dtype(req(&["type"])?)?;
        let dimension: usize = req(&["dimension"])?.trim().parse().map_err(|_| "bad NRRD dimension".to_string())?;
        let sizes = req(&["sizes"])?
            .split_whitespace()
            .map(|s| s.parse::<usize>().map_err(|_| format!("bad NRRD size {s:?}")))
            .collect::<Result<Vec<_>, _>>()?;
        if sizes.len() != dimension || dimension == 0 {
            return Err(format!("NRRD dimension {dimension} but {} sizes", sizes.len()));
        }
        if sizes.contains(&0) {
            return Err(format!("NRRD sizes {sizes:?}"));
        }
        let encoding = match req(&["encoding"])?.trim().to_lowercase().as_str() {
            "raw" => Encoding::Raw,
            "gzip" | "gz" => Encoding::Gzip,
            "ascii" | "text" | "txt" => Encoding::Ascii,
            e => return Err(format!("unsupported NRRD encoding {e:?}")),
        };
        let big_endian = field(fields, &["endian"]).is_some_and(|e| e.trim().eq_ignore_ascii_case("big"));
        let space = match (field(fields, &["space"]), field(fields, &["space dimension"])) {
            (Some(s), _) => Some(match s.trim().to_lowercase().as_str() {
                "right-anterior-superior" | "ras" | "right-anterior-superior-time" | "rast" => Space::Ras,
                "left-anterior-superior" | "las" | "left-anterior-superior-time" | "last" => Space::Las,
                "left-posterior-superior" | "lps" | "left-posterior-superior-time" | "lpst" => Space::Lps,
                other => Space::Other(other.to_string()),
            }),
            (None, Some(d)) => Some(Space::Other(format!("{}-dimensional", d.trim()))),
            (None, None) => None,
        };
        let directions = field(fields, &["space directions"]).map(vectors).transpose()?;
        if let Some(d) = &directions
            && d.len() != dimension
        {
            return Err(format!("NRRD has {} space directions for {dimension} axes", d.len()));
        }
        let origin = match field(fields, &["space origin"]).map(vectors).transpose()? {
            Some(v) => v.into_iter().next().flatten(),
            None => None,
        };
        let spacings = field(fields, &["spacings"])
            .map(|s| s.split_whitespace().map(number).collect::<Result<Vec<_>, _>>())
            .transpose()?;
        let kinds = field(fields, &["kinds"]).map(|s| s.split_whitespace().map(|k| k.to_lowercase()).collect());
        let measurement_frame = match field(fields, &["measurement frame"]).map(vectors).transpose()? {
            Some(cols) => {
                let cols: Vec<Vec<f64>> = cols.into_iter().flatten().collect();
                (cols.len() >= 3 && cols.iter().take(3).all(|c| c.len() >= 3))
                    .then(|| std::array::from_fn(|c| std::array::from_fn(|r| cols[c][r])))
            }
            None => None,
        };
        let data_file = field(fields, &["data file", "datafile"]).map(|s| s.trim().to_string());
        if let Some(d) = &data_file
            && (d.eq_ignore_ascii_case("LIST") || d.contains(char::is_whitespace))
        {
            return Err("NRRD data split over several files is not supported".into());
        }
        let skip = |names: &[&str]| -> Result<i64, String> {
            field(fields, names).map_or(Ok(0), |s| s.trim().parse().map_err(|_| format!("bad NRRD {}", names[0])))
        };
        let line_skip = skip(&["line skip", "lineskip"])?.max(0) as u64;
        let byte_skip = skip(&["byte skip", "byteskip"])?;
        if byte_skip < -1 {
            return Err(format!("NRRD byte skip {byte_skip}"));
        }
        // -1 with gzip is teem's too, and what a `.nhdr` written over a `.nii.gz` uses (the NIfTI header is skipped)
        if byte_skip == -1 && encoding == Encoding::Ascii {
            return Err("NRRD byte skip -1 with ascii encoding".into());
        }
        Ok(Nrrd {
            version,
            dtype,
            sizes,
            encoding,
            big_endian,
            space,
            directions,
            origin,
            spacings,
            kinds,
            measurement_frame,
            data_file,
            line_skip,
            byte_skip,
        })
    }

    /// Axes that are the image's x, y, z: those with a non-zero spatial direction; without directions, the first
    /// three domain axes (by `kinds`), or the first three.
    pub fn spatial_axes(&self) -> Vec<usize> {
        let n = self.sizes.len();
        let mut axes: Vec<usize> = match (&self.directions, &self.kinds) {
            (Some(d), _) => (0..n)
                .filter(|&i| d[i].as_ref().is_some_and(|v| v.iter().take(3).any(|x| *x != 0.0 && x.is_finite())))
                .collect(),
            (None, Some(k)) if k.len() == n => {
                (0..n).filter(|&i| matches!(k[i].as_str(), "domain" | "space" | "time" | "???" | "none")).collect()
            }
            _ => (0..n).collect(),
        };
        axes.truncate(3);
        axes
    }

    /// The direction (RAS, mm) of spatial axis `a`, as the sform's column.
    fn column(&self, a: usize) -> Option<[f64; 3]> {
        let v = self.directions.as_ref()?[a].as_ref()?;
        let mut c: [f64; 3] = std::array::from_fn(|r| v.get(r).copied().unwrap_or(0.0));
        self.to_ras(&mut c);
        Some(c)
    }

    fn to_ras(&self, v: &mut [f64; 3]) {
        match self.space {
            Some(Space::Las) => v[0] = -v[0],
            Some(Space::Lps) => {
                v[0] = -v[0];
                v[1] = -v[1];
            }
            _ => {}
        }
    }

    /// The NIfTI-shaped header, its axes in the order `spatial_axes` then the rest (`order`, for `permute`).
    pub fn to_header(&self, fields: Vec<(String, String)>) -> Result<(Header, Vec<usize>), String> {
        let spatial = self.spatial_axes();
        if spatial.is_empty() {
            return Err("NRRD has no spatial axes".into());
        }
        let rest: Vec<usize> = (0..self.sizes.len()).filter(|i| !spatial.contains(i)).collect();
        if 3 + rest.len() > 7 {
            return Err(format!("NRRD has {} axes besides x, y, z (at most 4 can be shown)", rest.len()));
        }
        let order: Vec<usize> = spatial.iter().chain(&rest).copied().collect();
        let mut dim = [1i64; 8];
        dim[0] = 3 + rest.len() as i64;
        for (i, &a) in spatial.iter().enumerate() {
            dim[1 + i] = self.sizes[a] as i64;
        }
        for (i, &a) in rest.iter().enumerate() {
            dim[4 + i] = self.sizes[a] as i64;
        }
        if rest.is_empty() {
            dim[0] = 3;
        }

        let mut pixdim = [1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0];
        let mut srow = [[0.0; 4]; 3];
        let mut sform_code = 0;
        let cols: Vec<[f64; 3]> = spatial.iter().filter_map(|&a| self.column(a)).collect();
        if cols.len() == spatial.len() {
            let mut cols = cols;
            // a 2D image: its third axis is the normal of the other two (1 mm), or the remaining world axis
            let norm = |v: [f64; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            while cols.len() < 3 {
                let next = if cols.len() == 2 {
                    let (a, b) = (cols[0], cols[1]);
                    let c = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
                    let n = norm(c);
                    if n > 0.0 { c.map(|x| x / n) } else { [0.0, 0.0, 1.0] }
                } else {
                    let a = cols[0];
                    if a[0].abs() < 0.9 * norm(a) { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] }
                };
                cols.push(next);
            }
            let mut origin: [f64; 3] =
                std::array::from_fn(|r| self.origin.as_ref().and_then(|o| o.get(r)).copied().unwrap_or(0.0));
            self.to_ras(&mut origin);
            for r in 0..3 {
                for (c, col) in cols.iter().enumerate() {
                    srow[r][c] = col[r];
                }
                srow[r][3] = if origin[r].is_finite() { origin[r] } else { 0.0 };
            }
            for (c, col) in cols.iter().enumerate() {
                pixdim[1 + c] = norm(*col);
            }
            sform_code = match self.space {
                Some(Space::Ras | Space::Las | Space::Lps) => 1,
                _ => 2,
            };
        } else if let Some(sp) = &self.spacings {
            for (i, &a) in spatial.iter().enumerate() {
                let s = sp.get(a).copied().unwrap_or(f64::NAN).abs();
                pixdim[1 + i] = if s.is_finite() && s > 0.0 { s } else { 1.0 };
            }
        }
        if let (Some(sp), Some(&a)) = (&self.spacings, rest.first()) {
            let s = sp.get(a).copied().unwrap_or(f64::NAN);
            if s.is_finite() {
                pixdim[4] = s;
            }
        }
        let descrip = field(&fields, &["content"]).unwrap_or("NRRD").chars().take(80).collect();
        let h = Header {
            version: self.version,
            source: Source::Nrrd,
            big_endian: self.big_endian && self.encoding != Encoding::Ascii,
            magic: format!("NRRD{:04}", self.version),
            dim,
            datatype: self.dtype.code(),
            bitpix: (self.dtype.size() * 8) as i16,
            pixdim,
            xyzt_units: 2, // mm
            descrip,
            sform_code,
            srow,
            fields,
            ..Header::default()
        };
        Ok((h, order))
    }
}

/// The header's lines as (field, value): field names lower-cased, `key:=value` pairs with their key as written.
/// Returns the format version (`NRRD0004` → 4) too.
pub fn parse_text(text: &str) -> Result<(u8, Vec<(String, String)>), String> {
    let mut lines = text.lines();
    let magic = lines.next().unwrap_or_default().trim();
    let version = magic
        .strip_prefix("NRRD")
        .and_then(|v| v.parse::<u8>().ok())
        .ok_or_else(|| format!("not a NRRD header ({magic:?})"))?;
    let mut fields = Vec::new();
    for line in lines {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            break;
        }
        if line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once(":=") {
            fields.push((k.to_string(), v.to_string()));
        } else if let Some((k, v)) = line.split_once(": ") {
            fields.push((k.trim().to_lowercase(), v.trim().to_string()));
        } else if let Some(k) = line.strip_suffix(':') {
            fields.push((k.trim().to_lowercase(), String::new()));
        }
    }
    Ok((version, fields))
}

/// The header of an attached or detached NRRD: from `first` (its first 4 bytes, already read) up to the blank
/// line, or to the end of the file.
fn read_header(first: [u8; 4], r: &mut dyn Read) -> Result<String, String> {
    let mut buf = first.to_vec();
    let mut b = [0u8; 1];
    loop {
        match r.read(&mut b) {
            Ok(0) => break,
            Ok(_) => buf.push(b[0]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(format!("header: {e}")),
        }
        if buf.ends_with(b"\n\n") || buf.ends_with(b"\n\r\n") {
            break;
        }
        if buf.len() > MAX_HEADER {
            return Err("NRRD header has no end (no blank line in the first 1 MiB)".into());
        }
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// Where a header's `data file` is: relative to the header's folder unless absolute.
fn data_path(header: &Path, name: &str) -> PathBuf {
    let p = Path::new(name);
    if p.is_absolute() {
        return p.to_path_buf();
    }
    let dir = header.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    dir.join(name.strip_prefix("./").unwrap_or(name))
}

/// The data file a NRRD header at `header` names, if it names one and can be read now (the browser may not have
/// it yet).
pub fn data_file(header: &Path) -> Option<PathBuf> {
    let mut r = crate::vfs::open(header).ok()?;
    let mut first = [0u8; 4];
    r.read_exact(&mut first).ok()?;
    if !sniff(first) {
        return None;
    }
    let (version, fields) = parse_text(&read_header(first, &mut r).ok()?).ok()?;
    let name = Nrrd::from_fields(version, &fields).ok()?.data_file?;
    Some(data_path(header, &name))
}

/// Skip `n` lines of `r`.
fn skip_lines(r: &mut dyn Read, n: u64) -> io::Result<()> {
    let mut b = [0u8; 1];
    for _ in 0..n {
        loop {
            if r.read(&mut b)? == 0 {
                return Ok(());
            }
            if b[0] == b'\n' {
                break;
            }
        }
    }
    Ok(())
}

/// ASCII-encoded values as little-endian bytes of `dtype`.
fn ascii_bytes(text: &str, dtype: DType, nvox: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(nvox * dtype.size());
    for tok in text.split(|c: char| c.is_whitespace() || c == ',').filter(|t| !t.is_empty()).take(nvox) {
        let v = number(tok)?;
        match dtype {
            DType::U8 => out.push(v as u8),
            DType::I8 => out.push(v as i8 as u8),
            DType::I16 => out.extend((v as i16).to_le_bytes()),
            DType::U16 => out.extend((v as u16).to_le_bytes()),
            DType::I32 => out.extend((v as i32).to_le_bytes()),
            DType::U32 => out.extend((v as u32).to_le_bytes()),
            DType::I64 => out.extend((v as i64).to_le_bytes()),
            DType::U64 => out.extend((v as u64).to_le_bytes()),
            DType::F32 => out.extend((v as f32).to_le_bytes()),
            DType::F64 => out.extend(v.to_le_bytes()),
            _ => return Err(format!("{} in an ASCII NRRD", dtype.name())),
        }
    }
    Ok(out)
}

/// `data`, an array of `sizes` (first fastest) of `elem`-byte values, with its axes reordered: output axis `a` is
/// input axis `order[a]`.
pub fn permute(data: &[u8], sizes: &[usize], order: &[usize], elem: usize) -> Result<Vec<u8>, String> {
    let n = sizes.len();
    let mut stride = vec![0usize; n];
    let mut s = elem;
    for i in 0..n {
        stride[i] = s;
        s *= sizes[i];
    }
    let out_sizes: Vec<usize> = order.iter().map(|&i| sizes[i]).collect();
    let strides: Vec<usize> = order.iter().map(|&i| stride[i]).collect();
    let mut out = Vec::new();
    out.try_reserve_exact(data.len()).map_err(|_| format!("cannot allocate {} bytes to reorder axes", data.len()))?;
    let mut idx = vec![0usize; n];
    let mut base = 0usize;
    loop {
        for i in 0..out_sizes[0] {
            let o = base + i * strides[0];
            out.extend_from_slice(&data[o..o + elem]);
        }
        // next position of the outer axes, odometer-wise
        let mut a = 1;
        loop {
            if a >= n {
                return Ok(out);
            }
            idx[a] += 1;
            base += strides[a];
            if idx[a] < out_sizes[a] {
                break;
            }
            base -= strides[a] * out_sizes[a];
            idx[a] = 0;
            a += 1;
        }
    }
}

/// Read the rest of a NRRD whose first 4 bytes (`first`) were already read from `r` (the file at `path`), and its
/// data (from `r` or the data file).
pub fn read(
    first: [u8; 4],
    mut r: Box<dyn Read + Send>,
    path: &Path,
    counter: &Arc<AtomicU64>,
) -> Result<(Header, Vec<u8>), String> {
    let text = read_header(first, &mut r)?;
    let header_len = text.len() as u64;
    let (version, fields) = parse_text(&text)?;
    let n = Nrrd::from_fields(version, &fields)?;
    let (mut h, order) = n.to_header(fields)?;

    let nvox = n.sizes.iter().try_fold(1usize, |a, &d| a.checked_mul(d)).ok_or("dimensions overflow")?;
    let nbytes = nvox.checked_mul(n.dtype.size()).ok_or("dimensions overflow")?;
    let (mut raw, from): (Box<dyn Read + Send>, PathBuf) = match &n.data_file {
        Some(name) => {
            let p = data_path(path, name);
            (nifti::open_plain(&p, counter)?, p)
        }
        None => {
            h.vox_offset = header_len;
            (r, path.to_path_buf())
        }
    };
    let ctx = |e: io::Error| format!("{}: voxel data: {e}", from.display());
    skip_lines(&mut raw, n.line_skip).map_err(ctx)?;
    let mut data_reader: Box<dyn Read + Send> = match n.encoding {
        Encoding::Gzip => Box::new(MultiGzDecoder::new(raw)),
        Encoding::Raw | Encoding::Ascii => raw,
    };
    let mut data = Vec::new();
    if n.encoding == Encoding::Ascii {
        let mut text = String::new();
        data_reader.read_to_string(&mut text).map_err(ctx)?;
        data = ascii_bytes(&text, n.dtype, nvox)?;
    } else if n.byte_skip == -1 {
        data_reader.read_to_end(&mut data).map_err(ctx)?;
        if data.len() >= nbytes {
            data.drain(..data.len() - nbytes);
        }
    } else {
        io::copy(&mut (&mut data_reader).take(n.byte_skip as u64), &mut io::sink()).map_err(ctx)?;
        data.try_reserve_exact(nbytes).map_err(|_| format!("cannot allocate {nbytes} bytes for the voxel data"))?;
        (&mut data_reader).take(nbytes as u64).read_to_end(&mut data).map_err(ctx)?;
    }
    if data.len() < nbytes {
        return Err(format!("{}: data ends early: {} of {nbytes} voxel bytes", from.display(), data.len()));
    }
    if order.iter().enumerate().any(|(i, &a)| i != a) {
        data = permute(&data, &n.sizes, &order, n.dtype.size())?;
    }
    Ok((h, data))
}

/// `(x, y, z)` or `x y z` or `x,y,z` → 3 numbers.
fn vec3(s: &str) -> Option<[f64; 3]> {
    let v: Vec<f64> = s
        .split(|c: char| c.is_whitespace() || c == ',' || c == '(' || c == ')')
        .filter(|t| !t.is_empty())
        .map(|t| t.parse::<f64>().ok())
        .collect::<Option<_>>()?;
    (v.len() == 3).then(|| [v[0], v[1], v[2]])
}

fn inverse(m: [[f64; 3]; 3]) -> Option<[[f64; 3]; 3]> {
    let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    if det.abs() < 1e-12 || !det.is_finite() {
        return None;
    }
    let c = |r0: usize, c0: usize, r1: usize, c1: usize| m[r0][c0] * m[r1][c1] - m[r0][c1] * m[r1][c0];
    Some([
        [c(1, 1, 2, 2) / det, -c(0, 1, 2, 2) / det, c(0, 1, 1, 2) / det],
        [-c(1, 0, 2, 2) / det, c(0, 0, 2, 2) / det, -c(0, 0, 1, 2) / det],
        [c(1, 0, 2, 1) / det, -c(0, 0, 2, 1) / det, c(0, 0, 1, 1) / det],
    ])
}

fn mul(m: &[[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|r| m[r][0] * v[0] + m[r][1] * v[1] + m[r][2] * v[2])
}

/// The gradient table in a NRRD header's `DWMRI_*` pairs (Slicer's convention), for an image of `nt` volumes;
/// None if it has none. Each volume's b-value is `DWMRI_b-value` × |g|². Its direction is turned from the
/// measurement frame into the voxel axes and stored as a `.bvec` would have it (FSL's convention), as the rest of
/// voxbox expects.
pub fn gradients(h: &Header, nt: usize, source: &Path) -> Option<Gradients> {
    let fields = &h.fields;
    let mut grads: Vec<(usize, &str)> = fields
        .iter()
        .filter_map(|(k, v)| Some((k.strip_prefix("DWMRI_gradient_")?.trim().parse().ok()?, v.as_str())))
        .collect();
    if grads.is_empty() {
        return None;
    }
    grads.sort_by_key(|g| g.0);
    let nex = |i: usize| -> usize {
        fields
            .iter()
            .find(|(k, _)| k.strip_prefix("DWMRI_NEX_").and_then(|s| s.trim().parse::<usize>().ok()) == Some(i))
            .and_then(|(_, v)| v.trim().parse().ok())
            .unwrap_or(1)
            .max(1)
    };
    let mut errors = Vec::new();
    let mut table: Vec<[f64; 3]> = Vec::new();
    for (i, v) in &grads {
        if table.len() > *i {
            continue; // covered by an earlier gradient's NEX
        }
        match vec3(v) {
            Some(g) => table.extend(std::iter::repeat_n(g, nex(*i))),
            None => {
                errors.push(format!("DWMRI_gradient_{i:04}: not 3 numbers ({v:?})"));
                return Some(Gradients { errors, ..Gradients::default() });
            }
        }
    }
    if table.len() != nt {
        errors.push(format!("{} DWMRI gradients for {nt} volume{}", table.len(), if nt == 1 { "" } else { "s" }));
        return Some(Gradients { errors, sources: vec![source.to_path_buf()], ..Gradients::default() });
    }
    let bref = fields.iter().find(|(k, _)| k == "DWMRI_b-value").and_then(|(_, v)| v.trim().parse::<f64>().ok());

    // voxel axes ← space ← measurement frame
    let n = Nrrd::from_fields(h.version, fields).ok();
    let mf =
        n.as_ref().and_then(|n| n.measurement_frame).map(|c| std::array::from_fn(|r| std::array::from_fn(|k| c[k][r])));
    let to_voxel = n.as_ref().and_then(|n| {
        let axes = n.spatial_axes();
        let d = n.directions.as_ref()?;
        let cols: Vec<[f64; 3]> = axes
            .iter()
            .map(|&a| {
                let v = d[a].as_ref()?;
                let c: [f64; 3] = std::array::from_fn(|r| v.get(r).copied().unwrap_or(0.0));
                let len = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
                (len > 0.0).then(|| c.map(|x| x / len))
            })
            .collect::<Option<_>>()?;
        (cols.len() == 3).then(|| inverse(std::array::from_fn(|r| std::array::from_fn(|c| cols[c][r]))))?
    });
    let det_positive = {
        let m = h.srow;
        let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
        det > 0.0
    };
    let mut bvals = Vec::with_capacity(nt);
    let mut bvecs = Vec::with_capacity(nt);
    for g in table {
        let len2 = g[0] * g[0] + g[1] * g[1] + g[2] * g[2];
        if let Some(b) = bref {
            bvals.push(b * len2);
        }
        if len2 <= 1e-12 {
            bvecs.push([0.0; 3]);
            continue;
        }
        let mut v = g.map(|x| x / len2.sqrt());
        if let Some(m) = &mf {
            v = mul(m, v);
        }
        if let Some(m) = &to_voxel {
            v = mul(m, v);
        }
        bvecs.push(gradients::fsl_to_voxel(v, det_positive));
    }
    if bref.is_none() {
        errors.push("no DWMRI_b-value: directions only".into());
    }
    let mut g = Gradients::new(bvals, Some(bvecs));
    g.sources = vec![source.to_path_buf()];
    g.errors = errors;
    Some(g)
}
