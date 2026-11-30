//! Separable 2D resampling of a slice to an exact output size.
//!
//! Each axis is handled on its own:
//! - Shrinking: exact area averaging. Every output pixel is the overlap-weighted mean of the voxels it covers, so a
//!   fine image doesn't alias into speckle.
//! - Enlarging: linear interpolation between voxel centres (`smooth`), or the voxel under the pixel centre.
//!
//! NaN voxels are left out of the weighted mean (per axis, so at NaN edges a pixel is the mean of row means rather
//! than of all finite voxels); a pixel with no finite input is NaN (drawn as background).

/// Per output sample: the (source index, weight) pairs it mixes, for `m` outputs spanning the continuous source
/// interval `[a, b)` (voxel `i` covers `[i, i + 1)`). Samples that fall outside `[0, n)` get no weights (NaN).
fn weights(n: usize, a: f64, b: f64, m: usize, smooth: bool) -> Vec<Vec<(usize, f32)>> {
    let k = (b - a) / m as f64;
    let nf = n as f64;
    (0..m)
        .map(|o| {
            if k > 1.0 {
                let (lo, hi) = ((a + o as f64 * k).max(0.0), (a + (o + 1) as f64 * k).min(nf));
                let mut w = Vec::with_capacity(k.ceil() as usize + 1);
                if hi > lo {
                    let mut i = lo.floor() as usize;
                    while (i as f64) < hi && i < n {
                        let overlap = (hi.min(i as f64 + 1.0) - lo.max(i as f64)) as f32;
                        if overlap > 0.0 {
                            w.push((i, overlap));
                        }
                        i += 1;
                    }
                }
                w
            } else {
                let x = a + (o as f64 + 0.5) * k; // pixel centre in source coordinates
                if !(0.0..nf).contains(&x) {
                    return vec![];
                }
                if smooth {
                    let u = (x - 0.5).clamp(0.0, nf - 1.0);
                    let i0 = u.floor() as usize;
                    let i1 = (i0 + 1).min(n - 1);
                    let f = (u - i0 as f64) as f32;
                    if i1 == i0 || f == 0.0 { vec![(i0, 1.0)] } else { vec![(i0, 1.0 - f), (i1, f)] }
                } else {
                    vec![((x as usize).min(n - 1), 1.0)]
                }
            }
        })
        .collect()
}

#[inline]
fn mix(w: &[(usize, f32)], get: impl Fn(usize) -> f32) -> f32 {
    let (mut s, mut t) = (0.0f32, 0.0f32);
    for &(i, wt) in w {
        let v = get(i);
        if v.is_finite() {
            s += v * wt;
            t += wt;
        }
    }
    if t > 0.0 { s / t } else { f32::NAN }
}

/// Resample a `w`×`h` row-major image to `ow`×`oh`.
pub fn resample(px: &[f32], w: usize, h: usize, ow: usize, oh: usize, smooth: bool) -> Vec<f32> {
    resample_region(px, w, h, (0.0, w as f64, 0.0, h as f64), ow, oh, smooth)
}

/// Resample the continuous source rectangle `x0..x1 × y0..y1` (voxel units; it may extend past the image, which
/// comes out as NaN) of a `w`×`h` row-major image to `ow`×`oh`.
pub fn resample_region(
    px: &[f32],
    w: usize,
    h: usize,
    (x0, x1, y0, y1): (f64, f64, f64, f64),
    ow: usize,
    oh: usize,
    smooth: bool,
) -> Vec<f32> {
    if w == 0 || h == 0 || ow == 0 || oh == 0 || x1 <= x0 || y1 <= y0 {
        return vec![f32::NAN; ow * oh];
    }
    let wx = weights(w, x0, x1, ow, smooth);
    let wy = weights(h, y0, y1, oh, smooth);
    // rows first (w -> ow), only for the rows the columns pass will read; then columns (h -> oh)
    let mut needed = vec![false; h];
    for wt in &wy {
        for &(i, _) in wt {
            needed[i] = true;
        }
    }
    let mut tmp = vec![f32::NAN; ow * h];
    for y in (0..h).filter(|&y| needed[y]) {
        let row = &px[y * w..(y + 1) * w];
        for (x, wt) in wx.iter().enumerate() {
            tmp[y * ow + x] = mix(wt, |i| row[i]);
        }
    }
    let mut out = vec![0.0f32; ow * oh];
    for (y, wt) in wy.iter().enumerate() {
        for x in 0..ow {
            out[y * ow + x] = mix(wt, |i| tmp[i * ow + x]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shrink_is_an_area_mean() {
        // 1×6 -> 1×4: footprints of 1.5 voxels
        let v = resample(&[0., 6., 12., 18., 24., 30.], 6, 1, 4, 1, true);
        let want = [(0. + 6. * 0.5) / 1.5, (6. * 0.5 + 12.) / 1.5, (18. + 24. * 0.5) / 1.5, (24. * 0.5 + 30.) / 1.5];
        for (a, b) in v.iter().zip(want) {
            assert!((a - b).abs() < 1e-4, "{v:?}");
        }
    }

    #[test]
    fn enlarge_linear_and_nearest() {
        let src = [0.0, 10.0];
        let lin = resample(&src, 2, 1, 4, 1, true);
        assert_eq!(lin, vec![0.0, 2.5, 7.5, 10.0]);
        let near = resample(&src, 2, 1, 4, 1, false);
        assert_eq!(near, vec![0.0, 0.0, 10.0, 10.0]);
    }

    #[test]
    fn regions_crop_and_pad() {
        // 4×1 ramp: the middle two voxels, enlarged 2×
        let src = [0.0, 10.0, 20.0, 30.0];
        let mid = resample_region(&src, 4, 1, (1.0, 3.0, 0.0, 1.0), 4, 1, false);
        assert_eq!(mid, vec![10.0, 10.0, 20.0, 20.0]);
        let lin = resample_region(&src, 4, 1, (1.0, 3.0, 0.0, 1.0), 4, 1, true);
        assert_eq!(lin, vec![7.5, 12.5, 17.5, 22.5]);
        // a region hanging off both ends: outside is NaN
        let pad = resample_region(&src, 4, 1, (-2.0, 6.0, 0.0, 1.0), 8, 1, false);
        assert!(pad[0].is_nan() && pad[1].is_nan() && pad[6].is_nan() && pad[7].is_nan());
        assert_eq!(&pad[2..6], &[0.0, 10.0, 20.0, 30.0]);
        // shrinking a partly-outside region averages only the inside part
        let half = resample_region(&src, 4, 1, (-2.0, 2.0, 0.0, 1.0), 1, 1, true);
        assert_eq!(half, vec![5.0]);
    }

    #[test]
    fn identity_and_nan() {
        let src = [1.0, f32::NAN, 3.0, 4.0];
        let same = resample(&src, 2, 2, 2, 2, true);
        assert_eq!(same[0], 1.0);
        assert!(same[1].is_nan());
        // shrinking skips NaN instead of spreading it: rows give 1 and 3.5, then their mean
        let one = resample(&src, 2, 2, 1, 1, true);
        assert_eq!(one[0], 2.25);
    }
}
