//! Screen regions from the last frame (`Hits`), for mapping clicks back to panes, voxels and controls.

use super::*;

/// Where a slice's content sits on screen, in (fractional) cell units, and its size in voxels. Recorded while
/// drawing so mouse positions can be mapped back to voxels, whichever renderer drew it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImageGeom {
    pub x0: f64,
    pub y0: f64,
    pub w: f64,
    pub h: f64,
    pub sw: usize,
    pub sh: usize,
}

impl ImageGeom {
    /// Continuous slice coordinates (display orientation) at the centre of cell (col, row); not clamped.
    pub fn point(&self, col: u16, row: u16) -> (f64, f64) {
        ((col as f64 + 0.5 - self.x0) / self.w * self.sw as f64, (row as f64 + 0.5 - self.y0) / self.h * self.sh as f64)
    }

    /// Slice voxels per cell (x, y).
    pub fn voxels_per_cell(&self) -> (f64, f64) {
        (self.sw as f64 / self.w, self.sh as f64 / self.h)
    }

    /// Slice voxel under cell (col, row), clamped to the slice (so clicks just outside the image hit its edge).
    pub fn voxel(&self, col: u16, row: u16) -> (usize, usize) {
        let fx = ((col as f64 + 0.5 - self.x0) / self.w).clamp(0.0, 0.999_999);
        let fy = ((row as f64 + 0.5 - self.y0) / self.h).clamp(0.0, 0.999_999);
        ((fx * self.sw as f64) as usize, (fy * self.sh as f64) as usize)
    }
}

/// One view of the zoom screen as last drawn: its pane, where the slice is, and how it maps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewHit {
    pub plane: Plane,
    pub pane: Rect,
    pub geom: ImageGeom,
    pub frame: Frame,
    pub region: Region,
}

/// Screen regions from the last frame, for the mouse.
#[derive(Debug, Clone, Default)]
pub struct Hits {
    /// Zoom view: the big view and the overview thumbnail.
    pub zoom_main: Option<ViewHit>,
    pub zoom_thumb: Option<ViewHit>,
    /// Each pane's whole rectangle (border included) and its image geometry.
    pub panes: Vec<(Plane, Rect, Option<ImageGeom>)>,
    /// Each pane's image as drawn: its canvas (pixels and pixel aspect) and the slice region on it (`S` saves it).
    pub shown: Vec<(Plane, Frame, Region)>,
    /// Jump mode's magnifier, when open: its whole rectangle and its image geometry (of the jump plane).
    pub jump_mag: Option<(Rect, ImageGeom)>,
    /// The layer strip's thumbnails: the layer selection each shows (0: the base), its plane, its image's cells and
    /// geometry.
    pub strip: Vec<(usize, Plane, Rect, ImageGeom)>,
    /// The layer strip's labels, over each image's thumbnails: (layer selection, where).
    pub strip_labels: Vec<(usize, Rect)>,
    /// The lightbox's tiles in order: the slice each shows (along the active plane's normal), its image's cells and
    /// geometry; and how many columns they are in.
    pub tiles: Vec<(usize, Rect, ImageGeom)>,
    pub lb_cols: u16,
    /// The most columns `-` can ask for there (tiles no narrower than `lightbox::MIN_TILE_COLS_MANUAL`, no more
    /// columns than slices).
    pub lb_max_cols: u16,
    pub panel: Option<Rect>,
    /// The panel's clickable tabs (on its top border).
    pub panel_tabs: Vec<(Meta, Rect)>,
    /// Largest useful scroll offset of the panel's current content.
    pub panel_max: usize,
    /// Largest useful scroll offset of the help box (0: it all fits).
    pub help_max: usize,
    /// The time-series plot, if drawn.
    pub ts: Option<TsHit>,
    /// The gradients strip under it, if drawn (the same columns as the plot).
    pub grad: Option<TsHit>,
    /// Rows of the layers panel: (layer selection, screen row).
    pub layer_rows: Vec<(usize, u16)>,
    /// The same lines by stack row (0: the top line pair): (stack row, screen row). Rows stay put while a drag
    /// reorders the images in them.
    pub layer_stack: Vec<(usize, u16)>,
    /// The show / hide dot of each layers panel row: (layer selection, where).
    pub layer_dots: Vec<(usize, Rect)>,
    /// Key hints the mouse can click (footer, picker, panel): where, and the key a click sends. Only the topmost
    /// layer's: the picker and the go-to prompt replace the others while open.
    pub keys: Vec<crate::ui::keys::KeyHit>,
    /// The picker's visible rows: (row index into `browse_rows` / `picker_matches`, where).
    pub picker_rows: Vec<(usize, Rect)>,
    /// The picker title's folder names (browsing): the folder a click goes to, and where.
    pub picker_crumbs: Vec<(PathBuf, Rect)>,
    /// The window box under the layers panel, if drawn.
    pub win: Option<WinHit>,
    /// The colour map and window in the header line (a click opens the window box).
    pub header_window: Option<Rect>,
    /// The menubar's titles: where, and which menu (`action::MENUS`).
    pub menu_titles: Vec<(Rect, usize)>,
    /// The open menu's rows: where, and which row.
    pub menu_items: Vec<(Rect, usize)>,
    /// The open menu's box (while it is open, nothing else is clickable).
    pub menu_drop: Option<Rect>,
}

impl Hits {
    /// The clickable spot under (col, row) that shows a hover highlight, if any.
    pub fn hover_at(&self, col: u16, row: u16) -> Option<Rect> {
        let pos = (col, row).into();
        let titles = self.menu_titles.iter().map(|t| t.0);
        if self.menu_drop.is_some() {
            // a menu is open: its own rows show the highlight; only the other titles light up
            return titles.clone().find(|r| r.contains(pos));
        }
        titles
            .chain(self.keys.iter().map(|k| k.0))
            .chain(self.picker_crumbs.iter().map(|c| c.1))
            .chain(self.layer_dots.iter().map(|d| d.1))
            .chain(self.strip_labels.iter().map(|l| l.1))
            .chain(self.win.iter().flat_map(|w| w.fields.iter().map(|f| f.1)))
            .chain(self.header_window)
            .find(|r| r.contains(pos))
    }
}

/// The image the time-series plot and gradients strip show (`App::series_src`).
#[derive(Clone, Copy)]
pub struct Series<'a> {
    pub vol: &'a Volume,
    /// The volume of it shown now.
    pub t: usize,
    /// The cursor in its own canonical voxels; None when the cursor is outside it (a layer on another grid).
    pub voxel: Option<[usize; 3]>,
    /// Index into `layers`; None for the base.
    pub layer: Option<usize>,
}

/// Where the time-series plot's graph sits: volume `t` is drawn at column `x + (t + 0.5) / nt * width`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TsHit {
    /// The whole plot panel (border included).
    pub panel: Rect,
    /// The graph area inside it.
    pub graph: Rect,
    pub nt: usize,
}

impl TsHit {
    /// The volume under column `col` (clamped to the series).
    pub fn volume_at(&self, col: u16) -> usize {
        let w = self.graph.width.max(1) as f64;
        let f = (col as f64 + 0.5 - self.graph.x as f64) / w;
        ((f * self.nt as f64).floor().max(0.0) as usize).min(self.nt.saturating_sub(1))
    }
}

/// Smallest image area (rows) that gets a time-series plot under it.
pub const TS_MIN_AREA: u16 = 20;
/// Smallest image area (rows) that also gets the gradients strip under the plot.
pub const GRAD_MIN_AREA: u16 = 26;
