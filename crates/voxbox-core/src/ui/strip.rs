//! The layer strip (`u`): beside the panes, where there is room, each image of the stack (the base and every layer)
//! on its own, through the cursor in every shown plane. The panes show the layers blended; the strip shows what each
//! one holds by itself, at full opacity, hidden or not. One group per image, in stack order (bottom first, as the
//! layers panel lists them), each a labelled row of thumbnails in the panes' order.
//!
//! The strip goes along the bottom or down the right side, whichever leaves the panes more image, and only when its
//! thumbnails are big enough to read and the panes keep most of what they had.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::keys;
use super::layers::{middle, stem};
use super::panes::{self, Img, Show, draw_image};
use super::{panel, theme};
use crate::app::App;
use crate::render::Plane;
use crate::render::gfx::{STRIP_SLOT, Solo};
use crate::vol::Volume;

/// Where the strip goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Bottom,
    Right,
}

/// Smallest thumbnail (cells) worth showing: narrower or shorter and the strip is left out.
pub const MIN_THUMB_W: u16 = 8;
pub const MIN_THUMB_H: u16 = 4;
/// Smallest pane (border included) the strip may leave.
pub const MIN_PANE_W: u16 = 24;
pub const MIN_PANE_H: u16 = 10;
/// The share of their displayed pixels the panes must keep with the strip beside them.
const KEEP: f64 = 0.6;
/// Columns between a group's thumbnails.
const GAP: u16 = 1;
/// Columns between groups side by side.
const GROUP_GAP: u16 = 2;
/// Rows between lines of groups.
const LINE_GAP: u16 = 0;
/// The label row over each group.
const LABEL: u16 = 1;

/// Where the strip goes and how its thumbnails are laid out.
#[derive(Debug, Clone, PartialEq)]
pub struct Strip {
    pub side: Side,
    /// The whole strip, border included.
    pub rect: Rect,
    /// What is left for the panes.
    pub rest: Rect,
    /// Groups side by side on a line.
    pub cols: u16,
    /// Thumbnail height (rows); every thumbnail of the strip has it.
    pub h: u16,
    /// Each shown plane and its thumbnail width (cells), in the panes' order.
    pub widths: Vec<(Plane, u16)>,
}

impl Strip {
    /// A group's width: its thumbnails and the gaps between them.
    pub fn group_w(&self) -> u16 {
        group_w(&self.widths)
    }
}

fn group_w(ws: &[(Plane, u16)]) -> u16 {
    ws.iter().map(|w| w.1).sum::<u16>() + GAP * (ws.len() as u16).saturating_sub(1)
}

/// Each plane's thumbnail width at height `h` rows: the slice's shape in mm, over the cells' (`cell_hw`: a cell's
/// height over its width).
fn widths(vol: &Volume, planes: &[Plane], cell_hw: f64, h: u16) -> Vec<(Plane, u16)> {
    planes
        .iter()
        .map(|&p| {
            let a = crate::snapshot::mm_aspect(vol, p).max(1e-3);
            (p, ((h as f64 * cell_hw / a).round() as u16).max(1))
        })
        .collect()
}

/// A cell's height over its width: from the font with terminal images, else the terminal's cell shape.
fn cell_hw(app: &App) -> f64 {
    match app.graphics() {
        Some(g) => {
            let (fw, fh) = g.font();
            f64::from(fh) / f64::from(fw.max(1))
        }
        None => app.display.cell_aspect,
    }
    .max(0.1)
}

/// Whether the strip is wanted at all: switched on, layers open, and the panes view (not zoom or the lightbox).
pub fn wanted(app: &App) -> bool {
    app.panels.show_strip && !app.stack.layers.is_empty() && app.layout.zoom.is_none() && app.layout.lightbox.is_none()
}

/// The strip for image area `body`, on one of `sides`: None when it isn't wanted, or nowhere leaves both it and the
/// panes room enough.
pub fn split(app: &App, vol: &Volume, body: Rect, sides: &[Side]) -> Option<Strip> {
    if !wanted(app) {
        return None;
    }
    let planes = app.shown();
    if planes.is_empty() {
        return None;
    }
    let n = app.stack.layers.rows() as u16;
    let chw = cell_hw(app);
    let whole = panes::score_of(app, vol, &panes::arrange(app, vol, body)) as f64;
    // per side, the biggest thumbnails that leave the panes enough
    let mut best: Option<(u16, usize, Strip)> = None;
    for &side in sides {
        let found = fits(side, body, n, vol, &planes, chw).into_iter().find_map(|s| {
            let arr = panes::arrange(app, vol, s.rest);
            let score = panes::score_of(app, vol, &arr);
            let roomy = arr.panes.iter().all(|(_, r)| r.width >= MIN_PANE_W && r.height >= MIN_PANE_H);
            (roomy && score as f64 >= KEEP * whole).then_some((score, s))
        });
        // bigger thumbnails win; at the same size, more image left for the panes; then the earlier side
        if let Some((score, s)) = found
            && best.as_ref().is_none_or(|(h, b, _)| (s.h, score) > (*h, *b))
        {
            best = Some((s.h, score, s));
        }
    }
    best.map(|b| b.2)
}

/// The strip's layouts on `side` of `body` for `n` groups, biggest thumbnails first: every thumbnail height from the
/// tallest that fits within its share of the body (a quarter of the height at the bottom, a third of the width on
/// the right) down to the smallest worth showing; at each, the groups on as many lines as take the least room.
fn fits(side: Side, body: Rect, n: u16, vol: &Volume, planes: &[Plane], chw: f64) -> Vec<Strip> {
    let (max_w, max_h) = match side {
        Side::Bottom => (body.width, body.height / 4),
        Side::Right => (body.width / 3, body.height),
    };
    // inside the border
    let (iw, ih) = (max_w.saturating_sub(2), max_h.saturating_sub(2));
    let mut out = Vec::new();
    for h in (MIN_THUMB_H..=ih.saturating_sub(LABEL)).rev() {
        let ws = widths(vol, planes, chw, h);
        if ws.iter().any(|w| w.1 < MIN_THUMB_W) {
            // narrower still at smaller heights
            break;
        }
        // (cols, used width, used height) taking the least room
        let best = (1..=n.max(1))
            .filter_map(|cols| {
                let lines = n.div_ceil(cols);
                let used_w = cols * group_w(&ws) + GROUP_GAP * (cols - 1);
                let used_h = lines * (LABEL + h) + LINE_GAP * (lines - 1);
                (used_w <= iw && used_h <= ih).then_some((cols, used_w, used_h))
            })
            .min_by_key(|(_, w, h)| u32::from(*w) * u32::from(*h));
        let Some((cols, used_w, used_h)) = best else { continue };
        let (rect, rest) = match side {
            Side::Bottom => {
                let sh = used_h + 2;
                (Rect { y: body.bottom() - sh, height: sh, ..body }, Rect { height: body.height - sh, ..body })
            }
            Side::Right => {
                let sw = used_w + 2;
                (Rect { x: body.right() - sw, width: sw, ..body }, Rect { width: body.width - sw, ..body })
            }
        };
        out.push(Strip { side, rect, rest, cols, h, widths: ws });
    }
    out
}

/// Take the strip from image area `r` if it fits on one of `sides` (drawing it), and return what is left for the
/// panes.
pub fn take(f: &mut Frame, app: &App, vol: &Volume, r: Rect, sides: &[Side]) -> Rect {
    match split(app, vol, r, sides) {
        Some(s) => {
            draw(f, app, vol, &s);
            s.rest
        }
        None => r,
    }
}

/// Draw the strip: its box (with `u hide` on its bottom edge), and per image of the stack a label and a thumbnail of
/// each shown plane. A click on a label selects that image. The first click on a thumbnail selects its image and
/// focuses its plane's pane; once both are current, clicks and drags on it move the cursor, as in the pane.
pub fn draw(f: &mut Frame, app: &App, vol: &Volume, s: &Strip) {
    let block = panel("layer thumbnails");
    let inner = block.inner(s.rect);
    f.render_widget(block, s.rect);
    let n = app.stack.layers.rows() as u16;
    let lines = n.div_ceil(s.cols.max(1));
    let gw = s.group_w();
    let used_w = s.cols * gw + GROUP_GAP * (s.cols - 1);
    let used_h = lines * (LABEL + s.h) + LINE_GAP * (lines - 1);
    let x0 = inner.x + inner.width.saturating_sub(used_w) / 2;
    let y0 = inner.y + inner.height.saturating_sub(used_h) / 2;
    let bs = app.stack.layers.base();
    let mut jobs = Vec::new();
    let mut hits = Vec::new();
    let mut labels = Vec::new();
    for r in 0..n {
        let sel = app.stack.layers.sel_at(r as usize);
        let layer = sel.checked_sub(1).and_then(|i| app.stack.layers.get(i));
        let (visible, path) = match layer {
            Some(l) => (l.visible, &l.vol.path),
            None => (bs.visible, &vol.path),
        };
        let (c, l) = (r % s.cols, r / s.cols);
        let (gx, gy) = (x0 + c * (gw + GROUP_GAP), y0 + l * (LABEL + s.h + LINE_GAP));
        let label_r = Rect::new(gx, gy, gw, LABEL).intersection(inner);
        if !label_r.is_empty() {
            let line = label(&stem(path), r as usize + 1, visible, sel == app.stack.sel, label_r.width as usize);
            // the label's text is a button (the selected one fills the group's width)
            labels.push((sel, Rect { width: (line.width() as u16).min(label_r.width), ..label_r }));
            f.render_widget(Paragraph::new(line), label_r);
        }
        let mut x = gx;
        for (k, &(p, w)) in s.widths.iter().enumerate() {
            let img_r = Rect::new(x, gy + LABEL, w, s.h).intersection(inner);
            x += w + GAP;
            let img = Img {
                pos: app.nav.cursor,
                crosshair: app.display.crosshair,
                letters: false,
                show: Show::Fit,
                overview: None,
                slot: STRIP_SLOT + r as usize * s.widths.len() + k,
                solo: Some(Solo::of_sel(sel)),
            };
            if let Some(d) = draw_image(f, app, vol, p, img_r, img, None, &mut jobs) {
                hits.push((sel, p, img_r, d.geom));
            }
        }
    }
    {
        let mut h = app.pointer.hits.borrow_mut();
        h.strip = hits;
        h.strip_labels = labels;
    }
    hide_key(f, app, s.rect);
    if let Some(g) = app.graphics() {
        // not under an open menu's box
        super::menu::uncover(app, f.area(), &mut jobs);
        g.draw(f, &jobs);
    }
}

/// `u hide`, right-aligned on the strip's bottom border, a button (as the time-series plot has `t hide`); dropped
/// when the strip is too narrow for it.
fn hide_key(f: &mut Frame, app: &App, r: Rect) {
    if r.height < 2 {
        return;
    }
    let u = keys::single("u");
    let parts = [(" ", theme::dim(), None), ("u", theme::key(), u), (" hide ", theme::dim(), u)];
    let w: u16 = parts.iter().map(|(s, ..)| s.chars().count() as u16).sum();
    // inside the corners
    let Some(mut x) = r.right().checked_sub(1 + w).filter(|&x| x > r.x) else { return };
    let (x0, y) = (x, r.bottom() - 1);
    let mut hits = app.pointer.hits.borrow_mut();
    let spans: Vec<Span> =
        parts.into_iter().map(|(s, st, k)| keys::label(s.to_string(), st, k, &mut x, y, &mut hits.keys)).collect();
    f.buffer_mut().set_line(x0, y, &Line::from(spans), w);
}

/// A group's label, `width` columns: its show / hide dot and stack row (as the layers panel has them), the file's
/// name, and "hidden" when it is hidden in the panes; the selected image's in the accent, reversed.
fn label(name: &str, row: usize, visible: bool, selected: bool, width: usize) -> Line<'static> {
    let head = format!("{} {row} ", if visible { "●" } else { "○" });
    let tail = if visible { "" } else { " · hidden" };
    let hw = head.chars().count();
    // the name keeps at least a few columns before "hidden" is dropped
    let tail = if width >= hw + 6 + tail.chars().count() { tail } else { "" };
    let nw = width.saturating_sub(hw + tail.chars().count());
    let name = middle(name, nw);
    let used = hw + name.chars().count() + tail.chars().count();
    let st = match (selected, visible) {
        (true, _) => theme::key().add_modifier(Modifier::BOLD | Modifier::REVERSED),
        (false, true) => Style::new(),
        (false, false) => theme::dim(),
    };
    let mut spans = vec![
        Span::styled(head, if selected { st } else { theme::dim() }),
        Span::styled(name, st),
        Span::styled(tail.to_string(), if selected { st } else { theme::dim() }),
    ];
    // the selected label reversed across the whole group, so it reads as a bar over its thumbnails
    if selected && used < width {
        spans.push(Span::styled(" ".repeat(width - used), st));
    }
    Line::from(spans)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_fit_their_width_and_drop_hidden_first() {
        let w = |l: &Line| l.width();
        let l = label("sub-01_T1w_brainmask", 2, false, false, 40);
        assert!(w(&l) <= 40);
        assert!(l.to_string().contains("hidden"), "{l}");
        let l = label("sub-01_T1w_brainmask", 2, false, false, 14);
        assert!(w(&l) <= 14);
        assert!(!l.to_string().contains("hidden"), "{l}");
        assert!(l.to_string().starts_with("○ 2 "), "{l}");
        // the selected label fills its group's width
        assert_eq!(w(&label("t1", 1, true, true, 20)), 20);
    }
}
