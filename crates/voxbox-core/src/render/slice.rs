//! Planes and 2D slice extraction in display orientation.
//!
//! Display conventions (neurological by default: the subject's left on screen left):
//! - Axial, seen from Superior: x = R (L→R), y = A (anterior up).
//! - Coronal, seen from Anterior: x = R (L→R), y = S (superior up).
//! - Sagittal, seen from the Right: x = A (posterior→anterior, nose right), y = S (superior up).
//!
//! Radiological convention mirrors the R axis in axial and coronal.

use crate::vol::Volume;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Plane {
    Axial,
    Coronal,
    Sagittal,
}

impl Plane {
    pub const ALL: [Plane; 3] = [Plane::Axial, Plane::Coronal, Plane::Sagittal];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn title(self) -> &'static str {
        match self {
            Plane::Axial => "Axial",
            Plane::Coronal => "Coronal",
            Plane::Sagittal => "Sagittal",
        }
    }

    /// The side it is seen from.
    pub fn view(self) -> &'static str {
        match self {
            Plane::Axial => "Superior",
            Plane::Coronal => "Anterior",
            Plane::Sagittal => "Right",
        }
    }

    /// Canonical axis this plane slices across (its normal).
    pub fn normal(self) -> usize {
        match self {
            Plane::Axial => 2,
            Plane::Coronal => 1,
            Plane::Sagittal => 0,
        }
    }

    /// Canonical axes along screen x and screen y.
    pub fn axes(self) -> (usize, usize) {
        match self {
            Plane::Axial => (0, 1),
            Plane::Coronal => (0, 2),
            Plane::Sagittal => (1, 2),
        }
    }

    /// Is screen x mirrored relative to the canonical axis?
    pub fn mirror_x(self, radiological: bool) -> bool {
        radiological && self != Plane::Sagittal
    }

    /// Orientation labels: (left, right, top, bottom).
    pub fn labels(self, radiological: bool) -> (char, char, char, char) {
        let (l, r) = match (self, self.mirror_x(radiological)) {
            (Plane::Sagittal, _) => ('P', 'A'),
            (_, false) => ('L', 'R'),
            (_, true) => ('R', 'L'),
        };
        let (t, b) = if self == Plane::Axial { ('A', 'P') } else { ('S', 'I') };
        (l, r, t, b)
    }

    /// Cursor position in slice pixel coordinates (row 0 = top).
    pub fn cursor_xy(self, dims: [usize; 3], c: [usize; 3], radiological: bool) -> (usize, usize) {
        let (ax, ay) = self.axes();
        let x = if self.mirror_x(radiological) { dims[ax] - 1 - c[ax] } else { c[ax] };
        (x, dims[ay] - 1 - c[ay])
    }

    /// Canonical position for slice pixel (x, y), keeping the cursor's coordinate along the normal.
    pub fn from_xy(self, dims: [usize; 3], cursor: [usize; 3], x: usize, y: usize, radiological: bool) -> [usize; 3] {
        let (ax, ay) = self.axes();
        let mut c = cursor;
        c[ax] = if self.mirror_x(radiological) { dims[ax] - 1 - x } else { x };
        c[ay] = dims[ay] - 1 - y;
        c
    }
}

/// A 2D slice ready to draw: `px[y * w + x]`, row 0 at the top.
#[derive(Debug, Clone)]
pub struct Slice {
    pub w: usize,
    pub h: usize,
    /// Voxel size along screen x and y, mm.
    pub sx: f64,
    pub sy: f64,
    pub px: Vec<f32>,
}

/// Extract the slice of `plane` through canonical position `c` in volume `t`.
pub fn extract(vol: &Volume, plane: Plane, c: [usize; 3], t: usize, radiological: bool) -> Slice {
    let canon = &vol.canon;
    let dims = canon.dims;
    let (ax, ay) = plane.axes();
    let (w, h) = (dims[ax], dims[ay]);
    let mirror = plane.mirror_x(radiological);
    let sx = canon.stride(ax);
    let sy = canon.stride(ay);
    // linear index of screen (0, 0): canonical x = 0 (or w-1 if mirrored), y = h-1
    let mut origin = c;
    origin[ax] = if mirror { w - 1 } else { 0 };
    origin[ay] = h - 1;
    let start = canon.index(origin, t.min(vol.nt.saturating_sub(1))) as isize;
    let dx = if mirror { -sx } else { sx };
    let mut px = Vec::with_capacity(w * h);
    for y in 0..h {
        let row = start - y as isize * sy;
        for x in 0..w {
            px.push(vol.value((row + x as isize * dx) as usize));
        }
    }
    Slice { w, h, sx: canon.spacing[ax], sy: canon.spacing[ay], px }
}
