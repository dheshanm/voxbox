//! Display windows: contrast and brightness, and the window box under the layers panel.

use super::*;

/// The window box under the layers panel.
pub struct WinBox {
    /// With the layers panel focused: keys go to the window box under it rather than the list.
    pub focus: bool,
    pub edit: WinEdit,
    /// The window box's histogram: of which image (path) and volume, and the histogram (None: all zero).
    pub hist: RefCell<Option<(PathBuf, usize, Option<crate::vol::Histogram>)>>,
}

/// The fields of the window box, in the order ↑↓ visit them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WinField {
    #[default]
    Lo,
    Hi,
    Center,
    Width,
}

impl WinField {
    pub const ALL: [WinField; 4] = [WinField::Lo, WinField::Hi, WinField::Center, WinField::Width];

    pub fn name(self) -> &'static str {
        match self {
            WinField::Lo => "lo",
            WinField::Hi => "hi",
            WinField::Center => "centre",
            WinField::Width => "width",
        }
    }

    /// The field's value in window `w`.
    pub fn of(self, w: Window) -> f32 {
        match self {
            WinField::Lo => w.lo,
            WinField::Hi => w.hi,
            WinField::Center => w.center(),
            WinField::Width => w.width(),
        }
    }

    fn step(self, d: isize) -> WinField {
        let i = WinField::ALL.iter().position(|f| *f == self).unwrap_or(0) as isize;
        WinField::ALL[(i + d).rem_euclid(4) as usize]
    }
}

/// The window box under the layers panel: the field the keys change, a value being typed into it, and what was
/// wrong with the last one typed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WinEdit {
    pub field: WinField,
    pub typing: Option<String>,
    pub note: Option<String>,
}

/// The window box's track (histogram and colour ramp): where it is and the values its columns stand for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Track {
    pub rect: Rect,
    pub axis: (f32, f32),
}

impl Track {
    /// The value at the centre of column `col` (columns outside the track give values past its ends).
    pub fn value_at(&self, col: u16) -> f32 {
        let (a, b) = self.axis;
        a + (col as f32 + 0.5 - self.rect.x as f32) / self.rect.width.max(1) as f32 * (b - a)
    }

    /// The column showing value `v`, clamped to the track.
    pub fn col_of(&self, v: f32) -> u16 {
        let (a, b) = self.axis;
        let f = ((v - a) / (b - a) * self.rect.width as f32).floor();
        let last = self.rect.width.saturating_sub(1) as f32;
        self.rect.x + if f.is_nan() { 0.0 } else { f.clamp(0.0, last) } as u16
    }
}

/// The window box as last drawn, for the mouse.
#[derive(Debug, Clone, PartialEq)]
pub struct WinHit {
    /// The whole box, border included.
    pub area: Rect,
    /// The histogram and ramp (None in the compact box, or for a label map).
    pub track: Option<Track>,
    /// Each field's label and value.
    pub fields: Vec<(WinField, Rect)>,
}

impl App {
    /// Smallest window width worth allowing (relative to the selected image's data range).
    fn min_width(&self) -> f32 {
        self.sel_volume().map_or(1e-6, |v| ((v.minmax.1 - v.minmax.0).abs() * 1e-5).max(1e-6))
    }

    /// Set the selected layer's window (nothing for a label layer).
    pub(super) fn set_window(&mut self, center: f32, width: f32) {
        let w = width.max(self.min_width());
        self.put_window(Window { lo: center - w / 2.0, hi: center + w / 2.0 });
    }

    /// Scale the window width around its centre (`f` < 1: more contrast).
    pub(super) fn contrast(&mut self, f: f32) {
        let Some(win) = self.sel_window() else { return };
        self.set_window(win.center(), win.width() * f);
    }

    /// Shift the window centre by a fraction of its width (negative: brighter).
    pub(super) fn level(&mut self, frac: f32) {
        let Some(win) = self.sel_window() else { return };
        self.set_window(win.center() + frac * win.width(), win.width());
    }

    pub(super) fn reset_window(&mut self) {
        let w = match (self.selected(), &self.vol) {
            (None, Some(v)) => Some((v.range.0, v.range.1)),
            (Some(l), base) if !l.style.is_labels() => {
                let t = l.volume_index(self.nav.t, base.as_ref().map_or(1, |b| b.nt));
                Some(l.vol.overlay_range(t))
            }
            _ => None,
        };
        if let Some((lo, hi)) = w {
            self.put_window(Window { lo, hi });
        }
    }

    /// The selected image's whole data range (min–max of its first volume) as the window.
    fn full_window(&mut self) {
        if self.sel_window().is_none() {
            return;
        }
        if let Some((lo, hi)) = self.sel_volume().map(|v| v.minmax).filter(|(lo, hi)| hi > lo) {
            self.put_window(Window { lo, hi });
        }
    }

    /// Set the selected layer's window to `lo`…`hi`, kept at least `min_width` wide.
    fn set_lo_hi(&mut self, lo: f32, hi: f32) {
        if lo.is_finite() && hi.is_finite() {
            let w = self.min_width();
            self.put_window(Window { lo, hi: hi.max(lo + w) });
        }
    }

    /// Is the window box under the layers panel focused?
    pub fn win_focused(&self) -> bool {
        self.winbox.focus && self.panels.meta_focus && self.panels.meta == Some(Meta::Layers)
    }

    /// Focus the window box (or give the focus back to the list); a value being typed is dropped either way.
    pub(super) fn set_win_focus(&mut self, on: bool) {
        self.winbox.focus = on;
        if on {
            self.panels.meta_focus = true;
        }
        self.winbox.edit.typing = None;
        self.winbox.edit.note = None;
    }

    /// The volume of the selected image the panes show.
    fn sel_shown_t(&self) -> usize {
        let base_nt = self.vol.as_ref().map_or(1, |v| v.nt);
        match self.selected() {
            Some(l) => l.volume_index(self.nav.t, base_nt),
            None => self.nav.t,
        }
    }

    /// The histogram of the selected image's shown volume, for the window box; worked out once per image and
    /// volume.
    pub fn sel_histogram(&self) -> Option<crate::vol::Histogram> {
        let v = self.sel_volume()?;
        let t = self.sel_shown_t();
        let mut c = self.winbox.hist.borrow_mut();
        if !c.as_ref().is_some_and(|(p, ct, _)| *p == v.path && *ct == t) {
            *c = Some((v.path.clone(), t, v.histogram(t)));
        }
        c.as_ref().and_then(|x| x.2.clone())
    }

    /// The track a window drag in progress maps through (the window box draws with it, so the pointer stays on the
    /// handle it holds).
    pub fn win_drag_track(&self) -> Option<Track> {
        match self.pointer.drag {
            Some(Drag::WinEdge { track, .. } | Drag::WinShift { track, .. }) => Some(track),
            _ => None,
        }
    }

    /// Change `field` of the selected window by `d` steps: 1% of the window's width each (10% when `coarse`), or
    /// for the width, that factor around the centre. The steps shrink with the window, so a narrow window is
    /// adjusted as finely as a wide one.
    fn nudge_field(&mut self, field: WinField, d: f32, coarse: bool) {
        let Some(w) = self.sel_window() else { return };
        let f = if coarse { 0.1 } else { 0.01 };
        let step = d * f * w.width();
        match field {
            WinField::Lo => self.set_lo_hi((w.lo + step).min(w.hi - self.min_width()), w.hi),
            WinField::Hi => self.set_lo_hi(w.lo, w.hi + step),
            WinField::Center => self.set_window(w.center() + step, w.width()),
            WinField::Width => self.set_window(w.center(), w.width() * (1.0 + f).powf(d)),
        }
    }

    /// Enter on a value typed in the window box: set that field, or say what is wrong and keep the text.
    fn win_commit(&mut self) {
        let Some(text) = self.winbox.edit.typing.clone() else { return };
        let Some(w) = self.sel_window() else {
            self.winbox.edit.typing = None;
            return;
        };
        let text = text.trim();
        if text.is_empty() {
            self.winbox.edit.typing = None;
            return;
        }
        let v = match text.parse::<f32>() {
            Ok(v) if v.is_finite() => v,
            _ => {
                self.winbox.edit.note = Some(format!("not a number: {text}"));
                return;
            }
        };
        let num = |x: f32| crate::ui::panes::num(x as f64);
        let err = match self.winbox.edit.field {
            WinField::Lo if v >= w.hi => Some(format!("lo must be below hi ({})", num(w.hi))),
            WinField::Hi if v <= w.lo => Some(format!("hi must be above lo ({})", num(w.lo))),
            WinField::Width if v <= 0.0 => Some("the width must be above 0".into()),
            WinField::Lo => {
                self.set_lo_hi(v, w.hi);
                None
            }
            WinField::Hi => {
                self.set_lo_hi(w.lo, v);
                None
            }
            WinField::Center => {
                self.set_window(v, w.width());
                None
            }
            WinField::Width => {
                self.set_window(w.center(), v);
                None
            }
        };
        match err {
            Some(e) => self.winbox.edit.note = Some(e),
            None => {
                self.winbox.edit.typing = None;
                self.winbox.edit.note = None;
            }
        }
    }

    /// Keys in the window box. Returns false for keys it leaves to the normal handling (`c`, `w`, `b`, `v`, Tab,
    /// …), never to the list's (so `d` can't remove a layer from here).
    pub(super) fn window_key(&mut self, k: KeyEvent) -> bool {
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        if let Some(text) = self.winbox.edit.typing.as_mut() {
            match k.code {
                KeyCode::Enter => self.win_commit(),
                KeyCode::Esc => {
                    self.winbox.edit.typing = None;
                    self.winbox.edit.note = None;
                }
                KeyCode::Backspace => {
                    text.pop();
                    self.winbox.edit.note = None;
                }
                KeyCode::Char('u') if ctrl => {
                    text.clear();
                    self.winbox.edit.note = None;
                }
                KeyCode::Char(c) if !ctrl && (c.is_ascii_digit() || ".-+eE".contains(c)) => {
                    text.push(c);
                    self.winbox.edit.note = None;
                }
                // Tab and the like leave the box, dropping the value
                KeyCode::Tab | KeyCode::BackTab => return false,
                _ => {}
            }
            return true;
        }
        if k.code == KeyCode::Esc {
            self.set_win_focus(false);
            return true;
        }
        // a label map has no window: the box only says so
        if self.sel_window().is_none() {
            return false;
        }
        let field = self.winbox.edit.field;
        match k.code {
            // the fields run across the box: ←→ go along them, ↑↓ turn the value up or down (as the wheel does)
            KeyCode::Left => self.winbox.edit.field = field.step(-1),
            KeyCode::Right => self.winbox.edit.field = field.step(1),
            KeyCode::Up => self.nudge_field(field, 1.0, shift),
            KeyCode::Down => self.nudge_field(field, -1.0, shift),
            KeyCode::Enter => {
                // the exact value (the field shows it rounded), so Enter, Enter changes nothing
                let v = self.sel_window().map(|w| field.of(w)).unwrap_or(0.0);
                self.winbox.edit.typing = Some(v.to_string());
            }
            KeyCode::Char(c) if !ctrl && (c.is_ascii_digit() || ".-+".contains(c)) => {
                self.winbox.edit.typing = Some(c.to_string());
            }
            KeyCode::Char('r') => self.reset_window(),
            KeyCode::Char('f') => self.full_window(),
            _ => return false,
        }
        self.winbox.edit.note = None;
        true
    }

    /// The mouse on the window box: a click on a field selects it (again: type a value), the track's handles and
    /// the band between them drag, and the wheel nudges a field, or the end of the window nearest the pointer, by
    /// a fine step. Returns false for events it doesn't take.
    pub(super) fn win_mouse(&mut self, m: MouseEvent) -> bool {
        let (col, row) = (m.column, m.row);
        match (m.kind, self.pointer.drag) {
            (MouseEventKind::Drag(MouseButton::Left), Some(Drag::WinEdge { hi, track })) => {
                if let Some(w) = self.sel_window() {
                    let v = track.value_at(col);
                    if hi {
                        self.set_lo_hi(w.lo, v.max(w.lo + self.min_width()));
                    } else {
                        self.set_lo_hi(v.min(w.hi - self.min_width()), w.hi);
                    }
                }
                return true;
            }
            (MouseEventKind::Drag(MouseButton::Left), Some(Drag::WinShift { col: c0, start, track })) => {
                let d = track.value_at(col) - track.value_at(c0);
                self.set_window(start.center() + d, start.width());
                return true;
            }
            (MouseEventKind::Up(_), Some(Drag::WinEdge { .. } | Drag::WinShift { .. })) => {
                self.pointer.drag = None;
                return true;
            }
            _ => {}
        }
        let Some(hit) = self.pointer.hits.borrow().win.clone() else { return false };
        let pos = (col, row).into();
        if !hit.area.contains(pos) {
            return false;
        }
        let field = hit.fields.iter().find(|f| f.1.contains(pos)).map(|f| f.0);
        let track = hit.track.filter(|t| t.rect.contains(pos));
        match m.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let was = self.win_focused();
                if !was {
                    self.set_win_focus(true);
                }
                if let Some(f) = field {
                    if was && f == self.winbox.edit.field && self.winbox.edit.typing.is_none() {
                        // the field again: type a value
                        self.window_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
                    } else if f != self.winbox.edit.field {
                        self.winbox.edit.field = f;
                        self.winbox.edit.typing = None;
                        self.winbox.edit.note = None;
                    }
                } else if let (Some(t), Some(w)) = (track, self.sel_window()) {
                    self.winbox.edit.typing = None;
                    let (lc, hc) = (t.col_of(w.lo), t.col_of(w.hi));
                    let (dl, dh) = (col.abs_diff(lc), col.abs_diff(hc));
                    let v = t.value_at(col);
                    self.pointer.drag = if dl <= 1 && dl <= dh {
                        Some(Drag::WinEdge { hi: false, track: t })
                    } else if dh <= 1 {
                        Some(Drag::WinEdge { hi: true, track: t })
                    } else if v > w.lo && v < w.hi {
                        Some(Drag::WinShift { col, start: w, track: t })
                    } else {
                        // outside the window: its nearer end comes here, and follows from then on
                        let hi = v > w.hi;
                        if hi {
                            self.set_lo_hi(w.lo, v);
                        } else {
                            self.set_lo_hi(v, w.hi);
                        }
                        Some(Drag::WinEdge { hi, track: t })
                    };
                }
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let d = if m.kind == MouseEventKind::ScrollUp { 1.0 } else { -1.0 };
                if let Some(f) = field {
                    self.nudge_field(f, d, false);
                } else if let (Some(t), Some(w)) = (track, self.sel_window()) {
                    let v = t.value_at(col);
                    let f = if (v - w.lo).abs() <= (v - w.hi).abs() { WinField::Lo } else { WinField::Hi };
                    self.nudge_field(f, d, false);
                }
            }
            _ => {}
        }
        true
    }
}
