//! Drawing: header line, pane grid (or loading / error screen), footer, help overlay.

pub mod gradients;
pub mod keys;
pub mod layers;
pub mod lightbox;
pub mod logo;
pub mod menu;
pub mod meta;
pub mod panes;
pub mod picker;
pub mod strip;
pub mod theme;
pub mod timeseries;
pub mod window;
pub mod zoom;

use ratatui::backend::{Backend, ClearType};
use ratatui::buffer::CellDiffOption;
use ratatui::layout::{Constraint, Flex, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Gauge, Paragraph, Wrap};
use ratatui::{CompletedFrame, Frame, Terminal};

use crate::app::App;
use crate::render::cmap::Colormap;
use crate::render::layer::Style as LStyle;

/// Draw one frame, after a full redraw if the app asked for one (images must be re-sent after overlays close or
/// the renderer changes).
///
/// The full redraw deliberately avoids `Terminal::clear`. In ratatui 0.30 that first asks the terminal where the
/// cursor is, and the terminal's reply arrives on stdin, where voxbox's input thread is already waiting. When the
/// input thread wins, the query times out and voxbox quit with "The cursor position could not be read within a
/// normal duration". The cursor is hidden anyway: clearing the screen through the backend and resetting ratatui's
/// previous-frame buffer gives the same full redraw without asking the terminal anything.
///
/// The previous-frame buffer is filled with skip cells rather than left blank: diffed against blanks, the blank
/// cells of an overlay (the help box's spaces) would count as unchanged and never be written, and an image sent
/// again in the same frame (its corner outside the overlay) would show through every one of them.
/// The frame drawn comes back (its buffer: what each cell ended up holding).
pub fn frame<'a, B: Backend>(term: &'a mut Terminal<B>, app: &mut App) -> Result<CompletedFrame<'a>, B::Error> {
    if std::mem::take(&mut app.req.clear) {
        term.backend_mut().clear_region(ClearType::All)?;
        // swap_buffers resets the buffer it leaves: the first makes the last frame current (blank), to be marked;
        // the second leaves it as the previous frame, which no real cell equals, so every cell is written again
        term.swap_buffers();
        for c in &mut term.current_buffer_mut().content {
            c.set_diff_option(CellDiffOption::Skip);
        }
        term.swap_buffers();
    }
    term.draw(|f| draw(f, app))
}

pub fn draw(f: &mut Frame, app: &App) {
    let bar = u16::from(app.panels.show_menu);
    let [menu_row, head, body, foot] =
        Layout::vertical([Constraint::Length(bar), Constraint::Length(1), Constraint::Min(1), Constraint::Length(1)])
            .areas(f.area());
    {
        let mut h = app.pointer.hits.borrow_mut();
        h.keys.clear();
        h.menu_titles.clear();
        h.menu_items.clear();
        h.menu_drop = None;
        // set again by whichever layout draws the magnifier
        h.jump_mag = None;
        // set again when the lightbox is drawn
        h.tiles.clear();
        // set again when the layer strip is drawn
        h.strip.clear();
        h.strip_labels.clear();
        h.picker_rows.clear();
        h.picker_crumbs.clear();
        h.layer_dots.clear();
        h.win = None;
        h.header_window = None;
    }
    if app.panels.show_menu {
        menu::bar(f, app, menu_row);
    }
    header(f, app, head);
    match (&app.vol, &app.error, &app.loading) {
        (Some(v), _, _) => {
            {
                let mut h = app.pointer.hits.borrow_mut();
                h.panel = None;
                h.panel_tabs.clear();
                h.layer_rows.clear();
                h.layer_stack.clear();
                h.ts = None;
                h.grad = None;
            }
            if app.panels.meta == Some(crate::app::Meta::Layers) && body.width >= 60 {
                // the layers panel: a slim column only as tall as its content, beside the images; the time series
                // runs under both
                // the layer strip under the images and the panel, never between them
                let top = plots_draw(f, app, body);
                let top = strip::take(f, app, v, top, &[strip::Side::Bottom]);
                // three planes in a 2×2 grid leave a cell spare: the panel takes it (instead of the info box), so the
                // images keep the whole width. Taken whenever the grid would show beside a slim column too: across
                // the whole width its cells are only bigger. Otherwise a slim column beside the images.
                let pw = (body.width / 4).clamp(46, 60).min(body.width - 24);
                let [left, col] = Layout::horizontal([Constraint::Min(24), Constraint::Length(pw)]).areas(top);
                let arr = match app.layout.zoom {
                    Some(_) => None,
                    None => {
                        let full = panes::arrange(app, v, top);
                        if full.info.is_some() {
                            Some(full)
                        } else if panes::arrange(app, v, left).info.is_some() {
                            panes::grid(app, top)
                        } else {
                            None
                        }
                    }
                };
                // the cell needs room for the window box under the panel too (else the column, which is taller)
                let cell = arr.as_ref().and_then(|a| a.info).filter(|c| {
                    c.width >= 40
                        && layers::body_height(app, v, meta::text_width(c.width)) + 2 + window::FULL as usize
                            <= c.height as usize
                });
                let (panel, win) = match (arr, cell) {
                    (Some(arr), Some(cell)) => {
                        panes::draw_arranged(f, app, v, &arr, false);
                        window::split_fill(app, v, cell)
                    }
                    _ => {
                        images_draw(f, app, v, left);
                        window::split(app, v, col)
                    }
                };
                meta::draw(f, app, v, panel);
                if let Some(w) = win {
                    window::draw(f, app, v, w);
                }
            } else if app.panels.meta.is_some() && body.width >= 60 {
                let pw = (body.width * 2 / 5).clamp(40, 90).min(body.width - 24);
                let [left, right] = Layout::horizontal([Constraint::Min(24), Constraint::Length(pw)]).areas(body);
                body_draw(f, app, v, left);
                meta::draw(f, app, v, right);
            } else if app.panels.meta.is_some() {
                app.pointer.hits.borrow_mut().panes.clear();
                if app.panels.meta == Some(crate::app::Meta::Layers) {
                    let (panel, win) = window::split_fill(app, v, body);
                    meta::draw(f, app, v, panel);
                    if let Some(w) = win {
                        window::draw(f, app, v, w);
                    }
                } else {
                    meta::draw(f, app, v, body);
                }
            } else {
                body_draw(f, app, v, body);
            }
        }
        (None, Some(e), _) => {
            let mut lines = vec![
                Line::styled(format!("cannot open {}", app.file), theme::bold()),
                Line::from(""),
                Line::styled(e.clone(), Style::new().fg(theme::crit())),
            ];
            let hint =
                if app.files.list.len() > 1 { "n / p: next / previous file · o: pick one" } else { "o: pick a file" };
            lines.extend([Line::from(""), Line::styled(hint, theme::dim())]);
            let r = centered(body, 80, lines.len() as u16 + 3);
            let p = Paragraph::new(lines).wrap(Wrap { trim: false }).block(panel("error"));
            f.render_widget(p, r);
        }
        (None, None, Some(l)) => {
            let r = centered(body, 60, 3);
            let mb = l.total as f64 / 1e6;
            let g = Gauge::default()
                .block(panel("loading"))
                .gauge_style(Style::new().fg(theme::accent()).bg(theme::header_bg()))
                .ratio(l.fraction())
                .label(format!("{:.0}% of {mb:.1} MB", l.fraction() * 100.0));
            f.render_widget(g, r);
        }
        // nothing to show (started without files, or waiting for the first one); not under the picker, which is
        // smaller and would leave the box's edges showing round it
        (None, None, None) if app.files.want.is_none() && app.files.picker.is_none() => welcome(f, app, body),
        (None, None, None) => {}
    }
    footer(f, app, foot);
    if app.files.picker.is_some() {
        picker::draw(f, app, f.area());
    }
    if app.panels.show_help {
        help(f, app, f.area());
    }
    if app.panels.show_about {
        about(f, app, f.area());
    }
    if app.panels.menu.is_some() {
        // without the menubar row (`--no-menu`), `M` shows the bar over the header while a menu is open
        if !app.panels.show_menu {
            menu::bar(f, app, head);
        }
        menu::dropdown(f, app, f.area());
    }
    // what a click would press, under the pointer
    if let Some((x, y)) = app.pointer.hover
        && let Some(r) = app.pointer.hits.borrow().hover_at(x, y)
    {
        let area = f.area();
        f.buffer_mut().set_style(r.intersection(area), Style::new().add_modifier(Modifier::REVERSED));
    }
    // last, with everything that can be over a terminal image drawn: keep it on top of the image
    if let Some(g) = app.graphics() {
        g.settle(f.buffer_mut());
    }
}

/// The welcome screen, while no file is open: what voxbox is, how to open something, and where the keys and menus
/// are. The same in a terminal and in a browser, which adds dropping files on the page (`App::device_files`).
fn welcome(f: &mut Frame, app: &App, body: Rect) {
    let browser = app.host.device_files;
    let types = ".nii .nii.gz .hdr/.img .mgh .mgz .nrrd .nhdr .mif and DICOM series, with the .json, .bval and .bvec beside them";
    // (key text, what it does) per choice row; several choices on a row are spaced apart
    let mut rows: Vec<Vec<(&str, &str)>> = Vec::new();
    rows.push(vec![("o", if browser { "  open files or a folder" } else { "  open a file" })]);
    let open_note = browser.then_some("     or drop them anywhere on this page");
    rows.push(vec![("?", "  keys    "), ("M", "  menus")]);
    if !browser {
        rows.push(vec![("q", "  quit")]);
    }
    let title = format!("voxbox {}", crate::VERSION);
    let tagline = " · neuroimaging viewer for the terminal";
    // wide enough for the title line (development builds have a longer version)
    let width = (title.chars().count() + tagline.chars().count() + 2).max(54) as u16;
    let wrap = (width - 2) as usize;
    let type_lines = textwrap_words(types, wrap);
    let tail = usize::from(browser);
    let height = (2 + rows.len() + usize::from(open_note.is_some()) + 1 + type_lines.len() + tail + 2) as u16;
    // the mark to the left of it all (as in the About box), where there is room
    let pad = 1 + logo::W + LOGO_GAP;
    let with_logo = !theme::plain() && body.width >= width + pad && body.height >= height.max(logo::H + 2);
    let pad = if with_logo { pad } else { 0 };
    let r = centered(body, width + pad, if with_logo { height.max(logo::H + 2) } else { height });
    let mut hits = app.pointer.hits.borrow_mut();
    let mut lines =
        vec![Line::from(vec![Span::styled(title, theme::bold()), Span::styled(tagline, theme::dim())]), Line::from("")];
    for (i, row) in rows.iter().enumerate() {
        // each choice is a button: its key, and its words
        let y = r.y + 1 + lines.len() as u16;
        let mut x = r.x + 1 + pad;
        let mut spans = Vec::new();
        for (k, what) in row {
            let key = keys::single(k);
            spans.extend(keys::keys(k, theme::key(), &mut x, y, &mut hits.keys));
            spans.push(keys::label(what.to_string(), theme::dim(), key, &mut x, y, &mut hits.keys));
        }
        lines.push(Line::from(spans));
        if i == 0
            && let Some(n) = open_note
        {
            lines.push(Line::styled(n, theme::dim()));
        }
    }
    lines.push(Line::from(""));
    lines.extend(type_lines.into_iter().map(|l| Line::styled(l, Style::new().fg(theme::faint()))));
    if browser {
        lines.push(Line::styled("files stay in this tab: nothing is uploaded", Style::new().fg(theme::faint())));
    }
    f.render_widget(Clear, r);
    let block = panel("voxbox");
    let inner = block.inner(r);
    f.render_widget(block, r);
    f.render_widget(Paragraph::new(lines), Rect { x: inner.x + pad, width: inner.width.saturating_sub(pad), ..inner });
    if with_logo {
        logo::draw(Rect { x: inner.x + 1, ..inner }, f.buffer_mut(), app.display.mode, app.graphics());
    }
}

/// `text` in lines of at most `width` characters, broken between words.
fn textwrap_words(text: &str, width: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in text.split(' ') {
        match out.last_mut() {
            Some(l) if l.chars().count() + 1 + w.chars().count() <= width => {
                l.push(' ');
                l.push_str(w);
            }
            _ => out.push(w.to_string()),
        }
    }
    out
}

/// The image area: the zoom view, or the pane grid; for 4D files with the time-series plot under it, and with layers
/// open the layer strip under or beside the panes where there is room.
fn body_draw(f: &mut Frame, app: &App, v: &crate::vol::Volume, r: Rect) {
    let r = plots_draw(f, app, r);
    let r = strip::take(f, app, v, r, &[strip::Side::Bottom, strip::Side::Right]);
    images_draw(f, app, v, r);
}

/// Draw what goes under the images of area `r` (4D files: the time-series plot; diffusion files: the gradients strip
/// under that, on the same columns) and return the area left for the images. They show what ←→ step: the selected 4D
/// layer, else the base (`App::series_src`).
fn plots_draw(f: &mut Frame, app: &App, r: Rect) -> Rect {
    let Some(s) = app.series_src().filter(|_| app.ts_shown(r)) else { return r };
    let strip = if app.grad_shown(r) { gradients::height(s.vol) } else { 0 };
    let [img, plot, grad] = Layout::vertical([
        Constraint::Min(1),
        Constraint::Length(timeseries::height(r.height)),
        Constraint::Length(strip),
    ])
    .areas(r);
    timeseries::draw(f, app, &s, plot);
    if strip > 0 {
        gradients::draw(f, app, &s, grad);
    }
    img
}

/// The zoom view, the lightbox, or the pane grid.
fn images_draw(f: &mut Frame, app: &App, v: &crate::vol::Volume, r: Rect) {
    match app.layout.zoom {
        Some(p) => zoom::draw(f, app, v, r, p),
        None if app.layout.lightbox.is_some() => lightbox::draw(f, app, v, r, app.nav.active),
        None => panes::draw(f, app, v, r),
    }
}

/// Panel whose border shows keyboard focus: thick, and with its title, in the accent.
pub fn panel_focus(title: &str, focused: bool) -> Block<'_> {
    if focused {
        titled(title, theme::key()).border_style(Style::new().fg(theme::accent())).border_type(BorderType::Thick)
    } else {
        panel(title)
    }
}

/// `panel_focus` with a title of its own spans (laid out as given: include the blanks either side).
pub fn panel_focus_line(title: Line<'_>, focused: bool) -> Block<'_> {
    let b = panel("");
    let b = if focused { b.border_style(Style::new().fg(theme::accent())).border_type(BorderType::Thick) } else { b };
    if title.spans.is_empty() { b } else { b.title(title) }
}

/// The style of a panel title: the accent when focused, else a heading.
pub fn title_style(focused: bool) -> Style {
    if focused { theme::key() } else { theme::heading() }
}

/// Standard bordered panel with a title (a heading: plain bold, since the accent means focus).
pub fn panel(title: &str) -> Block<'_> {
    titled(title, theme::heading())
}

fn titled(title: &str, style: Style) -> Block<'_> {
    let b = Block::new()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(theme::border()));
    if title.is_empty() { b } else { b.title(Span::styled(format!(" {title} "), style)) }
}

pub(crate) fn centered(r: Rect, w: u16, h: u16) -> Rect {
    let [r] = Layout::vertical([Constraint::Length(h.min(r.height))]).flex(Flex::Center).areas(r);
    let [r] = Layout::horizontal([Constraint::Length(w.min(r.width))]).flex(Flex::Center).areas(r);
    r
}

fn header(f: &mut Frame, app: &App, r: Rect) {
    let sep = || Span::styled(" │ ", Style::new().fg(theme::faint()));
    // with the menubar, the app's name and the renderer are on it, and this line is only about the open image
    let mut spans =
        if app.panels.show_menu { vec![Span::raw(" ")] } else { vec![Span::styled(" voxbox ", theme::heading())] };
    // where the window's text is (start column, first and end span) and its `…` that may become a colour bar
    let mut window_at = None;
    if app.files.list.len() > 1 {
        let n = format!("[{}/{}] ", app.files.idx + 1, app.files.list.len());
        spans.push(Span::styled(n, Style::new().fg(theme::accent()).add_modifier(Modifier::BOLD)));
    }
    match &app.vol {
        Some(v) => {
            let h = &v.hdr;
            let sh = h.shape();
            spans.push(Span::styled(v.name(), theme::bold()));
            if v.nt > 1 {
                spans.push(sep());
                let st = Style::new().fg(theme::accent()).add_modifier(Modifier::BOLD);
                if app.playback.run.is_some() {
                    spans.push(Span::styled(
                        format!("{} {}", play_arrow(app.playback.fps), vol_of(app.nav.t, v.nt)),
                        st,
                    ));
                    spans.push(Span::styled(format!(" · {}", fps_label(app.playback.fps)), theme::dim()));
                } else {
                    spans.push(Span::styled(vol_of(app.nav.t, v.nt), st));
                }
            }
            spans.push(sep());
            spans.push(Span::raw(sh[..h.ndim()].iter().map(|d| d.to_string()).collect::<Vec<_>>().join("×")));
            spans.push(sep());
            let sp = v.canon.spacing;
            spans.push(Span::raw(format!(
                "{}×{}×{} {}",
                panes::num(sp[0]),
                panes::num(sp[1]),
                panes::num(sp[2]),
                h.space_unit()
            )));
            spans.push(sep());
            spans.push(Span::raw(v.dtype.name()));
            if h.fields.iter().any(|(k, _)| k == "Lossy") {
                // DICOM compressed with a loss: the values are not exactly the scanner's
                spans.push(Span::styled(" lossy", Style::new().fg(theme::warn())));
            }
            spans.push(sep());
            spans.push(Span::raw(format!("{}→RAS", v.canon.code())));
            if v.canon.oblique {
                spans.push(Span::styled(format!(" oblique {:.0}°", v.canon.obliquity), Style::new().fg(theme::warn())));
            }
        }
        None => spans.push(Span::styled(app.file.clone(), theme::bold())),
    }
    if let Some(v) = &app.vol {
        spans.push(sep());
        // what w / b / c change: the base, or the selected layer (named, so the target is never hidden); a click on
        // it opens the window box
        let x0 = r.x + spans.iter().map(|s| s.width() as u16).sum::<u16>();
        let n0 = spans.len();
        // `gray 0 … 919`: the `…` becomes a colour bar of the map when the line has room for it (below)
        let scalar = match app.selected() {
            None => Some((app.display.cmap, app.display.window, String::new())),
            Some(l) => {
                spans.push(Span::styled(format!("‹{}› ", l.name()), Style::new().fg(theme::accent())));
                match &l.style {
                    LStyle::Scalar { window, cmap, .. } => {
                        Some((*cmap, *window, layers::style_rest(l, app.nav.t, v.nt)))
                    }
                    LStyle::Labels { .. } => {
                        spans.push(Span::raw(layers::style_summary(l, app.nav.t, v.nt)));
                        None
                    }
                }
            }
        };
        let mut bar = None;
        if let Some((cmap, w, rest)) = scalar {
            spans.push(Span::raw(format!("{} {}", cmap.name(), panes::num(w.lo as f64))));
            bar = Some((spans.len(), cmap));
            spans.push(Span::raw(" … "));
            spans.push(Span::raw(format!("{}{rest}", panes::num(w.hi as f64))));
        }
        window_at = Some((x0, n0, spans.len(), bar));
        // say plainly when the display is interpolated rather than the raw voxels
        if app.display.smooth {
            spans.push(Span::styled(" bilinear", Style::new().fg(theme::warn())));
        } else {
            spans.push(Span::styled(" nearest", theme::dim()));
        }
        if app.display.radiological {
            spans.push(Span::styled(" radiological", Style::new().fg(theme::warn())));
        }
        if let Some(sc) = &v.sidecar {
            spans.push(sep());
            spans.push(Span::raw(format!("json {}", sc.fields.len())));
        }
        if !app.stack.layers.is_empty() || !app.stack.loads.is_empty() {
            spans.push(sep());
            let shown = app.stack.layers.list().iter().filter(|l| l.visible).count();
            let n = app.stack.layers.len();
            let mut t = format!("layers {shown}/{n}");
            if !app.stack.loads.is_empty() {
                t.push_str(&format!(" +{} loading", app.stack.loads.len()));
            }
            spans.push(Span::raw(t));
        }
        if !app.stack.layers.base().visible {
            spans.push(Span::styled(" base hidden (v)", Style::new().fg(theme::warn())));
        }
        if app.stack.error.is_some() {
            spans.push(Span::styled(" layer error (L)", Style::new().fg(theme::crit())));
        }
    }
    if app.vol.is_some() && !app.panels.show_menu {
        spans.push(sep());
        spans.push(Span::styled(app.graphics().map_or("half-blocks", |g| g.name()), theme::dim()));
    }
    // the window as a colour bar instead of `…`, if the whole line still fits (the warnings at its end must show);
    // the window's text, bar included, is a button for the window box
    if let Some((x0, n0, mut n1, bar)) = window_at {
        let used: usize = spans.iter().map(|s| s.width()).sum();
        // ` … ` (3 cells) becomes ` ████████ `
        if let Some((i, cmap)) = bar
            && used + COLOR_BAR + 2 <= r.width as usize + 3
        {
            let mut cells = vec![Span::raw(" ")];
            cells.extend(color_bar(cmap, app.display.mode));
            cells.push(Span::raw(" "));
            n1 += cells.len() - 1;
            spans.splice(i..=i, cells);
        }
        let w: u16 = spans[n0..n1].iter().map(|s| s.width() as u16).sum();
        let hr = Rect::new(x0, r.y, w, 1).intersection(r);
        app.pointer.hits.borrow_mut().header_window = (!hr.is_empty()).then_some(hr);
    }
    f.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::new().bg(theme::header_bg()).fg(theme::header_fg())),
        r,
    );
}

/// Cells in the header's colour bar.
pub const COLOR_BAR: usize = 8;

/// A colour map from its low end to its high end, `COLOR_BAR` cells wide.
pub fn color_bar(cmap: Colormap, mode: crate::render::cmap::ColorMode) -> Vec<Span<'static>> {
    (0..COLOR_BAR)
        .map(|i| {
            let n = (i as f32 + 0.5) / COLOR_BAR as f32;
            Span::styled("█", Style::new().fg(crate::render::cmap::color(n, cmap, mode)))
        })
        .collect()
}

/// The go-to prompt, in the footer's row `r` (so it covers no image): what was typed, then the ranges or the error.
/// Its Enter and Esc are buttons (the only ones while it is open).
fn goto_line(app: &App, g: &crate::app::Goto, r: Rect) -> Line<'static> {
    let mut spans = vec![
        Span::styled(" : ", theme::key()),
        Span::raw(g.query.clone()),
        Span::styled("▏", Style::new().fg(theme::accent())),
        Span::raw("  "),
    ];
    if let Some(e) = &g.note {
        spans.push(Span::styled(e.clone(), Style::new().fg(theme::crit())));
        return Line::from(spans);
    }
    let nt = app.goto_nt();
    let mut hint = String::from(if nt > 1 { "go to voxel i j k [t]" } else { "go to voxel i j k" });
    if let Some(v) = &app.vol {
        // ranges in the file's own axis order, as typed: voxel axis src[n] runs along canonical axis n
        let mut n = [0usize; 3];
        for (c, &s) in v.canon.src.iter().enumerate() {
            n[s] = v.canon.dims[c];
        }
        hint += &format!(" · 0–{} 0–{} 0–{}", n[0] - 1, n[1] - 1, n[2] - 1);
        if nt > 1 {
            hint += &format!(" · t 0–{}", nt - 1);
        }
    }
    spans.push(Span::styled(hint + " · ", theme::dim()));
    let mut x = r.x + spans.iter().map(|s| s.width()).sum::<usize>() as u16;
    let mut hits = app.pointer.hits.borrow_mut();
    hits.keys.clear();
    for (i, (k, d)) in [("Enter", "go"), ("Esc", "cancel")].into_iter().enumerate() {
        if i > 0 {
            spans.push(keys::label(" · ".into(), theme::dim(), None, &mut x, r.y, &mut hits.keys));
        }
        spans.extend(keys::keys(k, theme::key(), &mut x, r.y, &mut hits.keys));
        spans.push(keys::label(format!(" {d}"), theme::dim(), keys::single(k), &mut x, r.y, &mut hits.keys));
    }
    Line::from(spans)
}

/// A playback rate as the header and the plot show it, without its direction: `5/s`, `0.5/s`.
pub fn fps_label(fps: f64) -> String {
    format!("{}/s", panes::num(fps.abs()))
}

/// Volume `t` of a 4D image with `nt` volumes, as the header and the layers panel show it: `vol 39 of 0–39`. The
/// index counts from 0, as everywhere else (the go-to prompt, `--vol`, the plot's marker), so the range it can take
/// follows it rather than the count, which made the last volume look like one short of the end (`vol 39 of 40`).
pub fn vol_of(t: usize, nt: usize) -> String {
    format!("vol {t} of 0–{}", nt.saturating_sub(1))
}

/// Which way playback goes at rate `fps`: `▶` forward, `◀` backward.
pub fn play_arrow(fps: f64) -> &'static str {
    if fps < 0.0 { "◀" } else { "▶" }
}

/// The footer's playback hints, right after `←→ volume` (none when there is nothing to play).
fn play_hints(app: &App, h: &mut Vec<(&'static str, &'static str)>) {
    if !app.can_play() {
        return;
    }
    if app.playback.run.is_some() {
        h.extend([("Space", "pause"), ("< >", "speed / reverse")]);
    } else {
        h.push(("Space", "play"));
    }
}

fn footer(f: &mut Frame, app: &App, r: Rect) {
    if let Some(g) = &app.modes.goto {
        f.render_widget(Paragraph::new(goto_line(app, g, r)), r);
        return;
    }
    let mut left = match &app.vol {
        Some(v) => panes::cursor_spans(app, v),
        None => vec![],
    };
    // a message (a snapshot saved) takes the hints' place for a moment
    if let Some(fl) = app.panels.flash.as_ref().filter(|_| app.modes.jump.is_none()) {
        let st = Style::new().fg(if fl.error { theme::crit() } else { theme::accent() });
        let msg = Span::styled(format!(" {} ", fl.text), st);
        let (lw, mw) = (left.iter().map(|s| s.width()).sum::<usize>(), msg.width());
        if lw + mw < r.width as usize {
            left.push(Span::raw(" ".repeat(r.width as usize - lw - mw)));
        } else {
            left.clear();
        }
        left.push(msg);
        f.render_widget(Paragraph::new(Line::from(left)), r);
        return;
    }
    // in priority order: hints are dropped from the end until the line fits ("? help" always stays, except in jump
    // mode, where every letter is a label)
    let jumping = app.modes.jump.is_some();
    let tail: &[(&str, &str)] = if jumping { &[] } else { &[("?", "help"), ("q", "quit")] };
    let mut hints: Vec<(&str, &str)> = if jumping {
        let mut h = vec![("a–z 0–9", "pick")];
        if app.modes.jump.as_ref().is_some_and(|j| !j.history.is_empty()) {
            h.push(("Backspace", "back"));
        }
        h.extend([("Enter '", "done"), ("Esc", "cancel")]);
        h
    } else if app.win_focused() && app.winbox.edit.typing.is_some() {
        vec![("0–9 . -", "type"), ("Backspace", "erase"), ("Enter", "set"), ("Esc", "cancel")]
    } else if app.win_focused() {
        if app.sel_window().is_some() {
            vec![
                ("←→", "field"),
                ("↑↓", "nudge 1%"),
                ("⇧↑↓", "10%"),
                ("Enter", "type"),
                ("Esc", "layers"),
                ("r", "auto"),
                ("f", "full range"),
                ("Tab", "panes"),
            ]
        } else {
            vec![("Esc", "layers"), ("Tab", "panes")]
        }
    } else if app.panels.meta_focus && app.panels.meta == Some(crate::app::Meta::Layers) {
        let mut h = vec![("↑↓", "select"), ("Space", "show"), ("+ -", "opacity")];
        if app.selected().is_some_and(|l| l.style.is_labels()) {
            h.extend([("e", "outline"), ("T", "table")]);
        }
        let win = app.pointer.hits.borrow().win.is_some();
        h.extend([("a", "add"), ("d", "remove"), ("Tab", if win { "window" } else { "panes" }), ("Esc", "close")]);
        h
    } else if app.panels.meta_focus && app.panels.meta.is_some() {
        vec![("↑↓", "scroll"), ("Tab", "panes"), ("i J", "header / sidecar"), ("Esc", "close")]
    } else if app.layout.lightbox.is_some() {
        let mut h = vec![("↑↓ hjkl", "tile"), ("+ -", "size"), ("0", "auto"), ("Tab", "plane"), ("z", "inspect")];
        h.extend([("Esc", app.back_label()), ("←→", "volume")]);
        play_hints(app, &mut h);
        h.extend([("c w b", "display"), ("S", "save")]);
        h
    } else if app.layout.zoom.is_some() {
        let mut h = vec![("+ -", "zoom"), ("drag ⇧←→", "pan"), ("↑↓", "slice")];
        if app.can_play() {
            h.push(("←→", "volume"));
        }
        play_hints(app, &mut h);
        h.extend([("0", "fit"), ("f", "centre"), ("Tab", "plane"), ("Esc", app.back_label()), ("c w b", "display")]);
        h
    } else if app.vol.is_none() {
        vec![if app.files.list.len() > 1 { ("n p o", "file") } else { ("o", "open") }]
    } else {
        // in priority order, since the end goes first on a narrow screen: the everyday keys (step, files, zoom,
        // colours, contrast) before the power ones (go to, jump)
        let mut h = vec![("Tab", "pane"), ("↑↓", "slice")];
        let base_4d = app.vol.as_ref().is_some_and(|v| v.nt > 1);
        if base_4d || app.selected().is_some_and(|l| l.vol.nt > 1) {
            h.push(("←→", "volume"));
        }
        play_hints(app, &mut h);
        // many files are opened to step through them (QC): stepping comes first
        if app.files.list.len() > 1 {
            h.push(("n p o", "file"));
        }
        h.extend([("z +", "zoom"), ("c", "colors"), ("w b", "contrast")]);
        if base_4d {
            h.push(("t", "time series"));
        }
        if !app.stack.layers.is_empty() {
            h.push(("L v", "layers"));
        }
        h.extend([("i", "header"), ("J", "sidecar")]);
        if app.files.list.len() < 2 {
            h.push(("o", "open"));
        }
        h.extend([(":", "go to"), ("'", "jump"), ("x", "hide")]);
        if app.display.gfx.is_some() {
            h.push(("g", if app.display.use_gfx { "half-blocks" } else { "images" }));
        }
        // last, so the first to go when the footer is narrow (the help lists it)
        h.push(("h j k l", "cursor"));
        h
    };
    let spans_of = |hs: &[(&str, &str)]| {
        let mut v: Vec<Span> = Vec::new();
        for (k, d) in hs.iter().chain(tail) {
            v.push(Span::styled(format!(" {k}"), theme::key()));
            v.push(Span::styled(format!(" {d}"), theme::dim()));
        }
        v.push(Span::raw(" "));
        v
    };
    let lw: usize = left.iter().map(|s| s.width()).sum();
    let width = |v: &Vec<Span>| v.iter().map(|s| s.width()).sum::<usize>();
    let mut right = spans_of(&hints);
    while lw + width(&right) >= r.width as usize && !hints.is_empty() {
        hints.pop();
        right = spans_of(&hints);
    }
    // the hints that fit, drawn again as buttons where they land: each key presses that key, and the words do too
    // when the hint has one key
    let buttons = |x0: u16| {
        let mut hits = app.pointer.hits.borrow_mut();
        let mut x = x0;
        let mut v: Vec<Span> = Vec::new();
        for (k, d) in hints.iter().chain(tail) {
            v.push(keys::label(" ".into(), theme::key(), None, &mut x, r.y, &mut hits.keys));
            v.extend(keys::keys(k, theme::key(), &mut x, r.y, &mut hits.keys));
            v.push(keys::label(" ".into(), theme::dim(), None, &mut x, r.y, &mut hits.keys));
            v.push(keys::label(d.to_string(), theme::dim(), keys::single(k), &mut x, r.y, &mut hits.keys));
        }
        v.push(Span::raw(" "));
        v
    };
    let rw = width(&right);
    if lw + rw < r.width as usize {
        left.push(Span::raw(" ".repeat(r.width as usize - lw - rw)));
        left.extend(buttons(r.x + (r.width as usize - rw) as u16));
    } else if lw == 0 {
        left = buttons(r.x);
    }
    f.render_widget(Paragraph::new(Line::from(left)), r);
}

/// Help sections, laid out in two columns (also the KEYS section of the man page).
pub const HELP: &[(&str, &[(&str, &str)])] = &[
    (
        "Move",
        &[
            ("Tab Shift-Tab", "next / previous pane, panel"),
            ("1 2 3", "Axial / Coronal / Sagittal"),
            ("↑ ↓", "next / previous slice"),
            ("PgUp PgDn", "±10 slices"),
            ("Home End", "first / last slice"),
            ("h j k l", "move the cursor ← ↓ ↑ →"),
            ("← →  [ ]", "volume, ±10 (selected layer)"),
            (":", "go to voxel i j k [t]"),
            ("'", "jump: pick labels on a grid"),
            ("n p", "next / previous file"),
            ("o", "pick a file, or browse"),
            ("click, drag", "put the cursor there"),
            ("wheel", "step slices in that pane"),
        ],
    ),
    (
        "Panes",
        &[
            ("x  X", "hide this pane / show all"),
            ("#  P", "crosshair · plane colours"),
            ("m  u", "lightbox · layer thumbnails"),
        ],
    ),
    (
        "Zoom",
        &[
            ("z  Enter", "zoom view on / off"),
            ("Esc Backspace", "back to the previous view"),
            ("double-click", "zoom view on / off"),
            ("+ -  wheel", "zoom in / out"),
            ("drag ⇧arrows", "pan"),
            ("overview", "click / drag: jump"),
            ("0  f", "fit · centre on cursor"),
        ],
    ),
    (
        "Display (selected layer)",
        &[
            ("c  C", "next / previous colormap"),
            ("w  W", "more / less contrast"),
            ("b  B", "brighter / darker"),
            ("right-drag", "↔ contrast, ↕ brightness"),
            ("r", "reset the window"),
            ("L  Tab", "window box: fine / exact"),
            ("R", "radiological / neurological"),
            ("g", "images ↔ half blocks"),
            ("s", "crisp voxels ↔ bilinear"),
            ("v  V", "show / hide layer, all layers"),
        ],
    ),
    (
        "Time series (4D)",
        &[
            ("t", "plot on / off"),
            ("click, drag", "go to that volume"),
            ("Space  < >", "play / pause · speed, reverse"),
            (".bval .bvec", "gradients strip (DWI)"),
        ],
    ),
    (
        "Panels",
        &[
            ("i  J  L", "header / sidecar / layers panel"),
            ("click a tab", "switch panel"),
            ("↑↓ PgUp PgDn", "scroll (layers: select)"),
            ("Esc", "close the panel"),
        ],
    ),
    (
        "",
        &[
            ("S  Y", "save as PNG · copy a link to it"),
            ("?  M", "this help · menus"),
            ("Ctrl-L", "redraw the screen"),
            ("q  Ctrl-C", "quit"),
        ],
    ),
];

/// How the panes are drawn right now (help and About say it).
fn renderer(app: &App) -> String {
    match (&app.display.gfx, app.display.use_gfx) {
        (Some(g), true) => format!("drawing with {} images", g.name()),
        (Some(g), false) => format!("drawing with half blocks ({} images available: g)", g.name()),
        (None, _) => "drawing with half blocks (no terminal image support detected)".into(),
    }
}

/// The About box (Help → About): what voxbox is, its version, how it is drawing, and where to read more. Like help,
/// any key or click closes it.
fn about(f: &mut Frame, app: &App, area: Rect) {
    let row = |k: &str, v: String| Line::from(vec![Span::styled(format!("{k:>9}  "), theme::dim()), Span::raw(v)]);
    let mut lines = vec![
        Line::from(vec![Span::styled("voxbox ", theme::heading()), Span::styled(crate::VERSION, theme::bold())]),
        // the package description up to its colon: "Terminal viewer for neuroimaging volumes"
        Line::from(crate::TAGLINE),
        Line::from(""),
        row("display", renderer(app)),
    ];
    if let Some(n) = &app.display.gfx_note {
        lines
            .push(Line::from(vec![Span::raw(" ".repeat(11)), Span::styled(n.clone(), Style::new().fg(theme::warn()))]));
    }
    lines.extend([
        row("keys", "? in the viewer, or the menus (M)".into()),
        row("guide", "man voxbox · docs/GUIDE.md".into()),
        row("terminal", "voxbox --detect (what it supports, how to get images)".into()),
        row("source", env!("CARGO_PKG_REPOSITORY").into()),
        row("licence", env!("CARGO_PKG_LICENSE").into()),
        Line::from(""),
        Line::styled("any key or click closes", theme::dim()),
    ]);
    // a click anywhere closes it: nothing under it is a button
    app.pointer.hits.borrow_mut().keys.clear();
    let w = lines.iter().map(|l| l.width()).max().unwrap_or(0) as u16;
    let h = lines.len() as u16;
    // the mark to the left of the text, where there is room for both (and colour to draw it in)
    let mark = LOGO_GAP + logo::W;
    let with_logo = !theme::plain() && area.width >= w + 4 + mark && area.height >= logo::H.max(h) + 2;
    let r = if with_logo { centered(area, w + 4 + mark, logo::H.max(h) + 2) } else { centered(area, w + 4, h + 2) };
    f.render_widget(Clear, r);
    let block = panel("about");
    let mut inner = block.inner(r).inner(ratatui::layout::Margin { horizontal: 1, vertical: 0 });
    f.render_widget(block, r);
    if with_logo {
        logo::draw(inner, f.buffer_mut(), app.display.mode, app.graphics());
        inner.x += mark;
        inner.width -= mark;
    }
    // not wrapped, so the box is exactly as tall as its lines and the last one (how to close it) always shows
    f.render_widget(Paragraph::new(lines), inner);
}

/// Columns between the mark (`logo`) and the text beside it.
const LOGO_GAP: u16 = 3;

fn help(f: &mut Frame, app: &App, area: Rect) {
    let section = |title: &str, items: &[(&str, &str)]| -> Vec<Line<'static>> {
        let mut v = Vec::new();
        if !title.is_empty() {
            v.push(Line::styled(title.to_string(), theme::heading()));
        }
        for (k, d) in items {
            let mut spans = vec![Span::styled(format!("{k:>13}  "), theme::key())];
            // `1 2 3`: each pane's key in its plane's colour (axial z, coronal y, sagittal x), as the pane titles
            if *k == "1 2 3" && app.display.plane_colors {
                spans = vec![Span::raw(" ".repeat(13 - k.len()))];
                for (j, axis) in [2, 1, 0].into_iter().enumerate() {
                    let st = Style::new().fg(theme::axis(axis, app.display.mode)).add_modifier(Modifier::BOLD);
                    spans.push(Span::styled(format!("{}", j + 1), st));
                    spans.push(Span::raw(if j < 2 { " " } else { "  " }));
                }
            }
            spans.push(Span::raw(d.to_string()));
            v.push(Line::from(spans));
        }
        v.push(Line::from(""));
        v
    };
    let mut left: Vec<Line> = Vec::new();
    let mut right: Vec<Line> = Vec::new();
    for (i, (t, items)) in HELP.iter().enumerate() {
        let col = if i < 3 { &mut left } else { &mut right };
        col.extend(section(t, items));
    }
    // no blank line under the last section of a column
    for col in [&mut left, &mut right] {
        if col.last().is_some_and(|l| l.width() == 0) {
            col.pop();
        }
    }
    // the columns side by side where they fit, else one under the other
    let colw = |c: &[Line]| c.iter().map(|l| l.width()).max().unwrap_or(0) as u16;
    let (lw, rw) = (colw(&left), colw(&right));
    let two = area.width >= lw + rw + 7;
    let rows = if two { left.len().max(right.len()) } else { left.len() + right.len() };
    // status lines span both columns at the bottom; the last says how to scroll when the keys don't all fit
    let mut bottom = vec![Line::styled(renderer(app), theme::dim())];
    if let Some(n) = &app.display.gfx_note {
        bottom.push(Line::styled(n.clone(), Style::new().fg(theme::warn())));
    }
    let overflow = rows + bottom.len() + 2 > area.height as usize;
    bottom.push(Line::styled(
        if overflow {
            "↑↓ PgUp PgDn wheel scroll · any other key or a click closes"
        } else {
            "click a key in the footer, a panel or the picker to press it · any key or click closes"
        },
        theme::dim(),
    ));
    // a click anywhere closes help: nothing under it is a button
    app.pointer.hits.borrow_mut().keys.clear();
    let bw = colw(&bottom);
    let w = if two { (lw + rw + 3).max(bw) } else { lw.max(rw).max(bw) };
    let r = centered(area, w + 4, (rows + bottom.len()) as u16 + 2);
    f.render_widget(Clear, r);
    let mut block = panel("keys");
    let inner = block.inner(r).inner(ratatui::layout::Margin { horizontal: 1, vertical: 0 });
    let [cols, foot] = Layout::vertical([Constraint::Min(1), Constraint::Length(bottom.len() as u16)]).areas(inner);
    // scrolled as far as the keys go (the offset is clamped here, since only drawing knows what fits)
    let max = rows.saturating_sub(cols.height as usize);
    app.pointer.hits.borrow_mut().help_max = max;
    let scroll = app.panels.help_scroll.min(max);
    let more = |s: &'static str| Line::styled(s, theme::key()).right_aligned();
    if scroll > 0 {
        block = block.title(more(" ↑ more "));
    }
    if scroll < max {
        block = block.title_bottom(more(" ↓ more "));
    }
    f.render_widget(block, r);
    let at = (scroll as u16, 0);
    if two {
        let [a, b] = Layout::horizontal([Constraint::Length(lw + 3), Constraint::Min(1)]).areas(cols);
        f.render_widget(Paragraph::new(left).scroll(at), a);
        f.render_widget(Paragraph::new(right).scroll(at), b);
    } else {
        left.extend(right);
        f.render_widget(Paragraph::new(left).scroll(at), cols);
    }
    f.render_widget(Paragraph::new(bottom).wrap(Wrap { trim: false }), foot);
}
