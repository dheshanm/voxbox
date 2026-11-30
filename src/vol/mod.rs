//! A loaded image: header, native-endian voxel bytes, canonical orientation and a display range.
//!
//! Voxels stay in their stored datatype; values are decoded (and scaled by `scl_slope`/`scl_inter`) one at a time
//! when a slice is drawn, so a long 4D series costs its on-disk size in memory, not 4 bytes per voxel.

pub mod nifti;
pub mod orient;
pub mod sidecar;
pub mod synth;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

pub use nifti::{DType, Header};
pub use orient::Canon;

/// Display range: these percentiles of the non-zero voxels (zero is usually background, which would otherwise drag
/// the upper percentile into the tissue and saturate it).
pub const DISPLAY_PCT: [f64; 2] = [0.02, 0.995];

/// `DISPLAY_PCT` as text, e.g. `p2–p99.5`.
pub fn display_pct_label() -> String {
    format!("p{}–p{}", DISPLAY_PCT[0] * 100.0, DISPLAY_PCT[1] * 100.0)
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
}

impl Volume {
    /// Read and prepare a file. `counter` accumulates on-disk bytes read (for a progress bar).
    pub fn open(path: &Path, counter: &Arc<AtomicU64>) -> Result<Volume, String> {
        let (hdr, data) = nifti::read(path, counter)?;
        let mut v = Self::from_parts(path.to_path_buf(), hdr, data)?;
        v.sidecar = sidecar::find(path);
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

    /// A strided sample (at most ~1M voxels) of the finite values of volume `t`, optionally without exact zeros.
    fn sample(&self, t: usize, nonzero: bool) -> Vec<f32> {
        let n = self.canon.vol_stride;
        let step = (n / 1_000_000).max(1);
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

    /// File name for titles.
    pub fn name(&self) -> String {
        self.path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
    }

    /// Voxel data size in bytes.
    pub fn bytes(&self) -> usize {
        self.data.len()
    }
}
