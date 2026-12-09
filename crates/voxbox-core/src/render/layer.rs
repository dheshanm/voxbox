//! Layers: further images drawn over the base image (statistical maps, masks, segmentations).
//!
//! The base image defines the panes: its canonical voxel grid is what the slices, zoom and cursor are in, and it is
//! never resampled. A layer is looked up through world (mm) coordinates, so it may have any grid, resolution or
//! storage order. Each canvas pixel is mapped to the base's canonical position under it, then through the two
//! affines to the layer's voxel there (nearest neighbour; trilinear for scalar layers with `smooth`).
//!
//! When a layer has the same grid as the base, it is sampled exactly like the base itself, so a copy of the base
//! drawn as a layer reproduces it pixel for pixel.

use std::path::{Path, PathBuf};

use super::Plane;
use super::cmap::{Colormap, Window};
use super::resample::resample_region;
use super::slice;
use super::view::Region;
use crate::vol::Volume;
use crate::vol::orient::{Affine, apply, apply_vec, compose, invert};

/// How a layer is coloured.
#[derive(Debug, Clone)]
pub enum Style {
    /// Continuous values through a colour map. NaN, 0 and values below `window.lo` are transparent.
    Scalar { window: Window, cmap: Colormap, opacity: f32 },
    /// Integer labels through a lookup table; 0 is transparent. `outline` draws only the label boundaries.
    Labels { lut: Lut, opacity: f32, outline: bool },
}

impl Style {
    pub fn opacity(&self) -> f32 {
        match self {
            Style::Scalar { opacity, .. } | Style::Labels { opacity, .. } => *opacity,
        }
    }

    pub fn set_opacity(&mut self, o: f32) {
        match self {
            Style::Scalar { opacity, .. } | Style::Labels { opacity, .. } => *opacity = o.clamp(0.0, 1.0),
        }
    }

    pub fn is_labels(&self) -> bool {
        matches!(self, Style::Labels { .. })
    }
}

/// Which volume of a 4D layer is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerT {
    /// The base's volume when the layer has as many volumes as the base, else the first.
    Follow,
    Fixed(usize),
}

pub struct Layer {
    pub vol: Box<Volume>,
    pub style: Style,
    pub visible: bool,
    pub t: LayerT,
}

impl Layer {
    /// A scalar layer with the default look: `hot`, the layer's own non-zero range, opaque.
    pub fn scalar(vol: Box<Volume>) -> Layer {
        let (lo, hi) = vol.overlay_range(0);
        Layer {
            vol,
            style: Style::Scalar { window: Window { lo, hi }, cmap: Colormap::Hot, opacity: 1.0 },
            visible: true,
            t: LayerT::Follow,
        }
    }

    /// A label layer with the default look: 60% opaque, filled.
    pub fn labels(vol: Box<Volume>, lut: Lut) -> Layer {
        Layer { vol, style: Style::Labels { lut, opacity: 0.6, outline: false }, visible: true, t: LayerT::Follow }
    }

    pub fn name(&self) -> String {
        self.vol.name()
    }

    /// The layer's volume shown alongside base volume `t` of a base with `base_nt` volumes.
    pub fn volume_index(&self, t: usize, base_nt: usize) -> usize {
        let last = self.vol.nt.saturating_sub(1);
        match self.t {
            LayerT::Follow if self.vol.nt == base_nt => t.min(last),
            LayerT::Follow => 0,
            LayerT::Fixed(n) => n.min(last),
        }
    }

    /// Grid relative to the base, for the panel: "same grid", or how it is resampled.
    pub fn grid_note(&self, base: &Volume) -> String {
        if self.vol.canon.same_grid(&base.canon) {
            "same grid as the base".into()
        } else {
            let sp = self.vol.canon.spacing.map(crate::ui::panes::num).join("×");
            let how = if self.style.is_labels() { "nearest" } else { "nearest / trilinear with s" };
            format!("resampled ({how}) from {sp} mm")
        }
    }

    /// Warnings about this layer over `base`: no overlap, or a different coordinate space.
    pub fn notes(&self, base: &Volume) -> Vec<String> {
        let mut out = Vec::new();
        let (a, b) = (world_box(&self.vol), world_box(base));
        if (0..3).any(|i| a.1[i] < b.0[i] || b.1[i] < a.0[i]) {
            out.push("does not overlap the base image".into());
        }
        // scanner (1) and aligned-to-another-scan (2) are both the subject's native space: registered outputs often
        // carry 2 over a base with 1. Warn only for template spaces that differ from the base's.
        let space = |v: &Volume| match if v.hdr.sform_code > 0 { v.hdr.sform_code } else { v.hdr.qform_code } {
            2 => 1,
            c => c,
        };
        let (sl, sb) = (space(&self.vol), space(base));
        if sl > 0 && sb > 0 && sl != sb {
            out.push(format!("space differs: {} vs {} (base)", space_name(sl), space_name(sb)));
        }
        out
    }
}

/// What kind of layer a file should become.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Scalar,
    Labels,
    /// Labels if the image looks like a label map (`looks_like_labels`), else scalar.
    Auto,
}

/// A layer to load: the file and how to show it (unset options keep the defaults).
#[derive(Debug, Clone, PartialEq)]
pub struct LayerSpec {
    pub path: PathBuf,
    pub kind: Kind,
    pub cmap: Option<Colormap>,
    pub window: Option<(f32, f32)>,
    pub opacity: Option<f32>,
    pub vol: Option<usize>,
    pub lut: Option<PathBuf>,
    pub outline: bool,
}

impl LayerSpec {
    pub fn new(path: PathBuf, kind: Kind) -> Self {
        LayerSpec { path, kind, cmap: None, window: None, opacity: None, vol: None, lut: None, outline: false }
    }

    /// Parse `FILE[:key=value,...]`, as given to `--overlay` (`kind` Scalar) or `--labels` (`kind` Labels).
    /// Keys: `cmap`, `lo`, `hi`, `opacity`, `vol` for overlays; `lut`, `opacity`, `outline`, `vol` for labels.
    /// The options part is recognised only after the last `:` and only when it parses as options, so paths with
    /// colons still work.
    pub fn parse(s: &str, kind: Kind) -> Result<LayerSpec, String> {
        if let Some((path, opts)) = s.rsplit_once(':')
            && !path.is_empty()
            && let Ok(spec) = Self::with_options(path, opts, kind)
        {
            return Ok(spec);
        }
        // no options part: but a typo in one should be reported, not taken as part of the file name
        if let Some((path, opts)) = s.rsplit_once(':')
            && !path.is_empty()
            && opts.contains('=')
        {
            return Self::with_options(path, opts, kind);
        }
        Ok(LayerSpec::new(PathBuf::from(s), kind))
    }

    fn with_options(path: &str, opts: &str, kind: Kind) -> Result<LayerSpec, String> {
        let mut spec = LayerSpec::new(PathBuf::from(path), kind);
        let (mut lo, mut hi) = (None, None);
        let num =
            |k: &str, v: &str| v.parse::<f32>().ok().filter(|x| x.is_finite()).ok_or(format!("{k}={v}: not a number"));
        for opt in opts.split(',').map(str::trim).filter(|o| !o.is_empty()) {
            let (k, v) = opt.split_once('=').unwrap_or((opt, ""));
            match (k, kind) {
                ("outline", Kind::Labels) if v.is_empty() => spec.outline = true,
                ("opacity", _) => {
                    let o = num(k, v)?;
                    // 0–1, or a percentage
                    spec.opacity = Some(if o > 1.0 { o / 100.0 } else { o }.clamp(0.0, 1.0));
                }
                ("vol", _) => spec.vol = Some(v.parse().map_err(|_| format!("vol={v}: not a volume index"))?),
                ("lut", Kind::Labels) if !v.is_empty() => spec.lut = Some(PathBuf::from(v)),
                ("cmap", Kind::Scalar) => {
                    spec.cmap = Some(Colormap::ALL.into_iter().find(|c| c.name() == v).ok_or_else(|| {
                        let names: Vec<_> = Colormap::ALL.iter().map(|c| c.name()).collect();
                        format!("cmap={v}: one of {}", names.join(", "))
                    })?)
                }
                ("lo", Kind::Scalar) => lo = Some(num(k, v)?),
                ("hi", Kind::Scalar) => hi = Some(num(k, v)?),
                _ => return Err(format!("unknown option '{opt}'")),
            }
        }
        if lo.is_some() || hi.is_some() {
            spec.window = Some((lo.unwrap_or(f32::NAN), hi.unwrap_or(f32::NAN)));
        }
        Ok(spec)
    }

    /// The colour table this layer is drawn with, if it turns out to be a label map: `lut=`, else (`freesurfer`:
    /// FreeSurfer's `FreeSurferColorLUT.txt`, `freesurfer_table`) FreeSurfer's for an image with a FreeSurfer name
    /// (`aseg`, `aparc`, `wmparc`, `synthseg`). None: generated colours. (The browser reads it before the image is
    /// loaded.)
    pub fn table(&self, freesurfer: Option<&Path>) -> Option<PathBuf> {
        if self.lut.is_some() {
            return self.lut.clone();
        }
        let name = self.path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        let fs_like = ["aseg", "aparc", "wmparc", "synthseg"].iter().any(|k| name.contains(k));
        freesurfer.filter(|_| fs_like && self.kind != Kind::Scalar).map(Path::to_path_buf)
    }

    /// The layer for a loaded volume; `freesurfer`: FreeSurfer's colour table, for FreeSurfer label maps without
    /// `lut=` (`table`). A `lut=` that can't be read is an error; FreeSurfer's, generated colours instead.
    pub fn build(&self, vol: Box<Volume>, freesurfer: Option<&Path>) -> Result<Layer, String> {
        let labels = match self.kind {
            Kind::Labels => true,
            Kind::Scalar => false,
            Kind::Auto => looks_like_labels(&vol),
        };
        let mut layer = if labels {
            let lut = match (&self.lut, self.table(freesurfer)) {
                (Some(p), _) => Lut::read(p)?,
                (None, Some(p)) => Lut::read(&p).unwrap_or_else(|e| {
                    tracing::warn!("{e}: generated colours instead");
                    Lut::default()
                }),
                (None, None) => Lut::default(),
            };
            let mut l = Layer::labels(vol, lut);
            if let Style::Labels { outline, .. } = &mut l.style {
                *outline = self.outline;
            }
            l
        } else {
            let mut l = Layer::scalar(vol);
            if let Style::Scalar { window, cmap, .. } = &mut l.style {
                if let Some(c) = self.cmap {
                    *cmap = c;
                }
                if let Some((lo, hi)) = self.window {
                    // an unset end keeps the automatic one
                    let lo = if lo.is_nan() { window.lo } else { lo };
                    let hi = if hi.is_nan() { window.hi.max(lo) } else { hi };
                    if hi < lo {
                        return Err(format!("{}: lo {lo} is above hi {hi}", self.path.display()));
                    }
                    *window = Window { lo, hi };
                }
            }
            l
        };
        if let Some(o) = self.opacity {
            layer.style.set_opacity(o);
        }
        if let Some(n) = self.vol {
            layer.t = LayerT::Fixed(n);
        }
        Ok(layer)
    }
}

/// World bounding box (min, max corners, mm) of a volume's voxel centres.
fn world_box(v: &Volume) -> ([f64; 3], [f64; 3]) {
    let d = v.canon.dims;
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for i in 0..8 {
        let c = std::array::from_fn(|a| if i >> a & 1 == 1 { (d[a] - 1) as f64 } else { 0.0 });
        let w = v.canon.world_f(c);
        for a in 0..3 {
            lo[a] = lo[a].min(w[a]);
            hi[a] = hi[a].max(w[a]);
        }
    }
    (lo, hi)
}

fn space_name(code: i32) -> &'static str {
    match code {
        1 => "scanner",
        2 => "aligned",
        3 => "Talairach",
        4 => "MNI",
        5 => "template",
        _ => "unknown",
    }
}

/// The layers over the base, bottom first. Every change goes through `&mut` accessors, which bump `generation`, so
/// cached images know to redraw.
#[derive(Default)]
pub struct Layers {
    list: Vec<Layer>,
    generation: u64,
    base: BaseStyle,
}

/// How the base image is drawn among the layers. It always defines the grid; this only changes how it looks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BaseStyle {
    /// How many layers (from the bottom of the list) are drawn under the base.
    pub below: usize,
    pub visible: bool,
    pub opacity: f32,
}

impl Default for BaseStyle {
    fn default() -> Self {
        BaseStyle { below: 0, visible: true, opacity: 1.0 }
    }
}

impl BaseStyle {
    /// The base's effective opacity: 0 when hidden.
    pub fn alpha(&self) -> f32 {
        if self.visible { self.opacity.clamp(0.0, 1.0) } else { 0.0 }
    }

    /// Drawn as a plain opaque bottom layer (the usual case: nothing to composite under it).
    pub fn is_plain(&self) -> bool {
        self.below == 0 && self.alpha() >= 1.0
    }
}

/// Stack rows, bottom first: row `base().below` is the base, the others are the layers in list order. A
/// *selection* names an image independently of its row: 0 is the base, i is `list[i - 1]`.
impl Layers {
    pub fn base(&self) -> BaseStyle {
        BaseStyle { below: self.base.below.min(self.list.len()), ..self.base }
    }

    pub fn base_mut(&mut self) -> &mut BaseStyle {
        self.generation += 1;
        &mut self.base
    }

    /// Number of rows: the base and every layer.
    pub fn rows(&self) -> usize {
        self.list.len() + 1
    }

    /// Row of a selection.
    pub fn row_of(&self, sel: usize) -> usize {
        let b = self.base().below;
        match sel {
            0 => b,
            s if s - 1 < b => s - 1,
            s => s,
        }
    }

    /// Selection at a row.
    pub fn sel_at(&self, row: usize) -> usize {
        let b = self.base().below;
        match row.min(self.list.len()) {
            r if r == b => 0,
            r if r < b => r + 1,
            r => r,
        }
    }

    /// Move selection `sel` one row down the stack (`down`: towards the bottom) or up; returns its new selection
    /// index (a layer's changes as the list is reordered; the base's stays 0).
    pub fn shift(&mut self, sel: usize, down: bool) -> usize {
        let r = self.row_of(sel);
        let target = if down { r.checked_sub(1) } else { Some(r + 1).filter(|&t| t < self.rows()) };
        let Some(t) = target else { return sel };
        let other = self.sel_at(t);
        self.generation += 1;
        let b = self.base().below;
        match (sel, other) {
            // the base passes a layer: one more or one fewer layer under it
            (0, _) => self.base.below = if down { b - 1 } else { b + 1 },
            (_, 0) => self.base.below = if down { b + 1 } else { b - 1 },
            (s, o) => {
                self.list.swap(s - 1, o - 1);
                return o;
            }
        }
        sel
    }

    pub fn list(&self) -> &[Layer] {
        &self.list
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn get(&self, i: usize) -> Option<&Layer> {
        self.list.get(i)
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn get_mut(&mut self, i: usize) -> Option<&mut Layer> {
        self.generation += 1;
        self.list.get_mut(i)
    }

    pub fn push(&mut self, l: Layer) {
        self.generation += 1;
        self.list.push(l);
    }

    pub fn remove(&mut self, i: usize) -> Option<Layer> {
        self.generation += 1;
        if i < self.base.below {
            self.base.below -= 1;
        }
        (i < self.list.len()).then(|| self.list.remove(i))
    }

    pub fn swap(&mut self, i: usize, j: usize) {
        if i < self.list.len() && j < self.list.len() {
            self.generation += 1;
            self.list.swap(i, j);
        }
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Layer> {
        self.generation += 1;
        self.list.iter_mut()
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Lookup tables

/// Label colours and names, indexed by label value. Labels it doesn't list get a generated colour.
#[derive(Debug, Clone, Default)]
pub struct Lut {
    colors: Vec<Option<[u8; 3]>>,
    names: Vec<Option<String>>,
    /// The file it was read from (None: generated colours only).
    pub source: Option<PathBuf>,
}

impl Lut {
    /// Read a FreeSurfer colour table (`idx name R G B A`, 0–255) or an FSLeyes `.lut` (`idx r g b name`, 0–1).
    pub fn read(path: &Path) -> Result<Lut, String> {
        let text = crate::vfs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut lut = Lut::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        lut.source = Some(path.to_path_buf());
        Ok(lut)
    }

    /// Parse either format (see `read`). Lines starting with `#` and blank lines are skipped.
    pub fn parse(text: &str) -> Result<Lut, String> {
        let mut lut = Lut::default();
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let f: Vec<&str> = line.split_whitespace().collect();
            let bad = || format!("line {}: expected 'index name R G B A' or 'index r g b name'", n + 1);
            let idx: usize = f.first().and_then(|s| s.parse().ok()).ok_or_else(bad)?;
            if idx > 1_000_000 {
                return Err(format!("line {}: label {idx} is too large", n + 1));
            }
            // FSLeyes: three numbers after the index, then the name
            let fsl = f.len() >= 4 && f[1..4].iter().all(|s| s.parse::<f64>().is_ok());
            let (rgb, name) = if fsl {
                let c: Vec<f64> = f[1..4].iter().map(|s| s.parse().unwrap()).collect();
                // 0–1 floats; tolerate 0–255 integers too
                let scale = if c.iter().any(|v| *v > 1.0) { 1.0 } else { 255.0 };
                let rgb = [0, 1, 2].map(|i| (c[i] * scale).round().clamp(0.0, 255.0) as u8);
                (rgb, f[4..].join(" "))
            } else {
                // FreeSurfer: name, then R G B (0–255); the 4th number is not an alpha (0 on almost every row) and
                // is ignored
                if f.len() < 5 {
                    return Err(bad());
                }
                let c: Vec<u8> =
                    f[2..5].iter().map(|s| s.parse::<u8>()).collect::<Result<_, _>>().map_err(|_| bad())?;
                ([c[0], c[1], c[2]], f[1].to_string())
            };
            if lut.colors.len() <= idx {
                lut.colors.resize(idx + 1, None);
                lut.names.resize(idx + 1, None);
            }
            lut.colors[idx] = Some(rgb);
            lut.names[idx] = (!name.is_empty()).then_some(name);
        }
        if lut.colors.is_empty() {
            return Err("no labels found".into());
        }
        Ok(lut)
    }

    /// Colour of label `id` (non-zero): from the table, else a generated one.
    pub fn color(&self, id: u32) -> [u8; 3] {
        self.colors.get(id as usize).copied().flatten().unwrap_or_else(|| hashed(id))
    }

    /// Name of label `id`, if the table has one.
    pub fn name(&self, id: u32) -> Option<&str> {
        self.names.get(id as usize).and_then(|n| n.as_deref())
    }

    /// Number of labels the table lists.
    pub fn count(&self) -> usize {
        self.colors.iter().filter(|c| c.is_some()).count()
    }
}

/// FreeSurfer's colour table, `$FREESURFER_HOME/FreeSurferColorLUT.txt`, when `$FREESURFER_HOME` is set (never in
/// the browser, which has no environment: there the server names it, `App::freesurfer_lut`).
pub fn freesurfer_table() -> Option<PathBuf> {
    std::env::var_os("FREESURFER_HOME").filter(|h| !h.is_empty()).map(|h| Path::new(&h).join("FreeSurferColorLUT.txt"))
}

/// A distinct colour per label: golden-angle hues at fixed saturation and value.
fn hashed(id: u32) -> [u8; 3] {
    let h = (id as f64 * 0.618_033_988_749_895).fract() * 6.0;
    let (s, v) = (0.7, 0.95);
    let i = h.floor() as u32 % 6;
    let f = h - h.floor();
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    let (r, g, b) = match i {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    [r, g, b].map(|c| (c * 255.0).round() as u8)
}

/// The label id of a value: rounded, if it is (very nearly) a positive integer; None for 0, NaN, negative or
/// fractional values (all transparent).
pub fn label_id(v: f32) -> Option<u32> {
    if !v.is_finite() {
        return None;
    }
    let r = v.round();
    ((v - r).abs() <= 1e-3 && r >= 1.0).then(|| r.min(u32::MAX as f32) as u32)
}

/// Is this image a label map? NIfTI intent "label", or an integer image with a segmentation-like name.
pub fn looks_like_labels(v: &Volume) -> bool {
    use crate::vol::DType::*;
    if v.hdr.intent_code == 1002 {
        return true;
    }
    let int = matches!(v.dtype, U8 | I8 | I16 | U16 | I32 | U32 | I64 | U64);
    let name = v.name().to_lowercase();
    int && ["seg", "aseg", "aparc", "parc", "label", "atlas", "mask"].iter().any(|k| name.contains(k))
}

// ---------------------------------------------------------------------------------------------------------------
// Sampling

/// What a pane shows of the base, for drawing layers over it.
#[derive(Clone, Copy)]
pub struct Overlay<'a> {
    pub base: &'a Volume,
    pub layers: &'a [Layer],
    /// How the base itself is drawn among the layers (`Layers::base`).
    pub base_style: BaseStyle,
    pub plane: Plane,
    pub cursor: [usize; 3],
    /// Base volume index.
    pub t: usize,
    pub radiological: bool,
    pub smooth: bool,
    /// Draw `layers` alone over black, each at full opacity whether hidden or not (a layer's own thumbnail), instead
    /// of over the base as the stack says.
    pub solo: bool,
}

/// Base canonical (continuous, voxel centres at integers) → layer canonical, or None if not invertible.
fn base_to_layer(base: &Volume, layer: &Volume) -> Option<Affine> {
    Some(compose(&invert(&layer.canon.canon_to_world())?, &base.canon.canon_to_world()))
}

/// The layer voxel containing continuous canonical position `lc` (voxel centres at integers), if inside.
#[inline]
fn voxel_of(lc: [f64; 3], dims: [usize; 3]) -> Option<[usize; 3]> {
    let mut v = [0usize; 3];
    for a in 0..3 {
        let e = lc[a] + 0.5;
        if !(e >= 0.0 && e < dims[a] as f64) {
            return None;
        }
        v[a] = e as usize;
    }
    Some(v)
}

/// Trilinear value at continuous canonical position `lc` (inside the volume), NaN-safe.
fn trilinear(v: &Volume, lc: [f64; 3], t: usize) -> f32 {
    let d = v.canon.dims;
    let mut i0 = [0usize; 3];
    let mut fr = [0f64; 3];
    for a in 0..3 {
        let x = lc[a].clamp(0.0, (d[a] - 1) as f64);
        i0[a] = (x.floor() as usize).min(d[a].saturating_sub(2));
        fr[a] = if d[a] > 1 { x - i0[a] as f64 } else { 0.0 };
    }
    let (mut s, mut w) = (0.0f64, 0.0f64);
    for k in 0..8 {
        let mut c = i0;
        let mut wt = 1.0;
        for a in 0..3 {
            let up = k >> a & 1 == 1;
            if up {
                if d[a] == 1 {
                    wt = 0.0;
                    break;
                }
                c[a] += 1;
            }
            wt *= if up { fr[a] } else { 1.0 - fr[a] };
        }
        if wt == 0.0 {
            continue;
        }
        let val = v.at(c, t);
        if val.is_finite() {
            s += val as f64 * wt;
            w += wt;
        }
    }
    if w > 0.0 { (s / w) as f32 } else { f32::NAN }
}

/// The layer's value at base canonical voxel `c` (NaN outside the layer). The footer and panel use this, and it
/// agrees with what is drawn at that voxel's centre.
pub fn sample_at(base: &Volume, layer: &Layer, c: [usize; 3], t: usize) -> f32 {
    let lt = layer.volume_index(t, base.nt);
    layer_voxel(base, &layer.vol, c).map_or(f32::NAN, |v| layer.vol.at(v, lt))
}

/// The voxel of `layer` (canonical) that holds base canonical voxel `c`'s centre; None outside the layer.
pub fn layer_voxel(base: &Volume, layer: &Volume, c: [usize; 3]) -> Option<[usize; 3]> {
    if layer.canon.same_grid(&base.canon) {
        return Some(c);
    }
    let m = base_to_layer(base, layer)?;
    voxel_of(apply(&m, c.map(|x| x as f64)), layer.canon.dims)
}

/// Source index of output sample `o` of `m` spanning `[a, b)` of an axis of `n` voxels, sampled at the pixel centre
/// (as `resample` does when enlarging), or None outside the axis.
#[inline]
fn nearest_1d(a: f64, b: f64, m: usize, n: usize, o: usize) -> Option<usize> {
    let k = (b - a) / m as f64;
    let x = a + (o as f64 + 0.5) * k;
    (0.0..n as f64).contains(&x).then(|| (x as usize).min(n - 1))
}

/// The layer's values on a `cw`×`ch` canvas showing `region` of the base slice (NaN: no value, transparent).
pub fn sample_canvas(o: &Overlay, layer: &Layer, region: Region, cw: usize, ch: usize) -> Vec<f32> {
    let base = o.base;
    let lv = &layer.vol;
    let lt = layer.volume_index(o.t, base.nt);
    let labels = layer.style.is_labels();
    let r = (region.x0, region.x1, region.y0, region.y1);
    if lv.canon.same_grid(&base.canon) {
        let s = slice::extract(lv, o.plane, o.cursor, lt, o.radiological);
        if !labels {
            // exactly the base's own pipeline
            return resample_region(&s.px, s.w, s.h, r, cw, ch, o.smooth);
        }
        // labels: always the voxel under the pixel centre (never averaged)
        let xs: Vec<Option<usize>> = (0..cw).map(|x| nearest_1d(r.0, r.1, cw, s.w, x)).collect();
        let mut out = vec![f32::NAN; cw * ch];
        for y in 0..ch {
            let Some(sy) = nearest_1d(r.2, r.3, ch, s.h, y) else { continue };
            for (x, sx) in xs.iter().enumerate() {
                if let Some(sx) = sx {
                    out[y * cw + x] = s.px[sy * s.w + sx];
                }
            }
        }
        return out;
    }
    let mut out = vec![f32::NAN; cw * ch];
    let Some(m) = base_to_layer(base, lv) else { return out };
    // base canonical position (voxel centres at integers) of canvas pixel (px, py): c0 + px·dx + py·dy
    let (ax, ay) = o.plane.axes();
    let n = o.plane.normal();
    let dims = base.canon.dims;
    let (kx, ky) = (region.width() / cw as f64, region.height() / ch as f64);
    let mirror = o.plane.mirror_x(o.radiological);
    let (sgn, off) = if mirror { (-1.0, dims[ax] as f64 - 0.5) } else { (1.0, -0.5) };
    let mut c0 = [0.0; 3];
    c0[ax] = sgn * (region.x0 + 0.5 * kx) + off;
    c0[ay] = dims[ay] as f64 - 0.5 - (region.y0 + 0.5 * ky);
    c0[n] = o.cursor[n] as f64;
    let mut dx = [0.0; 3];
    dx[ax] = sgn * kx;
    let mut dy = [0.0; 3];
    dy[ay] = -ky;
    let (origin, ux, uy) = (apply(&m, c0), apply_vec(&m, dx), apply_vec(&m, dy));
    let ld = lv.canon.dims;
    let trilin = o.smooth && !labels;
    for py in 0..ch {
        let row: [f64; 3] = std::array::from_fn(|a| origin[a] + py as f64 * uy[a]);
        let mut last: Option<([usize; 3], f32)> = None;
        for px in 0..cw {
            let lc: [f64; 3] = std::array::from_fn(|a| row[a] + px as f64 * ux[a]);
            let Some(v) = voxel_of(lc, ld) else { continue };
            out[py * cw + px] = if trilin {
                trilinear(lv, lc, lt)
            } else {
                match last {
                    Some((lv0, val)) if lv0 == v => val,
                    _ => {
                        let val = lv.at(v, lt);
                        last = Some((v, val));
                        val
                    }
                }
            };
        }
    }
    out
}

/// A layer's colours on the canvas (None: transparent). `th` is the outline thickness in pixels.
pub fn colorize(layer: &Layer, vals: &[f32], cw: usize, ch: usize, th: i64) -> Vec<Option<[u8; 3]>> {
    match &layer.style {
        Style::Scalar { window, cmap, .. } => vals
            .iter()
            .map(|&v| if v.is_nan() || v == 0.0 || v < window.lo { None } else { window.norm(v).map(|n| cmap.rgb(n)) })
            .collect(),
        Style::Labels { lut, outline, .. } => {
            let ids: Vec<u32> = vals.iter().map(|&v| label_id(v).unwrap_or(0)).collect();
            let keep = if *outline { edges(&ids, cw, ch, th) } else { ids.iter().map(|&i| i != 0).collect() };
            ids.iter().zip(keep).map(|(&id, k)| (k && id != 0).then(|| lut.color(id))).collect()
        }
    }
}

/// Pixels on a label boundary (a 4-neighbour has another label, or none), thickened inwards to `th` pixels.
fn edges(ids: &[u32], cw: usize, ch: usize, th: i64) -> Vec<bool> {
    let at = |x: i64, y: i64| -> Option<u32> {
        ((0..cw as i64).contains(&x) && (0..ch as i64).contains(&y)).then(|| ids[y as usize * cw + x as usize])
    };
    let mut edge = vec![false; cw * ch];
    for y in 0..ch as i64 {
        for x in 0..cw as i64 {
            let id = ids[y as usize * cw + x as usize];
            if id == 0 {
                continue;
            }
            // the canvas edge is not a boundary (the label continues off-screen)
            let differs =
                [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|(dx, dy)| at(x + dx, y + dy).is_some_and(|n| n != id));
            edge[y as usize * cw + x as usize] = differs;
        }
    }
    if th <= 1 {
        return edge;
    }
    // thicken: a labelled pixel within th-1 of a boundary pixel of the same label
    let r = th - 1;
    let mut out = edge.clone();
    for y in 0..ch as i64 {
        for x in 0..cw as i64 {
            let i = y as usize * cw + x as usize;
            if ids[i] == 0 || edge[i] {
                continue;
            }
            'near: for yy in (y - r).max(0)..=(y + r).min(ch as i64 - 1) {
                for xx in (x - r).max(0)..=(x + r).min(cw as i64 - 1) {
                    let j = yy as usize * cw + xx as usize;
                    if edge[j] && ids[j] == ids[i] {
                        out[i] = true;
                        break 'near;
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn freesurfer_lut_ignores_the_fourth_column() {
        let l =
            Lut::parse("#No. Label Name: R G B A\n0 Unknown 0 0 0 0\n17  Left-Hippocampus  220 216 20  0\n").unwrap();
        assert_eq!(l.color(17), [220, 216, 20]);
        assert_eq!(l.name(17), Some("Left-Hippocampus"));
        assert_eq!(l.count(), 2);
    }

    #[test]
    fn fsleyes_lut_has_float_colours_and_spaced_names() {
        let l = Lut::parse("1 1.0 0.0 0.5 Frontal Pole\n2 0 0 1 Insular Cortex\n").unwrap();
        assert_eq!(l.color(1), [255, 0, 128]);
        assert_eq!(l.name(1), Some("Frontal Pole"));
        assert_eq!(l.color(2), [0, 0, 255]);
    }

    #[test]
    fn missing_labels_get_a_generated_colour() {
        let l = Lut::parse("1 a 10 20 30 0\n").unwrap();
        assert_ne!(l.color(5), [0, 0, 0]);
        assert_eq!(l.name(5), None);
        assert_ne!(hashed(1), hashed(2));
        assert!(Lut::parse("# nothing\n").is_err());
        assert!(Lut::parse("1 Name x y z 0\n").is_err());
    }

    #[test]
    fn label_ids_are_positive_integers() {
        assert_eq!(label_id(17.0), Some(17));
        assert_eq!(label_id(16.9999), Some(17));
        assert_eq!(label_id(0.0), None);
        assert_eq!(label_id(-3.0), None);
        assert_eq!(label_id(2.5), None);
        assert_eq!(label_id(f32::NAN), None);
    }

    #[test]
    fn outlines_keep_boundaries_only() {
        // 5×5: a 3×3 square of label 2 in the middle
        let ids: Vec<u32> =
            (0..25).map(|i| if (1..4).contains(&(i % 5)) && (1..4).contains(&(i / 5)) { 2 } else { 0 }).collect();
        let e = edges(&ids, 5, 5, 1);
        assert!(e[6] && e[8] && e[16] && e[18], "corners of the square");
        assert!(!e[12], "the centre is interior");
        assert!(!e[0], "background is never an edge");
    }
}
