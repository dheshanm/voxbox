//! Layers over the base image: loading, selection, visibility, display settings and promotion.

use super::*;

/// The layers over the base image, the selected one, and those waiting to load or loading.
pub struct Stack {
    /// Layers over the base image, bottom first. They stay when another file is shown.
    pub layers: Layers,
    /// Selected layer: 0 is the base image, i is `layers[i - 1]`. The display keys (w b c r, right-drag) act on it.
    pub sel: usize,
    /// Layers waiting for the main loop to start loading them (`begin_layer_loads`), and those loading.
    pub want: Vec<(LayerSpec, bool)>,
    pub loads: Vec<LayerLoad>,
    pub(super) next_id: u64,
    /// The last layer that could not be loaded (header and layers panel).
    pub error: Option<String>,
}

/// A layer being loaded.
pub struct LayerLoad {
    pub id: u64,
    pub spec: LayerSpec,
    /// Select the layer once loaded (layers added from the panel are; command-line ones are not).
    pub select: bool,
    /// Set by the main loop once the load has started.
    pub loading: Option<Loading>,
}

impl App {
    /// Queue a layer; the main loop starts loading it (`begin_layer_loads`). `select`: select it once loaded.
    pub fn add_layer(&mut self, spec: LayerSpec, select: bool) {
        self.stack.want.push((spec, select));
    }

    /// Hand out ids for the queued layers; the caller starts each load and passes its progress to
    /// `layer_started`.
    pub fn begin_layer_loads(&mut self) -> Vec<(PathBuf, u64)> {
        std::mem::take(&mut self.stack.want)
            .into_iter()
            .map(|(spec, select)| {
                self.stack.next_id += 1;
                let id = self.stack.next_id;
                let path = spec.path.clone();
                self.stack.loads.push(LayerLoad { id, spec, select, loading: None });
                (path, id)
            })
            .collect()
    }

    /// Load the queued layers here and now, without background threads (`--snapshot` has no event loop). Stops at
    /// the first that can't be loaded.
    pub fn load_layers_now(&mut self) -> Result<(), String> {
        for (path, id) in self.begin_layer_loads() {
            let r = Volume::open(&path, &std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0))).map(Box::new);
            self.on_layer(id, r);
            if let Some(e) = self.stack.error.take() {
                return Err(e);
            }
        }
        Ok(())
    }

    pub fn layer_started(&mut self, id: u64, l: Loading) {
        if let Some(ll) = self.stack.loads.iter_mut().find(|ll| ll.id == id) {
            ll.loading = Some(l);
        }
    }

    pub(super) fn on_layer(&mut self, id: u64, r: Result<Box<Volume>, String>) {
        let Some(i) = self.stack.loads.iter().position(|ll| ll.id == id) else { return };
        let ll = self.stack.loads.remove(i);
        match r.and_then(|v| ll.spec.build(v, self.host.freesurfer_lut.as_deref())) {
            Ok(layer) => {
                self.stack.layers.push(layer);
                // the layer strip gains a group (or appears): the panes move, images must be sent again
                if self.panels.show_strip {
                    self.req.clear = self.graphics().is_some();
                }
                if ll.select {
                    self.stack.sel = self.stack.layers.len();
                }
                self.stack.error = None;
            }
            Err(e) => self.stack.error = Some(e),
        }
    }

    /// The selected layer (None: the base image is selected).
    pub fn selected(&self) -> Option<&Layer> {
        self.stack.sel.checked_sub(1).and_then(|i| self.stack.layers.get(i))
    }

    /// The window the display keys change: the base's, or the selected scalar layer's (None for labels).
    pub fn sel_window(&self) -> Option<Window> {
        match self.selected() {
            None => Some(self.display.window),
            Some(Layer { style: Style::Scalar { window, .. }, .. }) => Some(*window),
            Some(_) => None,
        }
    }

    /// The colour map the display keys change (None for labels).
    pub fn sel_cmap(&self) -> Option<Colormap> {
        match self.selected() {
            None => Some(self.display.cmap),
            Some(Layer { style: Style::Scalar { cmap, .. }, .. }) => Some(*cmap),
            Some(_) => None,
        }
    }

    pub(super) fn put_window(&mut self, w: Window) {
        match self.stack.sel {
            0 => self.display.window = w,
            i => {
                if let Some(Layer { style: Style::Scalar { window, .. }, .. }) = self.stack.layers.get_mut(i - 1) {
                    *window = w;
                }
            }
        }
    }

    pub(super) fn cycle_cmap(&mut self, back: bool) {
        let step = |c: Colormap| if back { c.prev() } else { c.next() };
        match self.stack.sel {
            0 => self.display.cmap = step(self.display.cmap),
            i => {
                if let Some(Layer { style: Style::Scalar { cmap, .. }, .. }) = self.stack.layers.get_mut(i - 1) {
                    *cmap = step(*cmap);
                }
            }
        }
    }

    /// The selected layer's image (the base's when it is selected).
    pub(super) fn sel_volume(&self) -> Option<&Volume> {
        match self.selected() {
            Some(l) => Some(&l.vol),
            None => self.vol.as_deref(),
        }
    }

    /// Show or hide one overlay (`i` into `layers`), or all of them (`None`: hide all if any is shown).
    pub(super) fn toggle_visible(&mut self, i: Option<usize>) {
        match i {
            Some(i) => {
                if let Some(l) = self.stack.layers.get_mut(i) {
                    l.visible = !l.visible;
                }
            }
            None => {
                let show = !self.stack.layers.list().iter().any(|l| l.visible);
                self.stack.layers.iter_mut().for_each(|l| l.visible = show);
            }
        }
    }

    /// Keys for the focused layers panel; false for keys it doesn't take.
    pub(super) fn layers_key(&mut self, k: KeyEvent) -> bool {
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);
        let overlay = self.stack.sel.checked_sub(1).filter(|&i| i < self.stack.layers.len());
        let row = self.stack.layers.row_of(self.stack.sel);
        let last = self.stack.layers.rows() - 1;
        match k.code {
            // rows are listed bottom of the stack first: ⇧↑ moves the selection down the stack, ⇧↓ up
            KeyCode::Up if shift => self.stack.sel = self.stack.layers.shift(self.stack.sel, true),
            KeyCode::Down if shift => self.stack.sel = self.stack.layers.shift(self.stack.sel, false),
            KeyCode::Up => self.stack.sel = self.stack.layers.sel_at(row.saturating_sub(1)),
            KeyCode::Down => self.stack.sel = self.stack.layers.sel_at((row + 1).min(last)),
            KeyCode::Home => self.stack.sel = self.stack.layers.sel_at(0),
            KeyCode::End => self.stack.sel = self.stack.layers.sel_at(last),
            KeyCode::Char(' ') => self.toggle_selected(),
            KeyCode::Char('+') | KeyCode::Char('=') | KeyCode::Char('-') => {
                let d = if k.code == KeyCode::Char('-') { -0.1 } else { 0.1 };
                let step = |o: f32| (((o + d) * 10.0).round() / 10.0).clamp(0.0, 1.0);
                match overlay {
                    Some(i) => {
                        if let Some(l) = self.stack.layers.get_mut(i) {
                            l.style.set_opacity(step(l.style.opacity()));
                        }
                    }
                    None => {
                        let b = self.stack.layers.base_mut();
                        b.opacity = step(b.opacity);
                    }
                }
            }
            KeyCode::Char('e') => {
                if let Some(Layer { style: Style::Labels { outline, .. }, .. }) =
                    overlay.and_then(|i| self.stack.layers.get_mut(i))
                {
                    *outline = !*outline;
                }
            }
            KeyCode::Char('a') if self.vol.is_some() => self.open_picker(Purpose::AddLayer),
            // only for a 4D layer: otherwise f is the zoom view's "centre on the cursor"
            KeyCode::Char('f') if self.sel_4d_layer().is_some() => {
                if let Some(i) = overlay {
                    self.toggle_follow(i);
                }
            }
            KeyCode::Char('m') if overlay.is_some_and(|i| self.can_promote(i)) => {
                if let Some(i) = overlay {
                    self.promote(i);
                }
            }
            KeyCode::Char('T') => {
                if let Some(i) = overlay.filter(|&i| self.stack.layers.get(i).is_some_and(|l| l.style.is_labels())) {
                    self.open_picker(Purpose::Lut(i));
                }
            }
            KeyCode::Char('d') | KeyCode::Delete => {
                // the base can't be removed (it is the image being viewed)
                if let Some(i) = overlay {
                    self.stack.layers.remove(i);
                    self.stack.sel = self.stack.layers.sel_at(row.min(self.stack.layers.rows() - 1));
                    if self.panels.show_strip {
                        self.req.clear = self.graphics().is_some();
                    }
                }
            }
            _ => return false,
        }
        true
    }

    /// Show or hide the selected image: a layer, or the base itself (the panes keep its grid, drawn black).
    pub(super) fn toggle_selected(&mut self) {
        match self.stack.sel.checked_sub(1) {
            Some(i) => self.toggle_visible(Some(i)),
            None => {
                let b = self.stack.layers.base_mut();
                b.visible = !b.visible;
            }
        }
    }

    /// The selected layer (index into `layers`), if it has more than one volume.
    pub(super) fn sel_4d_layer(&self) -> Option<usize> {
        let i = self.stack.sel.checked_sub(1)?;
        self.stack.layers.get(i).filter(|l| l.vol.nt > 1).map(|_| i)
    }

    /// `f` in the layers panel: a 4D layer follows the base's volume, or is pinned to the one it shows.
    fn toggle_follow(&mut self, i: usize) {
        let base_nt = self.vol.as_ref().map_or(1, |v| v.nt);
        let t = self.nav.t;
        if let Some(l) = self.stack.layers.get_mut(i) {
            l.t = match l.t {
                LayerT::Fixed(_) => LayerT::Follow,
                LayerT::Follow => LayerT::Fixed(l.volume_index(t, base_nt)),
            };
        }
    }

    /// Can layer `i` become the base (`m`)? Scalar layers only (the base is drawn through a window and colour map),
    /// and only while the base is shown and no other file is on its way.
    pub fn can_promote(&self, i: usize) -> bool {
        self.vol.is_some()
            && self.loading.is_none()
            && self.files.want.is_none()
            && self.stack.layers.get(i).is_some_and(|l| !l.style.is_labels())
    }

    /// `m` in the layers panel: layer `i` and the base trade places. Each slot keeps its look (colour map, opacity,
    /// visibility, place in the stack); the windows go back to each image's automatic range. Every image keeps
    /// showing the volume it showed, and the cursor keeps its world position.
    fn promote(&mut self, i: usize) {
        if !self.can_promote(i) {
            return;
        }
        let Some(mut old) = self.vol.take() else { return };
        let (old_t, old_nt) = (self.nav.t, old.nt);
        let mm = old.canon.world(self.nav.cursor);
        // what each layer shows now, before the base changes under them
        let shown: Vec<usize> = self.stack.layers.list().iter().map(|l| l.volume_index(old_t, old_nt)).collect();
        let Some(l) = self.stack.layers.get_mut(i) else {
            self.vol = Some(old);
            return;
        };
        let kept_follow = l.t == LayerT::Follow && l.vol.nt == old_nt;
        std::mem::swap(&mut l.vol, &mut old);
        let new = old;
        let new_t = shown[i];
        l.t = if kept_follow { LayerT::Follow } else { LayerT::Fixed(old_t) };
        if let Style::Scalar { window, .. } = &mut l.style {
            let (lo, hi) = l.vol.overlay_range(old_t);
            *window = Window { lo, hi };
        }
        // the other layers that follow the base: pinned where the new base would move them
        for (j, l) in self.stack.layers.iter_mut().enumerate() {
            if j != i && l.t == LayerT::Follow && l.volume_index(new_t, new.nt) != shown[j] {
                l.t = LayerT::Fixed(shown[j]);
            }
        }
        let same_grid = self.stack.layers.get(i).is_some_and(|l| l.vol.canon.same_grid(&new.canon));
        self.nav.cursor =
            new.canon.from_world(mm).map(|c| new.canon.nearest(c)).unwrap_or_else(|| new.canon.dims.map(|d| d / 2));
        self.nav.t = new_t;
        self.display.window = Window { lo: new.range.0, hi: new.range.1 };
        if !same_grid {
            self.layout.zooms = [Zoom::default(); 3];
        }
        self.panels.meta_scroll = [0; 3];
        // the new base is a file of the session, as if opened; nothing is reloaded
        let abs = absolute(&new.path);
        self.files.idx = match self.files.list.iter().position(|f| absolute(f) == abs) {
            Some(k) => k,
            None => {
                self.files.list.push(new.path.clone());
                self.files.list.len() - 1
            }
        };
        self.file = self.files.list[self.files.idx].display().to_string();
        self.vol = Some(new);
        self.stack.sel = 0;
        self.req.clear = true;
    }
}
