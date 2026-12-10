//! MRtrix images (`.mif`, `.mif.gz`, or a `.mih` header whose data sits in a file of its own): read into a
//! NIfTI-shaped `Header`.
//!
//! The header is text: an `mrtrix image` line, then `key: value` lines (a key may repeat: `transform`, `dw_scheme`,
//! `comments`, `command_history`), up to an `END` line. The data is where `file:` says: `. N` for byte N of the same
//! file, else a file named relative to the header (several `file:` lines split the data between files, in order).
//!
//! `layout` gives each axis's place in memory (`+0` fastest) and whether it is stored backwards (`-`). The bytes are
//! reordered into NIfTI's order (x fastest) only when the axes are stored in another order; a backwards spatial axis
//! is turned around in the transform instead (its column negated, the origin moved to its far end), so a large
//! image isn't copied for it. `transform` (three rows, scanner RAS) with `vox` gives the sform, `scaling`
//! (offset, scale) the intercept and slope. Datatypes: `Bit` (unpacked to 0/1 bytes), 8–64-bit integers, 32- and
//! 64-bit floats and complex, either byte order. `dw_scheme` rows (x, y, z, b in scanner space) give the gradient
//! table (`gradients`). `comments` are not shown: MRtrix copies a DICOM's patient name and birth date into them.

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use super::gradients::{self, Gradients};
use super::nifti::{self, DType, Header, Source};
use super::nrrd::{data_path, permute};

/// Give up looking for the `END` line after this many bytes.
const MAX_HEADER: usize = 1 << 20;

/// Is this the start of an MRtrix header (`mrtrix image`)?
pub fn sniff(first: [u8; 4]) -> bool {
    &first == b"mrtr"
}

/// How the voxels are stored.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Stored {
    /// One bit per voxel, most significant bit first.
    Bit,
    /// Bytes of a type, big endian or not.
    Plain(DType, bool),
}

/// The parts of an MRtrix header voxbox uses.
#[derive(Debug, Clone)]
struct Mif {
    dims: Vec<usize>,
    vox: Vec<f64>,
    /// Per axis: its rank in memory (0 fastest) and whether it is stored backwards.
    layout: Vec<(usize, bool)>,
    stored: Stored,
    /// Rows of the voxel-to-scanner transform (rotation and origin in mm), if given.
    transform: Option<[[f64; 4]; 3]>,
    /// (offset, scale).
    scaling: Option<(f64, f64)>,
    /// Data files and the byte each one's data starts at (`.` is the header's own file).
    files: Vec<(String, u64)>,
}

fn numbers(s: &str) -> Result<Vec<f64>, String> {
    s.split(|c: char| c == ',' || c.is_whitespace())
        .filter(|t| !t.is_empty())
        .map(|t| t.parse::<f64>().map_err(|_| format!("not a number: {t:?}")))
        .collect()
}

fn datatype(s: &str) -> Result<Stored, String> {
    let s = s.trim();
    if s == "Bit" {
        return Ok(Stored::Bit);
    }
    let (base, big) = match (s.strip_suffix("LE"), s.strip_suffix("BE")) {
        (Some(b), _) => (b, false),
        (_, Some(b)) => (b, true),
        _ => (s, cfg!(target_endian = "big")),
    };
    let t = match base {
        "Int8" => DType::I8,
        "UInt8" => DType::U8,
        "Int16" => DType::I16,
        "UInt16" => DType::U16,
        "Int32" => DType::I32,
        "UInt32" => DType::U32,
        "Int64" => DType::I64,
        "UInt64" => DType::U64,
        "Float32" => DType::F32,
        "Float64" => DType::F64,
        "CFloat32" => DType::C64,
        "CFloat64" => DType::C128,
        _ => return Err(format!("datatype {s:?} is not supported")),
    };
    Ok(Stored::Plain(t, big))
}

impl Mif {
    fn from_fields(fields: &[(String, String)]) -> Result<Mif, String> {
        let get = |k: &str| fields.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        let all = |k: &'static str| fields.iter().filter(move |(n, _)| n == k).map(|(_, v)| v.as_str());

        let dims: Vec<usize> = get("dim")
            .ok_or("no dim")?
            .split(',')
            .map(|t| t.trim().parse::<usize>().ok().filter(|&d| d > 0))
            .collect::<Option<_>>()
            .ok_or("dim is not a list of sizes")?;
        if dims.is_empty() || dims.len() > 7 {
            return Err(format!("{} axes (voxbox shows 1 to 7)", dims.len()));
        }
        // `vox` may say nan for an axis without a size (the volumes)
        let vox = get("vox").map(numbers).transpose()?.unwrap_or_default();

        let layout: Vec<(usize, bool)> = match get("layout") {
            Some(l) => l
                .split(',')
                .map(|t| {
                    let t = t.trim();
                    let (back, n) = match t.strip_prefix('-') {
                        Some(n) => (true, n),
                        None => (false, t.strip_prefix('+').unwrap_or(t)),
                    };
                    n.parse::<usize>().ok().map(|r| (r, back))
                })
                .collect::<Option<_>>()
                .ok_or("layout is not a list of axis ranks")?,
            None => (0..dims.len()).map(|i| (i, false)).collect(),
        };
        let mut ranks: Vec<usize> = layout.iter().map(|l| l.0).collect();
        ranks.sort_unstable();
        if layout.len() != dims.len() || ranks.iter().enumerate().any(|(i, &r)| i != r) {
            return Err(format!("layout {:?} does not order the {} axes", get("layout").unwrap_or(""), dims.len()));
        }

        let stored = datatype(get("datatype").ok_or("no datatype")?)?;

        let rows: Vec<Vec<f64>> = all("transform").map(numbers).collect::<Result<_, _>>()?;
        let transform = match rows.len() {
            0 => None,
            3 | 4 if rows[..3].iter().all(|r| r.len() == 4) => {
                Some(std::array::from_fn(|r| std::array::from_fn(|c| rows[r][c])))
            }
            _ => return Err("transform is not three rows of four numbers".into()),
        };

        let scaling = match get("scaling").map(numbers).transpose()? {
            Some(v) if v.len() == 2 => Some((v[0], v[1])),
            Some(_) => return Err("scaling is not two numbers (offset, scale)".into()),
            None => None,
        };

        let files: Vec<(String, u64)> = all("file")
            .map(|v| {
                let mut parts = v.split_whitespace();
                let name = parts.next().ok_or("an empty file entry")?.to_string();
                let offset = match parts.next() {
                    Some(o) => o.parse::<u64>().map_err(|_| format!("file offset {o:?} is not a number"))?,
                    None => 0,
                };
                Ok((name, offset))
            })
            .collect::<Result<_, String>>()?;
        if files.is_empty() {
            return Err("no file entry (where the data is)".into());
        }
        Ok(Mif { dims, vox, layout, stored, transform, scaling, files })
    }

    fn nvox(&self) -> Result<usize, String> {
        self.dims.iter().try_fold(1usize, |a, &d| a.checked_mul(d)).ok_or_else(|| "dimensions overflow".into())
    }

    /// Bytes of data on disk.
    fn nbytes(&self) -> Result<usize, String> {
        let n = self.nvox()?;
        match self.stored {
            Stored::Bit => Ok(n.div_ceil(8)),
            Stored::Plain(t, _) => n.checked_mul(t.size()).ok_or_else(|| "dimensions overflow".into()),
        }
    }

    /// The axes in memory order, fastest first.
    fn memory_order(&self) -> Vec<usize> {
        let mut axes: Vec<usize> = (0..self.dims.len()).collect();
        axes.sort_by_key(|&a| self.layout[a].0);
        axes
    }

    /// The NIfTI-shaped header (the bytes being reordered to x fastest, spatial axes stored backwards left as they
    /// are and turned around here).
    fn to_header(&self, fields: Vec<(String, String)>) -> Header {
        let n = self.dims.len();
        let mut dim = [1i64; 8];
        dim[0] = n.max(3) as i64;
        for (i, &d) in self.dims.iter().enumerate() {
            dim[1 + i] = d as i64;
        }
        let size = |i: usize| self.vox.get(i).copied().filter(|v| v.is_finite() && *v > 0.0);
        let mut pixdim = [1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0];
        for (i, p) in pixdim.iter_mut().enumerate().skip(1).take(n.min(7)) {
            *p = size(i - 1).unwrap_or(if i <= 3 { 1.0 } else { 0.0 });
        }
        let (mut srow, sform_code) = match &self.transform {
            Some(t) => {
                let mut s = [[0.0; 4]; 3];
                for r in 0..3 {
                    for c in 0..3 {
                        s[r][c] = t[r][c] * pixdim[1 + c];
                    }
                    s[r][3] = t[r][3];
                }
                (s, 1)
            }
            None => ([[pixdim[1], 0.0, 0.0, 0.0], [0.0, pixdim[2], 0.0, 0.0], [0.0, 0.0, pixdim[3], 0.0]], 0),
        };
        // voxel i of a backwards axis is stored at n - 1 - i: index it as stored, from the far end
        for a in 0..n.min(3) {
            if self.layout[a].1 && self.dims[a] > 1 {
                let far = (self.dims[a] - 1) as f64;
                for row in &mut srow {
                    row[3] += row[a] * far;
                    row[a] = -row[a];
                }
            }
        }
        let (datatype, big_endian) = match self.stored {
            Stored::Bit => (DType::U8, false),
            Stored::Plain(t, big) => (t, big),
        };
        let (scl_inter, scl_slope) = self.scaling.unwrap_or((0.0, 1.0));
        Header {
            version: 0,
            source: Source::Mif,
            big_endian,
            magic: "mrtrix image".into(),
            dim,
            datatype: datatype.code(),
            bitpix: (datatype.size() * 8) as i16,
            pixdim,
            scl_slope,
            scl_inter,
            xyzt_units: if pixdim[4] > 0.0 { 2 | 8 } else { 2 }, // mm (and s)
            descrip: "MRtrix image".into(),
            sform_code,
            qform_code: 0,
            srow,
            fields,
            ..Header::default()
        }
    }
}

/// The header text after its first 4 bytes (`first`): up to and including the `END` line, or the end of the file (a
/// `.mih` may stop there, its data being elsewhere); and whether it ended with `END`.
fn read_header(first: [u8; 4], r: &mut dyn Read) -> Result<(String, bool), String> {
    let mut buf = first.to_vec();
    let mut b = [0u8; 1];
    loop {
        if buf.len() > MAX_HEADER {
            return Err(format!("no END line in the first {MAX_HEADER} bytes"));
        }
        if r.read(&mut b).map_err(|e| e.to_string())? == 0 {
            return Ok((String::from_utf8_lossy(&buf).into_owned(), false));
        }
        buf.push(b[0]);
        if b[0] == b'\n' {
            let line_start = buf[..buf.len() - 1].iter().rposition(|&c| c == b'\n').map_or(0, |i| i + 1);
            let line = String::from_utf8_lossy(&buf[line_start..buf.len() - 1]);
            if line.trim_end_matches('\r') == "END" {
                return Ok((String::from_utf8_lossy(&buf).into_owned(), true));
            }
        }
    }
}

/// The header's `key: value` lines, in order (the first line, `mrtrix image`, and `END` left out).
fn parse_text(text: &str) -> Result<Vec<(String, String)>, String> {
    let mut lines = text.lines().map(|l| l.trim_end_matches('\r'));
    if lines.next() != Some("mrtrix image") {
        return Err("not an MRtrix image (its first line isn't `mrtrix image`)".into());
    }
    Ok(lines
        .take_while(|l| *l != "END")
        .filter_map(|l| {
            let (k, v) = l.split_once(':')?;
            Some((k.trim().to_string(), v.trim().to_string()))
        })
        .collect())
}

/// The fields shown in the header panel: all of them, but `dw_scheme` counted (the gradient panel shows it) and
/// `comments` withheld (they may hold a patient's details).
fn shown(fields: &[(String, String)]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let count = |k: &str| fields.iter().filter(|(n, _)| n == k).count();
    let (mut dw_done, mut comments_done) = (false, false);
    for (k, v) in fields {
        match k.as_str() {
            "dw_scheme" if !dw_done => {
                dw_done = true;
                out.push((k.clone(), format!("{} rows (x, y, z, b; scanner space)", count(k))));
            }
            "comments" if !comments_done => {
                comments_done = true;
                let n = count(k);
                let lines = if n == 1 { "1 line".to_string() } else { format!("{n} lines") };
                out.push((k.clone(), format!("{lines}, not shown (they may hold patient details)")));
            }
            "dw_scheme" | "comments" => {}
            _ => out.push((k.clone(), v.clone())),
        }
    }
    out
}

/// The data file a `.mih` header at `header` names (its first one), if it names one and can be read now (the
/// browser may not have it yet).
pub fn data_file(header: &Path) -> Option<PathBuf> {
    let mut r = crate::vfs::open(header).ok()?;
    let mut first = [0u8; 4];
    r.read_exact(&mut first).ok()?;
    if !sniff(first) {
        return None;
    }
    let fields = parse_text(&read_header(first, &mut r).ok()?.0).ok()?;
    let (name, _) = Mif::from_fields(&fields).ok()?.files.into_iter().find(|(n, _)| n != ".")?;
    Some(data_path(header, &name))
}

/// Unpack bits (most significant first) into 0/1 bytes, `n` of them.
fn unpack_bits(packed: &[u8], n: usize) -> Vec<u8> {
    (0..n).map(|i| (packed[i / 8] >> (7 - i % 8)) & 1).collect()
}

/// Read the rest of an MRtrix image whose first 4 bytes (`first`) were already read from `r` (the file at `path`),
/// and its data (from `r` or the data files).
pub fn read(
    first: [u8; 4],
    mut r: Box<dyn Read + Send>,
    path: &Path,
    counter: &Arc<AtomicU64>,
) -> Result<(Header, Vec<u8>), String> {
    let (text, ended) = read_header(first, &mut r)?;
    let mut consumed = text.len() as u64;
    let fields = parse_text(&text)?;
    let m = Mif::from_fields(&fields)?;
    if !ended && m.files.iter().any(|(n, _)| n == ".") {
        return Err("the header ends without an END line".into());
    }
    let mut h = m.to_header(shown(&fields));
    let nbytes = m.nbytes()?;

    let mut data = Vec::new();
    data.try_reserve_exact(nbytes).map_err(|_| format!("cannot allocate {nbytes} bytes for the voxel data"))?;
    let mut own = Some(r);
    for (name, offset) in &m.files {
        let want = (nbytes - data.len()) as u64;
        if want == 0 {
            break;
        }
        let (mut src, from, skip): (Box<dyn Read + Send>, PathBuf, u64) = if name == "." {
            let src = own.take().ok_or("the image's own file is named twice as a data file")?;
            let skip = offset
                .checked_sub(consumed)
                .ok_or_else(|| format!("the data offset ({offset}) lies inside the header ({consumed} bytes)"))?;
            h.vox_offset = *offset;
            (src, path.to_path_buf(), skip)
        } else {
            let p = data_path(path, name);
            (nifti::open_plain(&p, counter)?, p, *offset)
        };
        let ctx = |e: io::Error| format!("{}: voxel data: {e}", from.display());
        io::copy(&mut (&mut src).take(skip), &mut io::sink()).map_err(ctx)?;
        if name == "." {
            consumed += skip;
        }
        src.take(want).read_to_end(&mut data).map_err(ctx)?;
    }
    if data.len() < nbytes {
        return Err(format!("data ends early: {} of {nbytes} voxel bytes", data.len()));
    }

    if m.stored == Stored::Bit {
        data = unpack_bits(&data, m.nvox()?);
    }
    let elem = DType::from_code(h.datatype).map_or(1, |t| t.size());
    // into NIfTI's order: output axis a is memory position `order[a]`
    let memory = m.memory_order();
    if memory.iter().enumerate().any(|(i, &a)| i != a) {
        let sizes: Vec<usize> = memory.iter().map(|&a| m.dims[a]).collect();
        let order: Vec<usize> = (0..m.dims.len()).map(|a| memory.iter().position(|&x| x == a).unwrap()).collect();
        data = permute(&data, &sizes, &order, elem)?;
    }
    // a backwards axis beyond the spatial ones (volumes stored last to first): put them in order
    for a in 3..m.dims.len() {
        if m.layout[a].1 && m.dims[a] > 1 {
            let block = elem * m.dims[..a].iter().product::<usize>();
            let n = m.dims[a];
            let outer = data.len() / (block * n);
            let mut out = Vec::with_capacity(data.len());
            for o in 0..outer {
                for i in (0..n).rev() {
                    let s = (o * n + i) * block;
                    out.extend_from_slice(&data[s..s + block]);
                }
            }
            data = out;
        }
    }
    Ok((h, data))
}

/// The gradient table in an MRtrix header's `dw_scheme` rows, for an image of `nt` volumes read into `h`; None if
/// it has none. Directions (scanner space) are turned into the voxel axes and stored as a `.bvec` would have them.
pub fn gradients(h: &Header, nt: usize, raw: &[(String, String)], source: &Path) -> Option<Gradients> {
    let rows: Vec<&str> = raw.iter().filter(|(k, _)| k == "dw_scheme").map(|(_, v)| v.as_str()).collect();
    if rows.is_empty() {
        return None;
    }
    let mut errors = Vec::new();
    let table: Vec<Vec<f64>> = match rows.iter().map(|r| numbers(r)).collect::<Result<Vec<_>, _>>() {
        Ok(t) => t,
        Err(e) => {
            errors.push(format!("dw_scheme: {e}"));
            return Some(Gradients { errors, sources: vec![source.to_path_buf()], ..Gradients::default() });
        }
    };
    if table.len() != nt || table.iter().any(|r| r.len() != 4) {
        let cols = table.first().map_or(0, |r| r.len());
        errors.push(format!(
            "dw_scheme has {} rows of {cols} for {nt} volume{}",
            table.len(),
            if nt == 1 { "" } else { "s" }
        ));
        return Some(Gradients { errors, sources: vec![source.to_path_buf()], ..Gradients::default() });
    }
    let bvals: Vec<f64> = table.iter().map(|r| r[3]).collect();
    let dirs: Vec<[f64; 3]> = table.iter().map(|r| [r[0], r[1], r[2]]).collect();
    let bvecs = gradients::world_to_bvecs(&dirs, &h.srow);
    if bvecs.is_none() {
        errors.push("the transform can't be inverted: b-values only".into());
    }
    let mut g = Gradients::new(bvals, bvecs);
    g.sources = vec![source.to_path_buf()];
    g.errors = errors;
    Some(g)
}

/// The raw `key: value` lines of the MRtrix header at `path` (gradients need `dw_scheme`, which the header panel
/// only counts).
pub fn raw_fields(path: &Path) -> Option<Vec<(String, String)>> {
    let (hdr, _) = nifti::resolve(path).ok()?;
    let mut r = nifti::open(&hdr, &Arc::new(AtomicU64::new(0))).ok()?;
    let mut first = [0u8; 4];
    r.read_exact(&mut first).ok()?;
    if !sniff(first) {
        return None;
    }
    parse_text(&read_header(first, &mut r).ok()?.0).ok()
}
