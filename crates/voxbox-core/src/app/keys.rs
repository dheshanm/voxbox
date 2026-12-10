//! Keys: `handle_key`, and the global actions shared with the menubar (`act`).

use super::*;

impl App {
    /// Open (or close) the zoom view on the active plane.
    pub fn handle_key(&mut self, k: KeyEvent) {
        // Ctrl-L: redraw the whole screen (the usual terminal convention), whatever else is going on
        if k.modifiers.contains(KeyModifiers::CONTROL) && matches!(k.code, KeyCode::Char('l')) {
            self.req.clear = true;
            return;
        }
        if k.modifiers.contains(KeyModifiers::CONTROL) && matches!(k.code, KeyCode::Char('c')) {
            self.req.quit = true;
            return;
        }
        if self.modes.goto.is_some() {
            self.goto_key(k);
            return;
        }
        if self.modes.jump.is_some() {
            self.jump_key(k, web_time::Instant::now());
            return;
        }
        // a menu opened over the picker (by a click on its title) has the keys until it closes
        if self.panels.menu.is_some() {
            self.menu_key(k);
            return;
        }
        if self.files.picker.is_some() && !self.panels.show_help && !self.panels.show_about {
            // the picker is a text field, where `M` is typed: its menus open with a click
            self.picker_key(k);
            return;
        }
        if self.panels.show_help && !self.panels.show_about {
            // help can be taller than the screen: the scrolling keys scroll it rather than close it
            let d = match k.code {
                KeyCode::Up => Some(-1),
                KeyCode::Down => Some(1),
                KeyCode::PageUp => Some(-10),
                KeyCode::PageDown => Some(10),
                KeyCode::Home => Some(isize::MIN / 2),
                KeyCode::End => Some(isize::MAX / 2),
                _ => None,
            };
            if let Some(d) = d {
                self.scroll_help(d);
                return;
            }
        }
        if self.panels.show_help || self.panels.show_about {
            // any other key closes help (or About); q still quits. Images under the overlay must be sent again.
            self.panels.show_help = false;
            self.panels.show_about = false;
            self.req.clear = self.graphics().is_some();
            if matches!(k.code, KeyCode::Char('q')) {
                self.req.quit = true;
            }
            return;
        }
        // M: the menus, whatever has the focus (before the panels' keys)
        if k.code == KeyCode::Char('M') {
            self.act(Action::Menus);
            return;
        }
        if self.win_focused() {
            if self.window_key(k) {
                return;
            }
        } else if self.panels.meta_focus && self.panels.meta == Some(Meta::Layers) && self.layers_key(k) {
            return;
        }
        if self.panels.meta_focus && self.panels.meta.is_some() && !self.win_focused() {
            let handled = match k.code {
                KeyCode::Up => Some(-1),
                KeyCode::Down => Some(1),
                KeyCode::PageUp => Some(-15),
                KeyCode::PageDown | KeyCode::Char(' ') => Some(15),
                KeyCode::Home => Some(isize::MIN / 2),
                KeyCode::End => Some(isize::MAX / 2),
                _ => None,
            };
            if let Some(d) = handled {
                self.scroll_meta(d);
                return;
            }
        }
        if let Some(p) = self.layout.zoom
            && k.modifiers.contains(KeyModifiers::SHIFT)
        {
            let pan = match k.code {
                KeyCode::Left => Some((-0.1, 0.0)),
                KeyCode::Right => Some((0.1, 0.0)),
                KeyCode::Up => Some((0.0, -0.1)),
                KeyCode::Down => Some((0.0, 0.1)),
                _ => None,
            };
            if let Some((fx, fy)) = pan {
                self.pan(p, fx, fy);
                return;
            }
        }
        match k.code {
            // Esc stops playback before it closes anything (or quits)
            KeyCode::Esc if self.playback.run.is_some() => self.playback.run = None,
            KeyCode::Esc if self.panels.meta.is_some() => {
                self.panels.meta = None;
                self.panels.meta_focus = false;
            }
            // back to the view this one was opened from (Backspace too, which only steps back through views)
            KeyCode::Esc | KeyCode::Backspace if self.view() != View::Panes => self.go_back(),
            // the lightbox: a row of tiles, or the first / last tile
            KeyCode::PageUp if self.layout.lightbox.is_some() => self.move_cursor(0, 1),
            KeyCode::PageDown if self.layout.lightbox.is_some() => self.move_cursor(0, -1),
            // nothing left to close: say how to quit rather than quit (Esc is pressed again and again to back out of
            // things, and one press too many would lose the layers, the window and the position)
            KeyCode::Esc => self.notify("nothing to close · q quits", false),
            KeyCode::Tab => self.cycle(false),
            KeyCode::BackTab => self.cycle(true),
            KeyCode::PageUp => self.step_slice(10),
            KeyCode::PageDown => self.step_slice(-10),
            KeyCode::Home => self.step_slice(isize::MIN / 2),
            KeyCode::End => self.step_slice(isize::MAX / 2),
            // vim-style: move the cursor in the active pane (Ctrl/Alt chords are not these keys)
            KeyCode::Char(c @ ('h' | 'j' | 'k' | 'l'))
                if !k.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                let (dx, dy) = match c {
                    'h' => (-1, 0),
                    'l' => (1, 0),
                    'j' => (0, 1),
                    _ => (0, -1),
                };
                self.move_cursor(dx, dy);
            }
            KeyCode::Char(']') => self.step_volume(10),
            KeyCode::Char('[') => self.step_volume(-10),
            // everything else the menus offer too
            _ => {
                if let Some(a) = Action::from_key(k)
                    && self.allowed(a)
                {
                    self.act(a);
                }
            }
        }
    }

    /// Whether the key for `a` does anything right now (some keys only mean something in one view).
    fn allowed(&self, a: Action) -> bool {
        use Action::*;
        match a {
            GoTo | AddLayer => self.vol.is_some(),
            HidePane => self.layout.zoom.is_none() && self.layout.lightbox.is_none(),
            ZoomOut | ZoomFit => self.layout.zoom.is_some() || self.layout.lightbox.is_some(),
            Centre => self.layout.zoom.is_some(),
            // the grid goes over one view
            Jump => self.layout.lightbox.is_none(),
            Graphics => self.display.gfx.is_some(),
            TimeSeries => self.series_src().is_some_and(|s| s.vol.nt > 1),
            // speed and direction change what is playing (and nothing while paused)
            Forward | Backward => self.playback.run.is_some(),
            _ => true,
        }
    }

    /// `Y`: a link to this view for the host to put on the clipboard (`req.clipboard`); with nowhere to link to
    /// (no `share`: the terminal without $VOXBOX_SHARE_URL), the `voxbox` command that opens it, with absolute paths.
    fn copy_link(&mut self) {
        let r = match &self.host.share {
            Some(share) => {
                crate::link::Link::of_app(self, |p| share.source(p)).map(|l| (l.encode(&share.base), "link"))
            }
            None => crate::link::Link::of_app(self, |p| absolute(p).to_str().map(String::from))
                .map(|l| (l.command(), "command")),
        };
        match r {
            Ok((text, what)) => {
                self.req.clipboard = Some(text);
                self.notify(format!("{what} to open this view copied"), false);
            }
            Err(e) => self.notify(e, true),
        }
    }

    /// Whether a menu offers `a` right now (greyed out otherwise): its key would do something useful.
    pub fn enabled(&self, a: Action) -> bool {
        use Action::*;
        if !self.allowed(a) {
            return false;
        }
        let vol = self.vol.is_some();
        match a {
            Open | Quit | Keys | About | Menus => true,
            NextFile => self.files.want.unwrap_or(self.files.idx) + 1 < self.files.list.len(),
            PrevFile => self.files.list.len() > 1 && self.files.want.unwrap_or(self.files.idx) > 0,
            HidePane => vol && self.nav.visible.iter().filter(|v| **v).count() > 1,
            ShowAll => {
                vol && (self.layout.zoom.is_some()
                    || self.layout.lightbox.is_some()
                    || self.nav.visible.contains(&false))
            }
            MoreContrast | LessContrast | Brighter | Darker | ResetWindow | WindowBox => {
                vol && self.sel_window().is_some()
            }
            NextVolume | PrevVolume | Play => self.can_play(),
            Forward => self.playback.run.is_some() && self.playback.fps < play_max(),
            Backward => self.playback.run.is_some() && self.playback.fps > -play_max(),
            Sidecar => self.vol.as_ref().is_some_and(|v| v.sidecar.is_some()),
            ToggleLayers | LayerStrip => vol && !self.stack.layers.is_empty(),
            LayerSelectPrev | LayerSelectNext | OpacityUp | OpacityDown | LayerOutline | LayerLut | LayerFollow
            | LayerRaise | LayerLower | LayerPromote | LayerRemove => vol && self.layer_enabled(a),
            _ => vol,
        }
    }

    /// Whether `a` is a setting that is on right now (a menu shows a tick); None for actions that aren't settings.
    pub fn checked(&self, a: Action) -> Option<bool> {
        use Action::*;
        Some(match a {
            Zoom => self.layout.zoom.is_some(),
            Lightbox => self.layout.lightbox.is_some(),
            Crosshair => self.display.crosshair,
            PlaneColors => self.display.plane_colors,
            TimeSeries => self.panels.show_ts,
            LayerStrip => self.panels.show_strip,
            Graphics => self.display.use_gfx,
            Smooth => self.display.smooth,
            Radiological => self.display.radiological,
            Play => self.playback.run.is_some(),
            HeaderInfo => self.panels.meta == Some(Meta::Header),
            Sidecar => self.panels.meta == Some(Meta::Sidecar),
            LayersPanel => self.panels.meta == Some(Meta::Layers),
            ToggleSelected => self.selected().map_or(self.stack.layers.base().visible, |l| l.visible),
            ToggleLayers => self.stack.layers.list().iter().any(|l| l.visible),
            LayerOutline | LayerFollow => self.layer_checked(a),
            _ => return None,
        })
    }

    /// Do `a`, as its key does.
    pub fn act(&mut self, a: Action) {
        use Action::*;
        match a {
            Open => self.open_picker(Purpose::Open),
            AddLayer => self.open_picker(Purpose::AddLayer),
            NextFile => self.step_file(1),
            PrevFile => self.step_file(-1),
            Snapshot => self.save_snapshot(),
            CopyLink => self.copy_link(),
            Quit => self.req.quit = true,
            Zoom if self.layout.zoom.is_some() => self.go_back(),
            Zoom => self.go(View::Zoom),
            Lightbox if self.layout.lightbox.is_some() => self.go_back(),
            Lightbox => self.go(View::Lightbox),
            // the lightbox: bigger tiles (fewer columns), smaller ones, or as many as suit the screen
            ZoomIn if self.layout.lightbox.is_some() => self.lb_cols(-1),
            ZoomOut if self.layout.lightbox.is_some() => self.lb_cols(1),
            ZoomFit if self.layout.lightbox.is_some() => {
                if let Some(l) = self.layout.lightbox.as_mut() {
                    l.cols = None
                }
            }
            ZoomIn => {
                if self.layout.zoom.is_none() {
                    // from the normal view: open zoom view on the active plane, zooming in on the cursor
                    self.go(View::Zoom);
                    if self.layout.zooms[self.nav.active.index()].factor <= 1.0
                        && let Some(c) = self.cursor_display(self.nav.active)
                    {
                        self.set_zoom(self.nav.active, 1.0, c);
                    }
                }
                self.zoom_by(self.nav.active, 1.25, None);
            }
            ZoomOut => self.zoom_by(self.nav.active, 0.8, None),
            ZoomFit => self.layout.zooms[self.nav.active.index()] = self::Zoom::default(),
            Centre => self.center_on_cursor(self.nav.active),
            Crosshair => self.display.crosshair = !self.display.crosshair,
            PlaneColors => {
                self.display.plane_colors = !self.display.plane_colors;
                self.notify(
                    if self.display.plane_colors {
                        "plane colours: sagittal red, coronal green, axial blue (P: off)"
                    } else {
                        "plane colours off: one crosshair colour (P: on)"
                    },
                    false,
                );
            }
            HidePane => self.hide_active(),
            ShowAll => {
                self.nav.visible = [true; 3];
                self.layout.back.clear();
                self.show(View::Panes);
            }
            TimeSeries => {
                self.panels.show_ts = !self.panels.show_ts;
                // the panes change size: images must be sent again
                self.req.clear = self.graphics().is_some();
            }
            LayerStrip => {
                self.panels.show_strip = !self.panels.show_strip;
                self.req.clear = self.graphics().is_some();
                // the strip only shows where it fits: say so, so turning it on with nothing appearing isn't a puzzle
                self.notify(
                    match (self.panels.show_strip, self.stack.layers.is_empty()) {
                        (false, _) => "layer thumbnails off (u: on)",
                        (true, true) => "layer thumbnails on: shown once a layer is added (a)",
                        (true, false) => "layer thumbnails on: each image on its own, where there is room",
                    },
                    false,
                );
            }
            Graphics => {
                self.display.use_gfx = !self.display.use_gfx;
                self.req.clear = true;
            }
            // `s` / `S` and `r` / `R` are a Shift apart: say what changed, so a slip is noticed
            Smooth => {
                self.display.smooth = !self.display.smooth;
                self.notify(
                    if self.display.smooth {
                        "bilinear: smoothed for display (s: crisp voxels)"
                    } else {
                        "crisp voxels: the values as stored"
                    },
                    false,
                );
            }
            Radiological => {
                self.display.radiological = !self.display.radiological;
                self.notify(
                    if self.display.radiological {
                        "radiological: the patient's right is on the screen's left (R: neurological)"
                    } else {
                        "neurological: the patient's right is on the screen's right (R: radiological)"
                    },
                    false,
                );
            }
            NextCmap => self.cycle_cmap(false),
            PrevCmap => self.cycle_cmap(true),
            MoreContrast => self.contrast(0.85),
            LessContrast => self.contrast(1.0 / 0.85),
            Brighter => self.level(-0.05),
            Darker => self.level(0.05),
            // as a click on the window in the header
            WindowBox => {
                self.panels.meta = Some(Meta::Layers);
                self.set_win_focus(true);
            }
            ResetWindow => self.reset_window(),
            GoTo => self.modes.goto = Some(Goto::default()),
            Jump => self.start_jump(),
            FocusAxial => self.focus(Plane::Axial),
            FocusCoronal => self.focus(Plane::Coronal),
            FocusSagittal => self.focus(Plane::Sagittal),
            NextSlice => self.step_slice(1),
            PrevSlice => self.step_slice(-1),
            // a 3D image has one volume: say what the keys are for rather than do nothing (←→ are left and right
            // on most keyboards' arrows, but move the cursor only as h l)
            NextVolume | PrevVolume | Play if self.vol.is_some() && !self.can_play() => {
                self.notify("one volume: ←→ and Space step through 4D images · h l move the cursor", false)
            }
            NextVolume => self.step_volume(1),
            PrevVolume => self.step_volume(-1),
            Play => self.toggle_play(),
            Forward => self.play_speed(1),
            Backward => self.play_speed(-1),
            HeaderInfo => self.toggle_meta(Meta::Header),
            Sidecar => self.toggle_meta(Meta::Sidecar),
            LayersPanel => self.toggle_meta(Meta::Layers),
            // the selected image (the base too); V: every layer over it
            ToggleSelected => self.toggle_selected(),
            ToggleLayers => self.toggle_visible(None),
            LayerSelectPrev => self.layer_select(-1),
            LayerSelectNext => self.layer_select(1),
            OpacityUp => self.layer_opacity(0.1),
            OpacityDown => self.layer_opacity(-0.1),
            LayerOutline => self.layer_outline(),
            LayerLut => self.layer_lut(),
            LayerFollow => self.layer_follow(),
            LayerRaise => self.layer_shift(false),
            LayerLower => self.layer_shift(true),
            LayerPromote => self.layer_promote(),
            LayerRemove => self.layer_remove(),
            Keys => {
                self.panels.show_help = true;
                self.panels.help_scroll = 0;
            }
            About => self.panels.show_about = true,
            Menus => self.open_menu(0),
        }
    }
}
