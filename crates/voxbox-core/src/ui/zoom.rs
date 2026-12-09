//! The zoom view: the active plane's zoomed region in a big pane, and a sidebar with an overview thumbnail (the
//! whole slice, the shown region boxed) and a zoom-info card.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::keys::{self, KeyHit};
use super::panes::{Role, Show, draw_magnifier, draw_view, magnifier_rect, num, pane_title};
use super::{panel, theme};
use crate::app::{App, ViewHit};
use crate::render::Plane;
use crate::render::gfx::slot;
use crate::vol::Volume;

/// Sidebar only when the body is at least this wide.
const MIN_WIDTH_FOR_SIDEBAR: u16 = 70;

pub fn draw(f: &mut Frame, app: &App, vol: &Volume, body: Rect, p: Plane) {
    let z = app.layout.zooms[p.index()].factor;
    let (main_r, side) = if body.width >= MIN_WIDTH_FOR_SIDEBAR {
        let sw = (body.width * 28 / 100).clamp(26, 48);
        let [m, s] = Layout::horizontal([Constraint::Min(30), Constraint::Length(sw)]).areas(body);
        (m, Some(s))
    } else {
        (body, None)
    };
    let mut jobs = Vec::new();
    let title = pane_title(app, vol, p, &format!(" · ×{}", zoom_label(z)));
    let active = !app.panels.meta_focus;
    let center = app.zoom_center(p);
    let show = Show::Zoom(z, center);
    // jump mode: the magnifier takes the sidebar and the main view keeps its view
    let jumping = app.modes.jump.as_ref().filter(|j| j.plane == p);
    let mag = jumping.and_then(|_| magnifier_rect(body, main_r));
    let jump = jumping.map(|j| (j, if mag.is_some() { Role::Outline } else { Role::Labels }));
    let main = draw_view(f, app, vol, p, main_r, &title, active, show, None, slot(p, false), true, jump, &mut jobs);
    let mag_hit = match (mag, jumping) {
        (Some(m), Some(j)) => draw_magnifier(f, app, vol, j, m, &mut jobs).map(|g| (m, g)),
        _ => None,
    };
    let mut hits = app.pointer.hits.borrow_mut();
    hits.panes = vec![(p, main_r, main.map(|d| d.geom))];
    hits.shown = main.map(|d| (p, d.frame, d.region)).into_iter().collect();
    hits.zoom_main = main.map(|d| ViewHit { plane: p, pane: main_r, geom: d.geom, frame: d.frame, region: d.region });
    hits.zoom_thumb = None;
    hits.jump_mag = mag_hit;
    if let (Some(side), Some(main)) = (side.filter(|s| mag.is_none_or(|m| !m.intersects(*s))), main) {
        // thumbnail tall enough for the slice's shape at the sidebar's width (cells are ~2:1), within limits
        let (ax, ay) = p.axes();
        let (wmm, hmm) =
            (vol.canon.dims[ax] as f64 * vol.canon.spacing[ax], vol.canon.dims[ay] as f64 * vol.canon.spacing[ay]);
        let inner_w = side.width.saturating_sub(2) as f64;
        let want = (inner_w * hmm / wmm / app.display.cell_aspect.max(0.5)).round() as u16
            + 2
            + 2 * app.graphics().is_some() as u16;
        let th = want.clamp(8, (body.height * 3 / 5).max(8)).min(side.height.saturating_sub(7).max(5));
        let [thumb_r, info_r] = Layout::vertical([Constraint::Length(th), Constraint::Min(0)]).areas(side);
        let overview = (z > 1.0 + 1e-9).then_some(main.region);
        let thumb = draw_view(
            f,
            app,
            vol,
            p,
            thumb_r,
            "overview",
            false,
            Show::Fit,
            overview,
            slot(p, true),
            false,
            None,
            &mut jobs,
        );
        hits.zoom_thumb =
            thumb.map(|d| ViewHit { plane: p, pane: thumb_r, geom: d.geom, frame: d.frame, region: d.region });
        if info_r.height >= 3 {
            let b = panel("zoom");
            let i = b.inner(info_r);
            f.render_widget(b, info_r);
            // the hints' keys are buttons, like the footer's; only those the card shows whole
            let mut keys = Vec::new();
            f.render_widget(Paragraph::new(info_lines(app, vol, p, main, i, &mut keys)), i);
            hits.keys.extend(keys.into_iter().filter(|(r, _)| r.right() <= i.right() && r.y < i.bottom()));
        }
    }
    drop(hits);
    if let Some(g) = app.graphics() {
        // not under an open menu's box
        super::menu::uncover(app, f.area(), &mut jobs);
        g.draw(f, &jobs);
    }
}

/// How screen pixels relate to voxels right now (QC: is this the raw data?).
pub fn shown(smooth: bool, pixels_per_voxel: f64) -> Span<'static> {
    if pixels_per_voxel < 1.0 {
        Span::styled("averaged (voxel < 1 px)", Style::new().fg(theme::warn()))
    } else if smooth {
        Span::styled("bilinear (s: crisp)", Style::new().fg(theme::warn()))
    } else {
        Span::styled("raw voxels", theme::dim())
    }
}

/// "3.2", "1", "12" — zoom factors without noise.
pub fn zoom_label(z: f64) -> String {
    if (z - z.round()).abs() < 0.05 { format!("{}", z.round()) } else { format!("{z:.1}") }
}

/// The card's lines, drawn from the top-left of `at`; each hint's keys are recorded in `hits` as buttons.
fn info_lines(
    app: &App,
    vol: &Volume,
    p: Plane,
    main: super::panes::Drawn,
    at: Rect,
    hits: &mut Vec<KeyHit>,
) -> Vec<Line<'static>> {
    let z = app.layout.zooms[p.index()].factor;
    let k = |s: &str| Span::styled(format!("{s:<8}"), theme::dim());
    let r = main.region;
    let (ax, ay) = p.axes();
    let sp = vol.canon.spacing;
    // the part of the slice actually in view, in mm
    let vis_w = (r.x1.min(main.frame.w as f64) - r.x0.max(0.0)).max(0.0) * sp[ax];
    let vis_h = (r.y1.min(main.frame.h as f64) - r.y0.max(0.0)).max(0.0) * sp[ay];
    let ppv = main.frame.pixels_per_voxel(z);
    let unit = if app.graphics().is_some() { "px" } else { "half-cells" };
    // view centre in world mm: display -> canonical (continuous, voxel-centre origin)
    let (cx, cy) = r.center();
    let (w, h) = (main.frame.w as f64, main.frame.h as f64);
    let canon_x = if p.mirror_x(app.display.radiological) { w - cx } else { cx } - 0.5;
    let canon_y = (h - cy) - 0.5;
    let mut c = [0.0; 3];
    c[ax] = canon_x;
    c[ay] = canon_y;
    c[p.normal()] = app.nav.cursor[p.normal()] as f64;
    let wc = vol.canon.world_f(c);
    // a hint on the card's line `n`: its keys right-aligned in a 9-wide column, then what they do
    let mut key = |n: u16, k: &str, d: &str| {
        let (mut x, y) = (at.x, at.y + n);
        let pad = 9usize.saturating_sub(Span::raw(k).width());
        let mut spans = vec![keys::label(" ".repeat(pad), theme::key(), None, &mut x, y, hits)];
        spans.extend(keys::keys(k, theme::key(), &mut x, y, hits));
        spans.push(keys::label(" ".into(), theme::key(), None, &mut x, y, hits));
        spans.push(keys::label(d.to_string(), theme::dim(), keys::single(k), &mut x, y, hits));
        Line::from(spans)
    };
    let mut lines = vec![
        Line::from(vec![
            k("zoom"),
            Span::styled(format!("×{}", zoom_label(z)), theme::bold()),
            Span::styled(if z <= 1.0 + 1e-9 { "  whole slice" } else { "" }, theme::dim()),
        ]),
        Line::from(vec![k("view"), Span::raw(format!("{} × {} mm", num(vis_w.round()), num(vis_h.round())))]),
        Line::from(vec![k("voxel"), Span::raw(format!("{} {unit}", num((ppv * 10.0).round() / 10.0)))]),
        Line::from(vec![k("shown"), shown(app.display.smooth, ppv)]),
        Line::from(vec![k("centre"), Span::raw(format!("{:.1} {:.1} {:.1} mm", wc[0], wc[1], wc[2]))]),
        Line::from(""),
    ];
    for (k, d) in [
        ("+ - wheel", "zoom"),
        ("drag ⇧←→", "pan"),
        ("overview", "click: jump"),
        ("0  f", "fit · centre"),
        ("z  Esc", app.back_label()),
    ] {
        lines.push(key(lines.len() as u16, k, d));
    }
    lines.into_iter().map(|l| l.style(Style::new())).collect()
}
