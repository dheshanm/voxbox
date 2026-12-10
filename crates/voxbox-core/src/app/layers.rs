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

    /// Keys for the focused layers panel; false for keys it doesn't take. Each is an action on the selected row, the
    /// same one as its row in the Layer menu (`action::from_layers_key`). A key whose action can't do anything now is
    /// left to the viewer, as before: `f` centres the zoom view unless a 4D layer is selected, `m` opens the lightbox
    /// unless the selected layer can become the base.
    pub(super) fn layers_key(&mut self, k: KeyEvent) -> bool {
        let last = self.stack.layers.rows() - 1;
        match k.code {
            KeyCode::Home => self.stack.sel = self.stack.layers.sel_at(0),
            KeyCode::End => self.stack.sel = self.stack.layers.sel_at(last),
            _ => match crate::action::from_layers_key(k) {
                Some(a) if self.enabled(a) => self.act(a),
                // the two panel keys that are the viewer's own keys when they can't apply here
                Some(Action::LayerFollow | Action::LayerPromote) => return false,
                // the others do nothing where they can't apply (↑ on the first row, + at 100%, e on an overlay, …),
                // rather than reach the viewer (a slice step, a zoom)
                Some(_) => {}
                None => return false,
            },
        }
        true
    }

    /// The selected overlay (index into `layers`); None while the base is selected.
    pub(super) fn sel_overlay(&self) -> Option<usize> {
        self.stack.sel.checked_sub(1).filter(|&i| i < self.stack.layers.len())
    }

    /// The selected image's name (the base's when it is selected), for messages.
    fn sel_name(&self) -> String {
        match self.selected() {
            Some(l) => l.name(),
            None => self.vol.as_ref().map_or_else(String::new, |v| v.name()),
        }
    }

    /// The selected image's name, with `(the base)` after the base's, for messages about the selection itself.
    fn sel_label(&self) -> String {
        let name = self.sel_name();
        if self.stack.sel == 0 { format!("{name} (the base)") } else { name }
    }

    /// The selected image's opacity (0–1).
    fn sel_opacity(&self) -> f32 {
        match self.selected() {
            Some(l) => l.style.opacity(),
            None => self.stack.layers.base().opacity,
        }
    }

    /// Whether a Layer action can do something now (the menu greys it out otherwise; its panel key does nothing).
    pub(super) fn layer_enabled(&self, a: Action) -> bool {
        use Action::*;
        let row = self.stack.layers.row_of(self.stack.sel);
        let last = self.stack.layers.rows() - 1;
        let labels = self.selected().is_some_and(|l| l.style.is_labels());
        match a {
            LayerSelectPrev => row > 0,
            LayerSelectNext => row < last,
            OpacityUp => self.sel_opacity() < 1.0,
            OpacityDown => self.sel_opacity() > 0.0,
            LayerOutline | LayerLut => labels,
            LayerFollow => self.sel_4d_layer().is_some(),
            // ⇧↑ moves the row up the list: down the stack
            LayerLower => row > 0,
            LayerRaise => row < last,
            LayerPromote => self.sel_overlay().is_some_and(|i| self.can_promote(i)),
            LayerRemove => self.sel_overlay().is_some(),
            _ => true,
        }
    }

    /// Whether a Layer setting is on (a menu tick): the selected label map's outline, the selected 4D layer following
    /// the base's volume.
    pub(super) fn layer_checked(&self, a: Action) -> bool {
        match (a, self.selected()) {
            (Action::LayerOutline, Some(Layer { style: Style::Labels { outline, .. }, .. })) => *outline,
            (Action::LayerFollow, Some(l)) => l.vol.nt > 1 && l.t == LayerT::Follow,
            _ => false,
        }
    }

    /// Select the row `d` (±1) from the selected one in the layers panel's list (bottom of the stack first). With the
    /// panel closed (from the Layer menu) a message says what is selected now, since nothing else on screen does.
    pub(super) fn layer_select(&mut self, d: isize) {
        let last = self.stack.layers.rows() - 1;
        let row = self.stack.layers.row_of(self.stack.sel).saturating_add_signed(d).min(last);
        self.stack.sel = self.stack.layers.sel_at(row);
        if self.panels.meta != Some(Meta::Layers) {
            self.notify(format!("selected {} · L shows the layers", self.sel_label()), false);
        }
    }

    /// Move the selected row one place down the stack (`down`: towards the bottom) or up.
    pub(super) fn layer_shift(&mut self, down: bool) {
        let row = self.stack.layers.row_of(self.stack.sel);
        self.stack.sel = self.stack.layers.shift(self.stack.sel, down);
        if self.stack.layers.row_of(self.stack.sel) != row {
            let way = if down { "down the stack (drawn under more)" } else { "up the stack (drawn over more)" };
            self.notify(format!("{} moved {way}", self.sel_name()), false);
        }
    }

    /// The selected image's opacity by `d` (±0.1), in steps of 10%.
    pub(super) fn layer_opacity(&mut self, d: f32) {
        let step = |o: f32| (((o + d) * 10.0).round() / 10.0).clamp(0.0, 1.0);
        match self.sel_overlay() {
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
        // `+ -` zoom outside the panel: say what they did here
        self.notify(format!("opacity {:.0}% · {}", self.sel_opacity() * 100.0, self.sel_name()), false);
    }

    /// The selected label map's outline on / off.
    pub(super) fn layer_outline(&mut self) {
        if let Some(Layer { style: Style::Labels { outline, .. }, .. }) =
            self.sel_overlay().and_then(|i| self.stack.layers.get_mut(i))
        {
            *outline = !*outline;
            let on = *outline;
            self.notify(
                format!("{} · {}", if on { "outline: boundaries only" } else { "filled labels" }, self.sel_name()),
                false,
            );
        }
    }

    /// Choose a lookup table for the selected label map (the file browser).
    pub(super) fn layer_lut(&mut self) {
        if let Some(i) = self.sel_overlay().filter(|&i| self.stack.layers.get(i).is_some_and(|l| l.style.is_labels())) {
            self.open_picker(Purpose::Lut(i));
        }
    }

    /// The selected 4D layer follows the base's volume, or is pinned to the one it shows.
    pub(super) fn layer_follow(&mut self) {
        if let Some(i) = self.sel_4d_layer() {
            self.toggle_follow(i);
            // `f` centres the zoom view outside the panel: say what it did here
            let msg = match self.stack.layers.get(i).map(|l| l.t) {
                Some(LayerT::Follow) => format!("{} follows the base's volume", self.sel_name()),
                Some(LayerT::Fixed(t)) => format!("{} pinned to vol {t} (← → step it)", self.sel_name()),
                None => return,
            };
            self.notify(msg, false);
        }
    }

    /// The selected layer becomes the base (`promote`).
    pub(super) fn layer_promote(&mut self) {
        if let Some(i) = self.sel_overlay() {
            let name = self.sel_name();
            self.promote(i);
            // `m` is the lightbox outside the panel: say what it did here (when it did: `promote` may refuse)
            if self.stack.sel == 0 && self.vol.as_ref().is_some_and(|v| v.name() == name) {
                self.notify(format!("{name} is now the base"), false);
            }
        }
    }

    /// Remove the selected layer (the base can't be: it is the image being viewed).
    pub(super) fn layer_remove(&mut self) {
        if let Some(i) = self.sel_overlay() {
            let name = self.sel_name();
            let row = self.stack.layers.row_of(self.stack.sel);
            self.stack.layers.remove(i);
            self.notify(format!("removed {name} · a adds a layer"), false);
            self.stack.sel = self.stack.layers.sel_at(row.min(self.stack.layers.rows() - 1));
            if self.panels.show_strip {
                self.req.clear = self.graphics().is_some();
            }
        }
    }

    /// Show or hide the selected image: a layer, or the base itself (the panes keep its grid, drawn black).
    /// `v` anywhere, `Space` in the layers panel (where it doesn't play), and the Layer menu: a message says which.
    pub(super) fn toggle_selected(&mut self) {
        let shown = match self.stack.sel.checked_sub(1) {
            Some(i) => {
                self.toggle_visible(Some(i));
                self.stack.layers.get(i).is_some_and(|l| l.visible)
            }
            None => {
                let b = self.stack.layers.base_mut();
                b.visible = !b.visible;
                b.visible
            }
        };
        self.notify(format!("{} {}", self.sel_label(), if shown { "shown" } else { "hidden" }), false);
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
