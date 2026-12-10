//! A loaded image: header, native-endian voxel bytes, canonical orientation and a display range.
//!
//! Voxels stay in their stored datatype; values are decoded (and scaled by `scl_slope`/`scl_inter`) one at a time
//! when a slice is drawn, so a long 4D series costs its on-disk size in memory, not 4 bytes per voxel.

pub mod dicom;
pub mod gradients;
pub mod mgh;
pub mod mif;
pub mod nifti;
pub mod nrrd;
pub mod orient;
pub mod sidecar;
pub mod synth;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

pub use nifti::{DType, Header, Source};
pub use orient::Canon;

/// Display range: these percentiles of the non-zero voxels (zero is usually background, which would otherwise drag
/// the upper percentile into the tissue and saturate it).
pub const DISPLAY_PCT: [f64; 2] = [0.02, 0.995];

/// `DISPLAY_PCT` as text, e.g. `p2–p99.5`.
pub fn display_pct_label() -> String {
    format!("p{}–p{}", DISPLAY_PCT[0] * 100.0, DISPLAY_PCT[1] * 100.0)
}

/// Percentiles of the non-zero voxels a `Histogram` spans.
pub const HIST_PCT: [f64; 2] = [0.005, 0.999];
/// Bins of a `Histogram` (fine: the window box sums them into its columns).
pub const HIST_BINS: usize = 1024;

/// Counts of a volume's values in `bins.len()` equal bins over `axis` (lo, hi).
#[derive(Debug, Clone, PartialEq)]
pub struct Histogram {
    pub axis: (f32, f32),
    pub bins: Vec<u32>,
}

impl Histogram {
    /// The count of values in [a, b): the bins whose centres fall there.
    pub fn count(&self, a: f32, b: f32) -> u32 {
        let (lo, hi) = self.axis;
        let n = self.bins.len();
        let w = (hi - lo) / n as f32;
        // bin i's centre is lo + (i + 0.5) w
        let first = ((a - lo) / w - 0.5).ceil().max(0.0);
        let end = ((b - lo) / w - 0.5).ceil().min(n as f32);
        if first.is_nan() || end.is_nan() || first >= end {
            return 0;
        }
        self.bins[first as usize..end as usize].iter().sum()
    }
}

pub struct Volume {
    pub path: PathBuf,
    pub hdr: Header,
    pub dtype: DType,
    pub canon: Canon,
    /// Number of volumes: product of dim[4..=7] (time, and any further dimensions, flattened).
    pub nt: usize,
    data: Vec<u8>,
    size: usize,
    slope: f64,
    inter: f64,
    /// Robust display range: `DISPLAY_PCT` of volume 0's non-zero voxels, falling back to min–max.
    pub range: (f32, f32),
    /// Min and max of volume 0.
    pub minmax: (f32, f32),
    /// JSON sidecar(s) next to (or inherited by) the image.
    pub sidecar: Option<sidecar::Sidecar>,
    /// Diffusion gradient table (`.bval` / `.bvec` next to the image).
    pub gradients: Option<gradients::Gradients>,
}

/// The files besides the image itself that opening `image` reads, among those there: its sidecars and gradient
/// tables. (The browser fetches them first, as reading them can't wait there; `nifti::resolve` gives the image's
/// own files.)
/// The image's own files, which opening it reads: one file, a `.hdr` and its `.img`, a `.nhdr` or `.mih` and its data
/// file (once the header can be read), or a DICOM series' folder (the files there that could be DICOM).
pub fn files(image: &Path) -> Vec<PathBuf> {
    if dicom::is_dicom(image) {
        return dicom::folder_files(image);
    }
    match nifti::resolve(image) {
        Ok((h, img)) => [Some(h), img].into_iter().flatten().collect(),
        Err(_) => vec![image.to_path_buf()],
    }
}

pub fn companions(image: &Path) -> Vec<PathBuf> {
    let mut out = sidecar::files(image);
    if let Some((bval, bvec)) = gradients::files(image) {
        out.extend([bval, bvec].into_iter().filter(|p| crate::vfs::is_file(p)));
    }
    out
}

impl Volume {
    /// Read and prepare a file. `counter` accumulates on-disk bytes read (for a progress bar).
    pub fn open(path: &Path, counter: &Arc<AtomicU64>) -> Result<Volume, String> {
        if dicom::is_dicom(path) {
            let s = dicom::read(path, counter)?;
            let mut v = Self::from_parts(path.to_path_buf(), s.header, s.data)?;
            v.gradients = s.gradients;
            return Ok(v);
        }
        let (hdr, data) = nifti::read(path, counter)?;
        let mut v = Self::from_parts(path.to_path_buf(), hdr, data)?;
        v.sidecar = sidecar::find(path);
        // `.bval` / `.bvec` files beside the image win over a NRRD's or MRtrix image's own table
        v.gradients = gradients::find(path, v.nt).or_else(|| match v.hdr.source {
            Source::Nrrd => nrrd::gradients(&v.hdr, v.nt, path),
            Source::Mif => mif::gradients(&v.hdr, v.nt, &mif::raw_fields(path)?, path),
            _ => None,
        });
        Ok(v)
    }

    pub fn from_parts(path: PathBuf, hdr: Header, mut data: Vec<u8>) -> Result<Volume, String> {
        let dtype = DType::from_code(hdr.datatype).ok_or_else(|| format!("unsupported datatype {}", hdr.datatype))?;
        nifti::to_native(&mut data, dtype, hdr.big_endian);
        let canon = Canon::new(&hdr);
        let shape = hdr.shape();
        let (slope, inter) = if dtype.is_color() || hdr.scl_slope == 0.0 || !hdr.scl_slope.is_finite() {
            (1.0, 0.0)
        } else {
            (hdr.scl_slope, if hdr.scl_inter.is_finite() { hdr.scl_inter } else { 0.0 })
        };
        let mut v = Volume {
            path,
            nt: shape[3..].iter().product(),
            hdr,
            dtype,
            canon,
            size: dtype.size(),
            data,
            slope,
            inter,
            range: (0.0, 1.0),
            minmax: (0.0, 1.0),
            sidecar: None,
            gradients: None,
        };
        let (minmax, range) = v.stats(0);
        v.minmax = minmax;
        v.range = range;
        Ok(v)
    }

    /// Scaled value of the voxel at linear index `idx` (NaN-safe: callers treat NaN as background).
    #[inline]
    pub fn value(&self, idx: usize) -> f32 {
        let o = idx * self.size;
        let d = &self.data[o..o + self.size];
        let raw = match self.dtype {
            DType::U8 => d[0] as f64,
            DType::I8 => d[0] as i8 as f64,
            DType::I16 => i16::from_ne_bytes([d[0], d[1]]) as f64,
            DType::U16 => u16::from_ne_bytes([d[0], d[1]]) as f64,
            DType::I32 => i32::from_ne_bytes(d.try_into().unwrap()) as f64,
            DType::U32 => u32::from_ne_bytes(d.try_into().unwrap()) as f64,
            DType::I64 => i64::from_ne_bytes(d.try_into().unwrap()) as f64,
            DType::U64 => u64::from_ne_bytes(d.try_into().unwrap()) as f64,
            DType::F32 => f32::from_ne_bytes(d.try_into().unwrap()) as f64,
            DType::F64 => f64::from_ne_bytes(d.try_into().unwrap()),
            DType::C64 => {
                let re = f32::from_ne_bytes(d[..4].try_into().unwrap()) as f64;
                let im = f32::from_ne_bytes(d[4..].try_into().unwrap()) as f64;
                re.hypot(im)
            }
            DType::C128 => {
                let re = f64::from_ne_bytes(d[..8].try_into().unwrap());
                let im = f64::from_ne_bytes(d[8..].try_into().unwrap());
                re.hypot(im)
            }
            DType::Rgb24 | DType::Rgba32 => 0.299 * d[0] as f64 + 0.587 * d[1] as f64 + 0.114 * d[2] as f64,
        };
        (raw * self.slope + self.inter) as f32
    }

    /// Value at canonical position `c` in volume `t`.
    pub fn at(&self, c: [usize; 3], t: usize) -> f32 {
        self.value(self.canon.index(c, t))
    }

    /// Volume `t`'s diffusion direction as a unit vector in the displayed (canonical) axes, the ones the panes show:
    /// the file's voxel-frame vector (FSL convention undone) permuted and flipped like the image. Not rotated by
    /// any obliquity: the panes show the voxel grid. None for b0 volumes, without directions, or for a zero vector.
    pub fn gradient_canon(&self, t: usize) -> Option<[f64; 3]> {
        let g = self.gradients.as_ref()?;
        if g.has_bvals() && g.is_b0(t) {
            return None;
        }
        let v = *g.bvecs.as_ref()?.get(t)?;
        let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if n.is_nan() || n <= 1e-6 {
            return None;
        }
        let v = gradients::fsl_to_voxel(v, orient::det(&self.canon.affine) > 0.0);
        let c = &self.canon;
        Some(std::array::from_fn(|a| v[c.src[a]] / n * if c.flip[a] { -1.0 } else { 1.0 }))
    }

    /// Values at canonical position `c` in every volume (the voxel's time series).
    pub fn series(&self, c: [usize; 3]) -> Vec<f32> {
        (0..self.nt).map(|t| self.at(c, t)).collect()
    }

    /// A strided sample (at most ~1M voxels) of the finite values of volume `t`, optionally without exact zeros.
    fn sample(&self, t: usize, nonzero: bool) -> Vec<f32> {
        self.sample_max(t, nonzero, 1_000_000)
    }

    /// The same, of at most ~`max` voxels.
    fn sample_max(&self, t: usize, nonzero: bool, max: usize) -> Vec<f32> {
        let n = self.canon.vol_stride;
        let step = (n / max.max(1)).max(1);
        let base = t * n;
        (0..n)
            .step_by(step)
            .map(|i| self.value(base + i))
            .filter(|v| v.is_finite() && !(nonzero && *v == 0.0))
            .collect()
    }

    /// Percentiles (0..=1) of volume `t`, optionally ignoring exact zeros (masked background). Empty if no values.
    pub fn percentiles(&self, t: usize, ps: &[f64], nonzero: bool) -> Vec<f32> {
        let mut s = self.sample(t, nonzero);
        if s.is_empty() {
            return vec![];
        }
        ps.iter()
            .map(|p| {
                let k = ((s.len() - 1) as f64 * p.clamp(0.0, 1.0)).round() as usize;
                *s.select_nth_unstable_by(k, f32::total_cmp).1
            })
            .collect()
    }

    /// ((min, max), display range) of volume `t`.
    pub fn stats(&self, t: usize) -> ((f32, f32), (f32, f32)) {
        let all = self.percentiles(t, &[0.0, 1.0], false);
        let [min, max] = all[..] else { return ((0.0, 1.0), (0.0, 1.0)) };
        let nz = self.percentiles(t, &DISPLAY_PCT, true);
        let range = match nz[..] {
            [lo, hi] if hi > lo => (lo.min(0.0).max(min), hi),
            _ if max > min => (min, max),
            _ => (min, min + 1.0),
        };
        ((min, max), range)
    }

    /// Default window for this image shown as an overlay: `DISPLAY_PCT` of the positive voxels of volume `t` (of
    /// the non-zero ones if none is positive), *not* widened down to 0 as `range` is. An overlay's zeros, and
    /// values below the window, are transparent: with `lo` at 0 a one-sided map would start its colour scale at the
    /// background, and with `lo` in a negative tail (a signed z-map) half the brain would be painted dark.
    pub fn overlay_range(&self, t: usize) -> (f32, f32) {
        let all = self.sample(t, true);
        let pos: Vec<f32> = all.iter().copied().filter(|v| *v > 0.0).collect();
        let mut s = if pos.is_empty() { all } else { pos };
        if s.is_empty() {
            return self.range;
        }
        let mut pct = |p: f64| {
            let k = ((s.len() - 1) as f64 * p).round() as usize;
            *s.select_nth_unstable_by(k, f32::total_cmp).1
        };
        let (lo, hi) = (pct(DISPLAY_PCT[0]), pct(DISPLAY_PCT[1]));
        if hi > lo { (lo, hi) } else { (lo - 1.0, lo) }
    }

    /// The distribution of volume `t`'s non-zero values (zero is usually background, and would dwarf the rest):
    /// `HIST_BINS` counts over its `HIST_PCT` percentiles, so a few outliers don't squash it into one column. None
    /// when every voxel is zero (or not finite).
    pub fn histogram(&self, t: usize) -> Option<Histogram> {
        // a quarter of the display range's sample: plenty for a few dozen columns, and quick enough to redo for each
        // volume of a series as it is stepped through
        let mut s = self.sample_max(t, true, 250_000);
        if s.is_empty() {
            return None;
        }
        let mut pct = |p: f64| {
            let k = ((s.len() - 1) as f64 * p).round() as usize;
            *s.select_nth_unstable_by(k, f32::total_cmp).1
        };
        let (mut lo, mut hi) = (pct(HIST_PCT[0]), pct(HIST_PCT[1]));
        if hi <= lo {
            // nearly constant: the whole range, or a unit around the one value
            let (a, b) = (pct(0.0), pct(1.0));
            (lo, hi) = if b > a { (a, b) } else { (a - 1.0, a + 1.0) };
        }
        let mut bins = vec![0u32; HIST_BINS];
        let k = HIST_BINS as f32 / (hi - lo);
        for v in s {
            if (lo..=hi).contains(&v) {
                bins[(((v - lo) * k) as usize).min(HIST_BINS - 1)] += 1;
            }
        }
        Some(Histogram { axis: (lo, hi), bins })
    }

    /// File name for titles.
    pub fn name(&self) -> String {
        self.path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
    }

    /// Voxel data size in bytes.
    pub fn bytes(&self) -> usize {
        self.data.len()
    }

    /// Repetition time in seconds: the sidecar's `RepetitionTime`, else `pixdim[4]` when its unit is a time.
    pub fn tr_seconds(&self) -> Option<f64> {
        if let Some(tr) = self.sidecar.as_ref().and_then(|s| s.tr()).filter(|t| *t > 0.0 && t.is_finite()) {
            return Some(tr);
        }
        let p = self.hdr.pixdim[4];
        let scale = match self.hdr.time_unit() {
            "s" => 1.0,
            "ms" => 1e-3,
            "µs" => 1e-6,
            _ => return None,
        };
        (p > 0.0 && p.is_finite()).then_some(p * scale)
    }
}

/// Summary of a time series (finite values only).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SeriesStats {
    pub mean: f64,
    /// Sample standard deviation (n − 1); 0 for a single value.
    pub sd: f64,
    pub min: f64,
    pub max: f64,
    /// Number of finite values.
    pub n: usize,
}

impl SeriesStats {
    /// Temporal SNR: mean / sd, if the series varies at all.
    pub fn tsnr(&self) -> Option<f64> {
        (self.sd > 0.0).then(|| self.mean / self.sd)
    }
}

/// Mean, SD, min and max of the finite values; None if there are none.
pub fn series_stats(s: &[f32]) -> Option<SeriesStats> {
    let vals: Vec<f64> = s.iter().filter(|v| v.is_finite()).map(|v| *v as f64).collect();
    let n = vals.len();
    if n == 0 {
        return None;
    }
    let mean = vals.iter().sum::<f64>() / n as f64;
    let sd = if n > 1 { (vals.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (n - 1) as f64).sqrt() } else { 0.0 };
    let min = vals.iter().copied().fold(f64::INFINITY, f64::min);
    let max = vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    Some(SeriesStats { mean, sd, min, max, n })
}
