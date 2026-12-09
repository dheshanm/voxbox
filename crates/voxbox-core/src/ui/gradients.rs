//! The gradients strip under the time-series plot (diffusion files with a `.bval` / `.bvec`): a b-value bar for
//! every volume, on the plot's x axis, in its shell's colour. The current volume is marked without a colour of its
//! own: a tick on the bottom border under its bar, its shell's legend entry filled, and its b-value in the shell's
//! colour wherever it is written. Directions are shown on the image panes
//! instead, by the gradient compass on each pane's bottom edge.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use super::panes::num;
use super::{panel, theme, timeseries};
use crate::app::{App, Series, TsHit};
use crate::render::Plane;
use crate::vol::Volume;
use crate::vol::gradients::Gradients;

/// Rows of b-value bars.
const BAR_ROWS: u16 = 2;
/// Bar glyphs, by eighths of a cell.
const BARS: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

/// Rows inside the strip: the b-value bars, or one line of text without usable b-values.
fn rows(g: &Gradients) -> u16 {
    if g.has_bvals() { BAR_ROWS } else { 1 }
}

/// Rows for the strip (border included); 0 without a gradient table.
pub fn height(vol: &Volume) -> u16 {
    vol.gradients.as_ref().map_or(0, |g| rows(g) + 2)
}

/// Colour of shell `i` of the table (b0 is dim).
pub fn shell_color(g: &Gradients, i: usize) -> Color {
    match g.shells.get(i) {
        Some((0, _)) | None => theme::dim_fg(),
        Some(_) => {
            let weighted = i - usize::from(g.shells.first().is_some_and(|s| s.0 == 0));
            theme::SHELLS[weighted % theme::SHELLS.len()]
        }
    }
}

/// The shell colour of volume `t`, as its bar and legend entry show it. None without b-values.
pub fn volume_color(vol: &Volume, t: usize) -> Option<Color> {
    let g = vol.gradients.as_ref()?;
    g.shell.get(t).map(|&i| shell_color(g, i))
}

/// Volume `t` for the time-series marker label: `b=2000 g=(0.43 0.87 -0.22)`. None without a table.
pub fn volume_label(vol: &Volume, t: usize) -> Option<String> {
    let g = vol.gradients.as_ref()?;
    let b = b_label(vol, t);
    let dir = g
        .bvecs
        .as_ref()
        .and_then(|v| v.get(t))
        .filter(|_| !g.has_bvals() || !g.is_b0(t))
        .map(|v| format!("g=({:.2} {:.2} {:.2})", v[0], v[1], v[2]));
    let parts: Vec<String> = b.into_iter().chain(dir).collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// The b-value part of `volume_label` alone: `b=2000`.
pub fn b_label(vol: &Volume, t: usize) -> Option<String> {
    vol.gradients.as_ref()?.bvals.get(t).map(|b| format!("b={}", num(*b)))
}

/// The top title: the shells, each in its colour (the legend for the bars); the current volume's shell (`current`, an
/// index in `shells`) is filled with its colour, so the bar and its legend entry need not be matched by eye.
fn title(g: &Gradients, current: Option<usize>) -> Line<'static> {
    let k = |s: &str| Span::styled(s.to_string(), theme::dim());
    let mut spans = vec![Span::styled(" gradients", theme::heading())];
    if g.has_bvals() {
        let n = g.shells.len();
        spans.extend([k(" · "), Span::raw(format!("{n} shell{}", if n == 1 { "" } else { "s" }))]);
        for (i, (b, count)) in g.shells.iter().enumerate() {
            let name = if *b == 0 { "b0".to_string() } else { b.to_string() };
            let color = shell_color(g, i);
            spans.push(k(" · "));
            if current == Some(i) {
                let st = Style::new().fg(theme::ON_FILL).bg(color).add_modifier(Modifier::BOLD);
                spans.push(Span::styled(format!("{name}×{count}"), st));
            } else {
                spans.extend([Span::styled(name, Style::new().fg(color)), k(&format!("×{count}"))]);
            }
        }
    } else if g.bvecs.is_some() {
        spans.extend([k(" · "), k("directions only")]);
    }
    spans.push(Span::raw(" "));
    Line::from(spans)
}

/// The bottom title: the files read (by extension: they are named after the image), and what went wrong with the
/// others.
fn sources(g: &Gradients) -> Line<'static> {
    let exts: Vec<String> =
        g.sources.iter().filter_map(|p| p.extension()).map(|e| format!(".{}", e.to_string_lossy())).collect();
    let mut spans = Vec::new();
    if !exts.is_empty() {
        spans.push(Span::styled(format!(" {} ", exts.join(" + ")), theme::dim()));
    }
    for e in &g.errors {
        spans.push(Span::styled(format!(" {e} "), Style::new().fg(theme::crit())));
    }
    Line::from(spans)
}

/// The key for the bottom edge: what the bars are, and where the directions are shown instead.
fn legend(g: &Gradients) -> Vec<Span<'static>> {
    let k = |s: &str| Span::styled(s.to_string(), theme::dim());
    let mut spans = Vec::new();
    if g.has_bvals() {
        spans.extend([k("· bars "), Span::raw("b-value"), k(" ")]);
    }
    if g.bvecs.is_some() {
        spans.extend([k("· direction "), Span::styled("g ╱", compass_style()), k(" on each image's edge ")]);
    }
    spans
}

/// Below this in-plane fraction (more than ~70° out of the plane) a direction counts as through the plane.
pub const THROUGH_PLANE: f64 = 0.35;

/// The on-screen axis of an in-plane direction (`dx` right, `dy` up): `─ ╱ │ ╲`, each covering 45° around its own
/// angle, or `⊙` when the direction is mostly through the plane. An axis, not an arrow: the signal is the same for
/// g and −g.
pub fn axis_glyph(dx: f64, dy: f64) -> char {
    if dx.hypot(dy) < THROUGH_PLANE {
        return '⊙';
    }
    match dy.atan2(dx).to_degrees().rem_euclid(180.0) {
        d if !(22.5..157.5).contains(&d) => '─',
        d if d < 67.5 => '╱',
        d if d < 112.5 => '│',
        _ => '╲',
    }
}

/// Volume `t`'s direction in pane `p`'s on-screen axes: (right, up) components of the unit vector. None for b0
/// volumes and without directions.
pub fn in_plane(vol: &Volume, t: usize, p: Plane, radiological: bool) -> Option<(f64, f64)> {
    let g = vol.gradient_canon(t)?;
    let (ax, ay) = p.axes();
    let dx = if p.mirror_x(radiological) { -g[ax] } else { g[ax] };
    Some((dx, g[ay]))
}

/// The canonical axis (x, y, z) volume `t`'s gradient direction mostly runs along: the axis colour its compass glyph
/// takes with plane colours (as in a direction-encoded colour map). None without a direction (b0).
pub fn dominant_axis(vol: &Volume, t: usize) -> Option<usize> {
    let g = vol.gradient_canon(t)?;
    (0..3).max_by(|&a, &b| g[a].abs().total_cmp(&g[b].abs()))
}

/// The compass glyph's style: that of the panes' orientation letters, which it is read against.
pub fn compass_style() -> Style {
    Style::new().fg(theme::label_fg()).add_modifier(Modifier::BOLD)
}

/// The gradient compass for pane `p`'s bottom edge: ` g ╲ 71% ` (the direction's axis on screen and how much of it
/// lies in the plane), ` g ╲ ` if that is wider than `width`; None if neither fits or there is no direction.
pub fn compass(vol: &Volume, t: usize, p: Plane, radiological: bool, width: usize) -> Option<Line<'static>> {
    let (dx, dy) = in_plane(vol, t, p, radiological)?;
    let glyph = Span::styled(axis_glyph(dx, dy).to_string(), compass_style());
    // explicit colours throughout: unstyled text would take the border's
    let pct = Span::styled(format!(" {:.0}% ", dx.hypot(dy).min(1.0) * 100.0), Style::new().fg(Color::Reset));
    let full = Line::from(vec![Span::styled(" g ", theme::dim()), glyph.clone(), pct]);
    let short =
        Line::from(vec![Span::styled(" g ", theme::dim()), glyph, Span::styled(" ", Style::new().fg(Color::Reset))]);
    [full, short].into_iter().find(|l| l.width() <= width)
}

/// The b-value bar of one volume: its glyph in each bar row, top first.
fn bar(b: f64, bmax: f64, b0: bool) -> [char; BAR_ROWS as usize] {
    let full = BAR_ROWS as usize * 8;
    let level = if bmax > 0.0 { ((b / bmax) * full as f64).round() as usize } else { 0 };
    // every volume shows at least a sliver, and a weighted one more than a b0 (b = 200 of 3000 would round to the
    // same sliver)
    let level = level.clamp(if b0 { 1 } else { 2 }, full);
    std::array::from_fn(|row| {
        let below = (BAR_ROWS as usize - 1 - row) * 8;
        BARS[level.saturating_sub(below).min(8)]
    })
}

/// Draw the strip of `s` (the selected 4D layer, or the base) in `r`.
pub fn draw(f: &mut Frame, app: &App, s: &Series, r: Rect) {
    let (vol, cur) = (s.vol, s.t);
    let Some(g) = &vol.gradients else { return };
    let nt = vol.nt;
    let mut left = sources(g);
    // the current volume, its b-value in its shell's colour
    let here = volume_label(vol, cur).map(|l| {
        let mut spans = vec![Span::styled(format!(" vol {} · ", cur), theme::bold())];
        match (b_label(vol, cur), volume_color(vol, cur)) {
            (Some(b), Some(c)) if l.starts_with(&b) => spans.extend([
                Span::styled(b.clone(), theme::bold().fg(c)),
                Span::styled(format!("{} ", &l[b.len()..]), theme::bold()),
            ]),
            _ => spans.push(Span::styled(format!("{l} "), theme::bold())),
        }
        Line::from(spans)
    });
    // the key, when the bottom edge has room for it beside the files and the current volume
    let key = legend(g);
    let used = left.width() + here.as_ref().map_or(0, Line::width) + 2;
    if used + key.iter().map(Span::width).sum::<usize>() < r.width as usize {
        left.spans.extend(key);
    }
    let mut block = panel("").title(title(g, g.shell.get(cur).copied())).title_bottom(left);
    if let Some(h) = here {
        block = block.title_bottom(h.right_aligned());
    }
    let graph = block.inner(r);
    f.render_widget(block, r);
    if graph.width == 0 || graph.height == 0 {
        return;
    }
    let hit = TsHit { panel: r, graph, nt };
    app.pointer.hits.borrow_mut().grad = Some(hit);
    if !g.has_bvals() {
        let (text, st) = if g.bvecs.is_some() {
            ("no b-values; directions are on each image's edge", theme::dim())
        } else {
            ("gradient table not usable", Style::new().fg(theme::crit()))
        };
        f.buffer_mut().set_stringn(graph.x + 1, graph.y, text, graph.width as usize - 1, st);
        return;
    }
    // the same columns as the plot above. Every bar keeps its shell's colour (colour means shell here, nothing
    // else); the current volume is marked by a tick on the bottom border under its whole bar
    let marker = timeseries::marker_col(graph, cur, nt);
    let bmax = g.bmax();
    let tick = graph.bottom();
    let buf = f.buffer_mut();
    for col in graph.x..graph.right() {
        // the current volume's columns, plus the marker column (it carries the tick when a column holds several
        // volumes, or when the plot's rounding puts the marker one column off the bar)
        let here = col == marker || hit.volume_at(col) == cur;
        let t = if here { cur } else { hit.volume_at(col) };
        let Some(b) = g.bvals.get(t) else { continue };
        let color = shell_color(g, g.shell[t]);
        for (y, ch) in (graph.y..graph.bottom()).zip(bar(*b, bmax, g.is_b0(t))) {
            buf[(col, y)].set_char(ch).set_style(Style::new().fg(color));
        }
        if here {
            current_tick(&mut buf[(col, tick)]);
        }
    }
}

/// One cell of the current-volume tick on the strip's bottom border: the border line turns heavy and bright; text
/// there (the edge's titles) stays readable, filled in the tick's colour, so the tick runs unbroken under the bar.
fn current_tick(cell: &mut ratatui::buffer::Cell) {
    if cell.symbol() == "─" {
        cell.set_char('━').set_style(Style::new().fg(theme::CURRENT));
    } else {
        cell.set_style(Style::new().fg(theme::ON_FILL).bg(theme::CURRENT));
    }
}
