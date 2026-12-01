//! Voxel-to-world affine and the closest canonical (RAS+) view of the voxel grid.
//!
//! The image shown (the base) is never resampled: voxbox permutes and flips voxel axes so canonical axis 0 runs
//! towards Right, 1 towards Anterior and 2 towards Superior (like nibabel's `as_closest_canonical`). Oblique
//! acquisitions are shown in that nearest orientation and flagged. Layers drawn over it are looked up through world
//! coordinates (`canon_to_world`, see `render::layer`), so they may be on any grid.

use super::nifti::Header;

/// Where the affine came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AffineSource {
    Sform,
    Qform,
    Pixdim,
}

impl AffineSource {
    pub fn name(self) -> &'static str {
        match self {
            AffineSource::Sform => "sform",
            AffineSource::Qform => "qform",
            AffineSource::Pixdim => "pixdim",
        }
    }
}

/// Rows of the 3×4 voxel→world (mm) matrix.
pub type Affine = [[f64; 4]; 3];

/// NIfTI quaternion parameters → affine (NIfTI-1 "method 2").
pub fn qform_affine(h: &Header) -> Affine {
    let [b, c, d] = h.quatern;
    let s = b * b + c * c + d * d;
    let (a, b, c, d) = if s > 1.0 {
        let n = s.sqrt();
        (0.0, b / n, c / n, d / n)
    } else {
        ((1.0 - s).sqrt(), b, c, d)
    };
    let r = [
        [a * a + b * b - c * c - d * d, 2.0 * (b * c - a * d), 2.0 * (b * d + a * c)],
        [2.0 * (b * c + a * d), a * a + c * c - b * b - d * d, 2.0 * (c * d - a * b)],
        [2.0 * (b * d - a * c), 2.0 * (c * d + a * b), a * a + d * d - b * b - c * c],
    ];
    let qfac = if h.pixdim[0] < 0.0 { -1.0 } else { 1.0 };
    let sp = [pix(h, 1), pix(h, 2), pix(h, 3) * qfac];
    std::array::from_fn(|i| [r[i][0] * sp[0], r[i][1] * sp[1], r[i][2] * sp[2], h.qoffset[i]])
}

fn pix(h: &Header, i: usize) -> f64 {
    let p = h.pixdim[i].abs();
    if p.is_finite() && p > 0.0 { p } else { 1.0 }
}

fn usable(a: &Affine) -> bool {
    let det = a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1]) - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0])
        + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0]);
    a.iter().flatten().all(|v| v.is_finite()) && det.abs() > 1e-12
}

/// The affine NIfTI says to use: sform if set, else qform, else plain pixdim scaling.
pub fn affine(h: &Header) -> (Affine, AffineSource) {
    if h.sform_code > 0 && usable(&h.srow) {
        return (h.srow, AffineSource::Sform);
    }
    if h.qform_code > 0 {
        let q = qform_affine(h);
        if usable(&q) {
            return (q, AffineSource::Qform);
        }
    }
    let p = [pix(h, 1), pix(h, 2), pix(h, 3)];
    (std::array::from_fn(|i| std::array::from_fn(|j| if i == j { p[i] } else { 0.0 })), AffineSource::Pixdim)
}

/// The canonical (RAS+) view of a voxel grid.
#[derive(Debug, Clone)]
pub struct Canon {
    pub affine: Affine,
    pub source: AffineSource,
    /// For canonical axis c (R, A, S): which voxel axis feeds it…
    pub src: [usize; 3],
    /// …and whether canonical index runs opposite to voxel index.
    pub flip: [bool; 3],
    /// Canonical dimensions and spacing (mm).
    pub dims: [usize; 3],
    pub spacing: [f64; 3],
    /// Voxel-axis orientation codes, e.g. `['L', 'P', 'S']` (where each voxel axis points).
    pub axcodes: [char; 3],
    /// Largest angle (degrees) between a voxel axis and the world axis it was assigned to.
    pub obliquity: f64,
    /// `obliquity` is large enough to matter for display (over 1°): the panes show the nearest-axis view.
    pub oblique: bool,
    /// Linear voxel index = base + Σ c[a] * stride[a] + t * vol_stride.
    stride: [isize; 3],
    base: isize,
    pub vol_stride: usize,
}

const POS: [char; 3] = ['R', 'A', 'S'];
const NEG: [char; 3] = ['L', 'P', 'I'];

impl Canon {
    pub fn new(h: &Header) -> Self {
        let (affine, source) = affine(h);
        let shape = h.shape();
        let vdims = [shape[0], shape[1], shape[2]];
        // Greedy: repeatedly take the largest |entry| among unassigned voxel axes (columns) and world axes (rows).
        let mut world_of = [0usize; 3];
        let mut sign = [1.0f64; 3];
        let (mut used_r, mut used_c) = ([false; 3], [false; 3]);
        for _ in 0..3 {
            let mut best = (0, 0, -1.0);
            for r in 0..3 {
                for c in 0..3 {
                    let v = affine[r][c].abs();
                    if !used_r[r] && !used_c[c] && v > best.2 {
                        best = (r, c, v);
                    }
                }
            }
            let (r, c, _) = best;
            used_r[r] = true;
            used_c[c] = true;
            world_of[c] = r;
            sign[c] = if affine[r][c] < 0.0 { -1.0 } else { 1.0 };
        }
        let col_norm = |c: usize| (0..3).map(|r| affine[r][c] * affine[r][c]).sum::<f64>().sqrt();
        let obliquity = (0..3)
            .map(|c| {
                let n = col_norm(c);
                if n > 0.0 { (affine[world_of[c]][c].abs() / n).clamp(0.0, 1.0).acos().to_degrees() } else { 0.0 }
            })
            .fold(0.0, f64::max);
        let mut src = [0; 3];
        let mut flip = [false; 3];
        for c in 0..3 {
            src[world_of[c]] = c;
            flip[world_of[c]] = sign[c] < 0.0;
        }
        let vstride = [1isize, vdims[0] as isize, (vdims[0] * vdims[1]) as isize];
        let mut stride = [0isize; 3];
        let mut base = 0isize;
        for a in 0..3 {
            let s = vstride[src[a]];
            if flip[a] {
                base += (vdims[src[a]] as isize - 1) * s;
                stride[a] = -s;
            } else {
                stride[a] = s;
            }
        }
        Canon {
            affine,
            source,
            src,
            flip,
            dims: std::array::from_fn(|a| vdims[src[a]]),
            spacing: std::array::from_fn(|a| {
                let n = col_norm(src[a]);
                if n.is_finite() && n > 0.0 { n } else { 1.0 }
            }),
            axcodes: std::array::from_fn(|c| if sign[c] > 0.0 { POS[world_of[c]] } else { NEG[world_of[c]] }),
            obliquity,
            oblique: obliquity > 1.0,
            stride,
            base,
            vol_stride: vdims.iter().product(),
        }
    }

    /// Linear voxel index of canonical position `c` in volume `t`.
    #[inline]
    pub fn index(&self, c: [usize; 3], t: usize) -> usize {
        (self.base + c[0] as isize * self.stride[0] + c[1] as isize * self.stride[1] + c[2] as isize * self.stride[2])
            as usize
            + t * self.vol_stride
    }

    /// Step (in linear index) for +1 along canonical axis `a`.
    #[inline]
    pub fn stride(&self, a: usize) -> isize {
        self.stride[a]
    }

    /// Original voxel indices (i, j, k as stored in the file) of canonical position `c`.
    pub fn voxel(&self, c: [usize; 3]) -> [usize; 3] {
        let mut v = [0; 3];
        for a in 0..3 {
            v[self.src[a]] = if self.flip[a] { self.dims[a] - 1 - c[a] } else { c[a] };
        }
        v
    }

    /// Canonical position of original voxel indices `v` (i, j, k as stored): the inverse of `voxel`. Indices past
    /// the end of an axis are clamped to its last voxel.
    pub fn from_voxel(&self, v: [usize; 3]) -> [usize; 3] {
        std::array::from_fn(|a| {
            let x = v[self.src[a]].min(self.dims[a] - 1);
            if self.flip[a] { self.dims[a] - 1 - x } else { x }
        })
    }

    /// World (scanner/template mm) coordinates of canonical position `c`.
    pub fn world(&self, c: [usize; 3]) -> [f64; 3] {
        let v = self.voxel(c).map(|x| x as f64);
        std::array::from_fn(|r| {
            self.affine[r][0] * v[0] + self.affine[r][1] * v[1] + self.affine[r][2] * v[2] + self.affine[r][3]
        })
    }

    /// World coordinates of a continuous canonical position (`0.0` = centre of voxel 0 along each axis).
    pub fn world_f(&self, c: [f64; 3]) -> [f64; 3] {
        let mut v = [0.0; 3];
        for a in 0..3 {
            v[self.src[a]] = if self.flip[a] { (self.dims[a] - 1) as f64 - c[a] } else { c[a] };
        }
        std::array::from_fn(|r| {
            self.affine[r][0] * v[0] + self.affine[r][1] * v[1] + self.affine[r][2] * v[2] + self.affine[r][3]
        })
    }

    /// Continuous canonical position of a world (mm) point: the inverse of `world_f`. `None` if the affine is
    /// singular. The result may lie outside the volume; see `nearest`.
    pub fn from_world(&self, w: [f64; 3]) -> Option<[f64; 3]> {
        let inv = invert(&self.canon_to_world())?;
        Some(apply(&inv, w))
    }

    /// The affine from continuous canonical positions (`0.0` = centre of voxel 0, as in `world_f`) to world mm.
    pub fn canon_to_world(&self) -> Affine {
        let m = &self.affine;
        let mut out = [[0.0; 4]; 3];
        for r in 0..3 {
            out[r][3] = m[r][3];
            for a in 0..3 {
                let col = m[r][self.src[a]];
                if self.flip[a] {
                    out[r][a] = -col;
                    out[r][3] += col * (self.dims[a] - 1) as f64;
                } else {
                    out[r][a] = col;
                }
            }
        }
        out
    }

    /// Same canonical grid as `other`: equal dimensions and canonical affines within a thousandth of a voxel, so
    /// canonical position `c` is the same place in both (whatever order the voxels are stored in).
    pub fn same_grid(&self, other: &Canon) -> bool {
        if self.dims != other.dims {
            return false;
        }
        let tol = 1e-3 * self.spacing.iter().chain(&other.spacing).copied().fold(f64::INFINITY, f64::min);
        let (a, b) = (self.canon_to_world(), other.canon_to_world());
        a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| (x - y).abs() <= tol)
    }
}

/// `m` applied to point `p`.
pub fn apply(m: &Affine, p: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3])
}

/// The 3×3 part of `m` applied to vector `v` (no translation).
pub fn apply_vec(m: &Affine, v: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|r| m[r][0] * v[0] + m[r][1] * v[1] + m[r][2] * v[2])
}

/// Determinant of the linear (3×3) part: positive for a right-handed voxel grid (e.g. RAS), negative for a mirrored
/// one (e.g. LAS).
pub fn det(m: &Affine) -> f64 {
    m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
}

/// `a ∘ b`: first `b`, then `a`.
pub fn compose(a: &Affine, b: &Affine) -> Affine {
    std::array::from_fn(|r| {
        std::array::from_fn(|c| {
            let lin = a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c];
            if c == 3 { lin + a[r][3] } else { lin }
        })
    })
}

/// Inverse affine; `None` if singular or not finite.
pub fn invert(m: &Affine) -> Option<Affine> {
    let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    if !det.is_finite() || det.abs() < 1e-12 {
        return None;
    }
    // inverse of the 3×3 part by cofactors: inv[i][j] = cofactor[j][i] / det
    let cof = |r: usize, c: usize| {
        let (r0, r1) = ((r + 1) % 3, (r + 2) % 3);
        let (c0, c1) = ((c + 1) % 3, (c + 2) % 3);
        m[r0][c0] * m[r1][c1] - m[r0][c1] * m[r1][c0]
    };
    let lin: [[f64; 3]; 3] = std::array::from_fn(|i| std::array::from_fn(|j| cof(j, i) / det));
    let out = std::array::from_fn(|i| {
        let t = -(lin[i][0] * m[0][3] + lin[i][1] * m[1][3] + lin[i][2] * m[2][3]);
        [lin[i][0], lin[i][1], lin[i][2], t]
    });
    Some(out)
}

impl Canon {
    /// The canonical voxel nearest to a continuous canonical position (rounded, clamped into the volume).
    pub fn nearest(&self, c: [f64; 3]) -> [usize; 3] {
        std::array::from_fn(|a| c[a].round().clamp(0.0, (self.dims[a] - 1) as f64) as usize)
    }

    /// e.g. "LPS".
    pub fn code(&self) -> String {
        self.axcodes.iter().collect()
    }
}
