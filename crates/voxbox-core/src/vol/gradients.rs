//! Diffusion gradient tables: `sub-01_dwi.nii.gz` → `sub-01_dwi.bval` and `sub-01_dwi.bvec` next to it (the FSL
//! text format dcm2niix and BIDS use).
//!
//! A `.bval` file is one row of b-values (s/mm²), one per volume. A `.bvec` file is three rows (x, y, z) with one
//! column per volume, in the image's voxel frame; the transposed layout (one `x y z` line per volume) is read too.
//! Problems are reported in `errors`, never fatal: the image still opens.

use std::path::{Path, PathBuf};

use super::sidecar;

/// b-values up to this count as b0 (scanners often store 5 or so for the unweighted volumes).
pub const B0_MAX: f64 = 50.0;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Gradients {
    /// One b-value per volume; empty if the `.bval` file is missing or unusable.
    pub bvals: Vec<f64>,
    /// One direction per volume, as in the file (voxel frame); None without a usable `.bvec`.
    pub bvecs: Option<Vec<[f64; 3]>>,
    /// For each volume, its index in `shells`.
    pub shell: Vec<usize>,
    /// The shells: (nominal b-value, number of volumes), ascending.
    pub shells: Vec<(u32, usize)>,
    /// Files that were read.
    pub sources: Vec<PathBuf>,
    /// Files that were found but could not be used.
    pub errors: Vec<String>,
}

/// The shell a b-value belongs to: 0 up to `B0_MAX`, else the nearest 100 (scanners jitter the stored values:
/// 1485 … 1505 are all the b = 1500 shell).
pub fn nominal(b: f64) -> u32 {
    if b.is_nan() || b <= B0_MAX { 0 } else { ((b / 100.0).round() * 100.0) as u32 }
}

fn number(s: &str) -> Result<f64, String> {
    s.parse::<f64>().ok().filter(|v| v.is_finite()).ok_or_else(|| format!("not a number: {s:?}"))
}

/// The b-values in a `.bval` file: every number in it, whatever the line layout.
pub fn parse_bvals(text: &str) -> Result<Vec<f64>, String> {
    let v: Vec<f64> = text.split_whitespace().map(number).collect::<Result<_, _>>()?;
    if v.is_empty() { Err("no values".into()) } else { Ok(v) }
}

/// The directions in a `.bvec` file: three rows of n values, or n rows of three.
pub fn parse_bvecs(text: &str) -> Result<Vec<[f64; 3]>, String> {
    let rows: Vec<Vec<f64>> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.split_whitespace().map(number).collect::<Result<Vec<f64>, String>>())
        .collect::<Result<_, _>>()?;
    if rows.is_empty() {
        return Err("no values".into());
    }
    if rows.len() == 3 && rows.iter().all(|r| r.len() == rows[0].len()) {
        return Ok((0..rows[0].len()).map(|i| [rows[0][i], rows[1][i], rows[2][i]]).collect());
    }
    if rows.iter().all(|r| r.len() == 3) {
        return Ok(rows.iter().map(|r| [r[0], r[1], r[2]]).collect());
    }
    Err(format!("expected 3 rows of equal length (or 3 columns), found {} rows", rows.len()))
}

/// A `.bvec` direction in the image's voxel axes. FSL writes directions for a left-handed voxel frame: when the
/// voxel-to-world transform has a positive determinant (e.g. an RAS image) the x component is stored negated, so it
/// is negated back here (as MRtrix's `load_bvecs_bvals` does).
pub fn fsl_to_voxel(v: [f64; 3], det_positive: bool) -> [f64; 3] {
    if det_positive { [-v[0], v[1], v[2]] } else { v }
}

impl Gradients {
    /// A table from parsed values (no files involved).
    pub fn new(bvals: Vec<f64>, bvecs: Option<Vec<[f64; 3]>>) -> Gradients {
        let mut g = Gradients { bvals, bvecs, ..Gradients::default() };
        let mut noms: Vec<u32> = g.bvals.iter().map(|b| nominal(*b)).collect();
        let per_volume = noms.clone();
        noms.sort_unstable();
        noms.dedup();
        g.shell = per_volume.iter().map(|n| noms.binary_search(n).unwrap_or(0)).collect();
        g.shells = noms.iter().map(|n| (*n, per_volume.iter().filter(|p| *p == n).count())).collect();
        g
    }

    /// Whether there are b-values to show.
    pub fn has_bvals(&self) -> bool {
        !self.bvals.is_empty()
    }

    /// Whether volume `t` is unweighted (b0).
    pub fn is_b0(&self, t: usize) -> bool {
        self.bvals.get(t).is_some_and(|b| nominal(*b) == 0)
    }

    /// Largest b-value.
    pub fn bmax(&self) -> f64 {
        self.bvals.iter().copied().fold(0.0, f64::max)
    }

    /// The shells as text: `b0×11 · 200×6 · 1000×50`.
    pub fn shells_label(&self) -> String {
        let parts: Vec<String> =
            self.shells.iter().map(|(b, n)| if *b == 0 { format!("b0×{n}") } else { format!("{b}×{n}") }).collect();
        parts.join(" · ")
    }
}

fn name(p: &Path) -> String {
    p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().to_string())
}

/// The `.bval` and `.bvec` files beside `image` (whether or not they are there).
pub fn files(image: &Path) -> Option<(PathBuf, PathBuf)> {
    let stem = sidecar::stem(image)?;
    let dir = image.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    Some((dir.join(format!("{stem}.bval")), dir.join(format!("{stem}.bvec"))))
}

/// The gradient table of `image` (which has `nt` volumes). None if it has neither a `.bval` nor a `.bvec` file.
pub fn find(image: &Path, nt: usize) -> Option<Gradients> {
    let (bval, bvec) = files(image)?;
    if !crate::vfs::is_file(&bval) && !crate::vfs::is_file(&bvec) {
        return None;
    }
    let mut errors = Vec::new();
    let mut sources = Vec::new();
    // read one file: its values if it parses and has one entry per volume
    let mut read = |p: &Path, what: &str, parse: &dyn Fn(&str) -> Result<usize, String>| -> bool {
        if !crate::vfs::is_file(p) {
            return false;
        }
        match crate::vfs::read_to_string(p).map_err(|e| e.to_string()).and_then(|s| parse(&s)) {
            Ok(n) if n == nt => {
                sources.push(p.to_path_buf());
                true
            }
            Ok(n) => {
                errors.push(format!("{}: {n} {what} for {nt} volume{}", name(p), if nt == 1 { "" } else { "s" }));
                false
            }
            Err(e) => {
                errors.push(format!("{}: {e}", name(p)));
                false
            }
        }
    };
    let bvals = std::cell::RefCell::new(Vec::new());
    let bvecs = std::cell::RefCell::new(Vec::new());
    let has_bvals = read(&bval, "b-values", &|s| {
        *bvals.borrow_mut() = parse_bvals(s)?;
        Ok(bvals.borrow().len())
    });
    let has_bvecs = read(&bvec, "directions", &|s| {
        *bvecs.borrow_mut() = parse_bvecs(s)?;
        Ok(bvecs.borrow().len())
    });
    let mut g =
        Gradients::new(if has_bvals { bvals.into_inner() } else { Vec::new() }, has_bvecs.then(|| bvecs.into_inner()));
    g.sources = sources;
    g.errors = errors;
    Some(g)
}
