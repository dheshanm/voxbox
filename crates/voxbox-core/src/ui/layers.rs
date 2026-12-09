//! The layers panel (`L`): the base image and the layers over it, the selected one's details, and the keys.

use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use super::keys::{self, KeyHit};
use super::panes::num;
use super::theme;
use crate::app::App;
use crate::render::layer::{Layer, LayerT, Style as LStyle, label_id, sample_at};
use crate::vol::Volume;

/// `s` cut to `w` columns, keeping its end (file names differ at the end: `…_T1w.nii.gz`).
fn tail(s: &str, w: usize) -> String {
    let n = s.chars().count();
    if n <= w {
        return s.to_string();
    }
    if w < 2 {
        return s.chars().take(w).collect();
    }
    format!("…{}", s.chars().skip(n - (w - 1)).collect::<String>())
}

/// What a layer looks like, in a few words: `hot 3.1…8 · 70%`, `labels · outline · 60%`; for a 4D layer, the
/// volume it shows alongside base volume `t` (of `base_nt`): `· vol 7 of 0–39`.
pub fn style_summary(l: &Layer, t: usize, base_nt: usize) -> String {
    let rest = style_rest(l, t, base_nt);
    match &l.style {
        LStyle::Scalar { window, cmap, .. } => {
            format!("{} {}…{}{rest}", cmap.name(), num(window.lo as f64), num(window.hi as f64))
        }
        LStyle::Labels { outline, .. } => format!("labels{}{rest}", if *outline { " · outline" } else { "" }),
    }
}

/// The end of `style_summary`, after the window: the opacity unless full, and a 4D layer's volume.
pub fn style_rest(l: &Layer, t: usize, base_nt: usize) -> String {
    let o = l.style.opacity();
    let mut s = if o >= 1.0 { String::new() } else { format!(" · {:.0}%", o * 100.0) };
    if l.vol.nt > 1 {
        s.push_str(&format!(" · {}", super::vol_of(l.volume_index(t, base_nt), l.vol.nt)));
    }
    s
}

/// The value of a layer at the cursor, as shown: a number, or a label (`17 Left-Hippocampus`, `#17`); None
/// outside the layer or where it is transparent background.
pub fn value_text(app: &App, base: &Volume, l: &Layer) -> Option<String> {
    let v = sample_at(base, l, app.nav.cursor, app.nav.t);
    if v.is_nan() {
        return None;
    }
    match &l.style {
        LStyle::Scalar { .. } => Some(num(v as f64)),
        LStyle::Labels { lut, .. } => {
            let id = label_id(v)?;
            Some(match lut.name(id) {
                Some(n) => format!("{id} {n}"),
                None => format!("#{id}"),
            })
        }
    }
}

/// The swatch before a layer's value: `██ `.
pub const SWATCH: &str = "██ ";

/// A swatch of the colour layer `l` draws at the cursor in (a label's colour from its table, a value's from the
/// colour map), so the value or label name is linked to the colour on the image; None where it draws nothing.
pub fn value_swatch(app: &App, base: &Volume, l: &Layer) -> Option<Span<'static>> {
    let v = sample_at(base, l, app.nav.cursor, app.nav.t);
    let rgb = match &l.style {
        LStyle::Labels { lut, .. } => lut.color(label_id(v)?),
        LStyle::Scalar { window, cmap, .. } => {
            // NaN, 0 and values under the window are not drawn (see `Style::Scalar`)
            if v.is_nan() || v == 0.0 || v < window.lo {
                return None;
            }
            cmap.rgb(window.norm(v)?)
        }
    };
    Some(Span::styled(SWATCH, Style::new().fg(crate::render::cmap::term_color(rgb, app.display.mode))))
}

/// `s` cut to `w` columns, keeping its start.
fn head(s: &str, w: usize) -> String {
    if s.chars().count() <= w {
        return s.to_string();
    }
    if w < 2 {
        return s.chars().take(w).collect();
    }
    format!("{}…", s.chars().take(w - 1).collect::<String>())
}

/// What the panel shows for selection `sel`: the stack, the details and the key grid (kept apart so the caller
/// can drop the grid when space is short). For the mouse: `rows` gets (selection index, line index) of every line
/// of every stack row, `dots` the line of each row's show / hide dot, and `buttons` the grid's keys (x from the text's
/// left, y the grid's line).
struct Built {
    body: Vec<Line<'static>>,
    keys: Vec<Line<'static>>,
    rows: Vec<(usize, usize)>,
    stack: Vec<(usize, usize)>,
    dots: Vec<(usize, usize)>,
    buttons: Vec<KeyHit>,
}

/// Mouse targets of the layers panel, in its content's coordinates (x from the text's left, y the line).
#[derive(Default)]
pub struct Targets {
    /// (selection index, line) of every line of every stack row.
    pub rows: Vec<(usize, usize)>,
    /// (stack row, line) of every line of every stack row: where each row is, whatever image is in it (a drag
    /// reorders the stack before the panel is drawn again).
    pub stack: Vec<(usize, usize)>,
    /// (selection index, line) of each row's show / hide dot (columns 0–1).
    pub dots: Vec<(usize, usize)>,
    /// The key grid's buttons.
    pub buttons: Vec<KeyHit>,
}

fn build(app: &App, base: &Volume, sel: usize, width: usize) -> Built {
    let width = width.max(20);
    let mut out: Vec<Line<'static>> = Vec::new();
    let mut rows = Vec::new();
    let mut stack = Vec::new();
    let mut dots = Vec::new();
    let rule = || Line::styled("─".repeat(width), Style::new().fg(theme::faint()));

    // the stack, bottom first (the base wherever it has been moved to); two lines a row: name, then its look
    let bs = app.stack.layers.base();
    let nw = app.stack.layers.rows().to_string().len();
    let indent = 4 + nw; // "▶● 12 "
    for r in 0..app.stack.layers.rows() {
        let s = app.stack.layers.sel_at(r);
        let layer = s.checked_sub(1).and_then(|i| app.stack.layers.get(i));
        let (visible, path, look, tag) = match layer {
            Some(l) => (l.visible, &l.vol.path, style_summary(l, app.nav.t, base.nt), ""),
            None => {
                let pct = if bs.opacity < 1.0 { format!(" · {:.0}%", bs.opacity * 100.0) } else { String::new() };
                let vol =
                    if base.nt > 1 { format!(" · {}", super::vol_of(app.nav.t, base.nt)) } else { String::new() };
                let look = format!(
                    "{} {}…{}{pct}{vol}",
                    app.display.cmap.name(),
                    num(app.display.window.lo as f64),
                    num(app.display.window.hi as f64)
                );
                (bs.visible, &base.path, look, "base")
            }
        };
        let name = stem(path);
        let on = s == sel;
        let mut st = if visible { Style::new() } else { theme::dim() };
        if on {
            st = st.fg(theme::accent()).add_modifier(Modifier::BOLD);
        }
        let tagw = if tag.is_empty() { 0 } else { tag.chars().count() + 1 };
        let namew = width.saturating_sub(indent + tagw).max(4);
        let first = vec![
            Span::styled(
                format!("{}{} {:>nw$} ", if on { "▶" } else { " " }, if visible { "●" } else { "○" }, r + 1),
                if on { theme::key() } else { theme::dim() },
            ),
            Span::styled(format!("{:<namew$}", middle(&name, namew)), st),
            Span::styled(
                if tag.is_empty() { String::new() } else { format!(" {tag}") },
                Style::new().fg(theme::label_fg()),
            ),
        ];
        let mut second = vec![
            Span::raw(" ".repeat(indent)),
            Span::styled(head(&look, width.saturating_sub(indent)), if visible { Style::new() } else { theme::dim() }),
        ];
        // a colour bar of the map, when there is room after the look: the colours this row is drawn in
        let map = match layer {
            Some(l) => match &l.style {
                LStyle::Scalar { cmap, .. } => Some(*cmap),
                LStyle::Labels { .. } => None,
            },
            None => Some(app.display.cmap),
        };
        if let Some(cmap) = map
            && indent + look.chars().count() + 1 + super::COLOR_BAR <= width
        {
            second.push(Span::raw(" "));
            second.extend(super::color_bar(cmap, app.display.mode));
        }
        dots.push((s, out.len()));
        for spans in [first, second] {
            rows.push((s, out.len()));
            stack.push((r, out.len()));
            out.push(if on { highlight(spans, width) } else { Line::from(spans) });
        }
    }
    for ll in &app.stack.loads {
        let pct = ll.loading.as_ref().map_or(0.0, |l| l.fraction() * 100.0);
        let name = ll.spec.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        out.push(Line::styled(
            format!("      {} · loading {pct:.0}%", tail(&name, width.saturating_sub(20))),
            theme::dim(),
        ));
    }
    if let Some(e) = &app.stack.error {
        for part in wrap_plain(&format!("could not add a layer: {e}"), width) {
            out.push(Line::styled(part, Style::new().fg(theme::crit())));
        }
    }
    if app.stack.layers.is_empty() && app.stack.loads.is_empty() {
        out.push(Line::from(""));
        let msg = "No layers. Press a to add one (a statistical map, mask or segmentation), or start with \
                   --overlay / --labels.";
        for part in wrap_plain(msg, width) {
            out.push(Line::styled(part, theme::dim()));
        }
    }

    out.push(rule());
    details(app, base, sel, width, &mut out);
    let (keys, buttons) = key_grid(app, base, sel, width);
    Built { body: out, keys, rows, stack, dots, buttons }
}

/// A selected row's line: highlighted across the panel.
fn highlight(spans: Vec<Span<'static>>, width: usize) -> Line<'static> {
    let used: usize = spans.iter().map(|s| s.width()).sum();
    let bg = theme::row_bg();
    let mut v: Vec<Span<'static>> = spans.into_iter().map(|s| s.patch_style(bg)).collect();
    v.push(Span::styled(" ".repeat(width.saturating_sub(used)), bg));
    Line::from(v)
}

/// A file name without its image extension (`sub-01_T1w`), for the stack rows.
pub(super) fn stem(path: &std::path::Path) -> String {
    crate::vol::sidecar::stem(path)
        .or_else(|| path.file_name().map(|n| n.to_string_lossy().to_string()))
        .unwrap_or_default()
}

/// The folder a file is in, made absolute (a file opened as `dwi.nii.gz` is in the current directory), with `~`
/// for home. Lexical only: no file system calls while drawing.
fn folder_of(path: &std::path::Path) -> String {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    match abs.parent().filter(|p| !p.as_os_str().is_empty()) {
        Some(p) => super::picker::home(p),
        None => "/".into(),
    }
}

/// `s` cut to `w` columns in the middle, keeping both ends (`sub-01_ses-1…run-1_dwi`: subject and suffix).
pub(super) fn middle(s: &str, w: usize) -> String {
    let n = s.chars().count();
    if n <= w {
        return s.to_string();
    }
    if w < 3 {
        return s.chars().take(w).collect();
    }
    let head = (w - 1) / 2;
    let rest = w - 1 - head;
    format!("{}…{}", s.chars().take(head).collect::<String>(), s.chars().skip(n - rest).collect::<String>())
}

/// The selection's details: file, folder, grid, volume, labels, value at the cursor and warnings. Line counts
/// don't depend on the cursor, the volume or the window (so the panel keeps its height).
fn details(app: &App, base: &Volume, sel: usize, width: usize, out: &mut Vec<Line<'static>>) {
    let k = |s: &str| Span::styled(format!("{s:<8}"), theme::dim());
    let vw = width.saturating_sub(8);
    let kv = |out: &mut Vec<Line<'static>>, key: &str, val: &str, style: Style| {
        for (j, part) in wrap_plain(val, vw).into_iter().enumerate() {
            out.push(Line::from(vec![k(if j == 0 { key } else { "" }), Span::styled(part, style)]));
        }
    };
    let dim = |out: &mut Vec<Line<'static>>, s: &str| {
        out.extend(wrap_plain(s, width).into_iter().map(|p| Line::styled(p, theme::dim())));
    };
    // the full file name heads the details, across the panel, breaking after a BIDS `_` or `-`; the folder after
    // a `/`
    let file = |out: &mut Vec<Line<'static>>, p: &std::path::Path| {
        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        out.extend(wrap_at(&name, width, &['_', '-']).into_iter().map(|p| Line::styled(p, theme::bold())));
    };
    let folder = |out: &mut Vec<Line<'static>>, dir: &str| {
        for (j, part) in wrap_at(dir, vw, &['/']).into_iter().enumerate() {
            out.push(Line::from(vec![k(if j == 0 { "in" } else { "" }), Span::styled(part, theme::dim())]));
        }
    };
    match sel.checked_sub(1).and_then(|i| app.stack.layers.get(i)) {
        None => {
            let bs = app.stack.layers.base();
            file(out, &base.path);
            folder(out, &folder_of(&base.path));
            let val = head(&num(base.at(app.nav.cursor, app.nav.t) as f64), vw);
            out.push(Line::from(vec![k("value"), Span::styled(val, theme::bold())]));
            if base.nt > 1 {
                out.push(Line::from(vec![k("volume"), Span::raw(format!("{} of {}", app.nav.t, base.nt))]));
            }
            dim(out, "sets the grid the panes show, so it can't be removed");
            if !bs.visible {
                dim(out, "hidden: drawn black (Space or v shows it)");
            }
            if bs.below > 0 {
                let n = bs.below;
                out.push(Line::styled(
                    format!("{n} layer{} drawn under it", if n == 1 { "" } else { "s" }),
                    theme::dim(),
                ));
            }
        }
        Some(l) => {
            let v = &l.vol;
            file(out, &v.path);
            if folder_of(&v.path) == folder_of(&base.path) {
                folder(out, "the base's folder");
            } else {
                folder(out, &folder_of(&v.path));
            }
            let dims = v.canon.dims.map(|d| d.to_string()).join("×");
            let sp = v.canon.spacing.map(num).join("×");
            let grid = format!("{dims} · {sp} {}", v.hdr.space_unit());
            let note = l.grid_note(base);
            if grid.chars().count() + 3 + note.chars().count() <= vw {
                out.push(Line::from(vec![
                    k("grid"),
                    Span::raw(grid),
                    Span::styled(format!(" · {note}"), theme::dim()),
                ]));
            } else {
                kv(out, "grid", &grid, Style::new());
                kv(out, "", &note, theme::dim());
            }
            if v.nt > 1 {
                let shown = l.volume_index(app.nav.t, base.nt);
                let how = match l.t {
                    LayerT::Follow if v.nt == base.nt => "follows the base",
                    LayerT::Follow => "first (volume counts differ)",
                    LayerT::Fixed(_) => "fixed",
                };
                // one line whatever the numbers, so stepping never changes the panel's height
                out.push(Line::from(vec![k("volume"), Span::raw(head(&format!("{shown} of {} · {how}", v.nt), vw))]));
            }
            if let LStyle::Labels { lut, .. } = &l.style {
                let src = match &lut.source {
                    Some(p) => format!("{} ({} labels)", p.display(), lut.count()),
                    None => "generated colours (lut= to name labels)".into(),
                };
                kv(out, "lut", &src, Style::new());
            }
            let at = value_text(app, base, l).unwrap_or_else(|| "—".into());
            let what = if l.style.is_labels() { "label" } else { "value" };
            let mut line = vec![k(what)];
            let vw = match value_swatch(app, base, l) {
                Some(sw) => {
                    line.push(sw);
                    vw.saturating_sub(SWATCH.chars().count())
                }
                None => vw,
            };
            line.push(Span::styled(head(&at, vw), theme::bold()));
            out.push(Line::from(line));
            for n in l.notes(base) {
                for part in wrap_plain(&format!("⚠ {n}"), width) {
                    out.push(Line::styled(part, Style::new().fg(theme::warn())));
                }
            }
            if !l.visible {
                dim(out, "hidden (Space or v shows it)");
            }
        }
    }
}

/// The keys that do something for this selection, packed into as many columns as fit (column-major, each column
/// as wide as its own entries), and a button for each (y: the grid's line).
fn key_grid(app: &App, base: &Volume, sel: usize, width: usize) -> (Vec<Line<'static>>, Vec<KeyHit>) {
    let layer = sel.checked_sub(1).and_then(|i| app.stack.layers.get(i).map(|l| (i, l)));
    let mut items: Vec<(&str, &str)> =
        vec![("↑↓", "select"), ("⇧↑↓", "move"), ("Space", "show / hide"), ("+ -", "opacity")];
    if base.nt > 1 || layer.is_some_and(|(_, l)| l.vol.nt > 1) {
        items.push(("←→", "volume"));
    }
    if let Some((i, l)) = layer {
        if l.vol.nt > 1 {
            items.push(("f", if matches!(l.t, LayerT::Fixed(_)) { "follow base" } else { "pin here" }));
        }
        if app.can_promote(i) {
            items.push(("m", "make base"));
        }
        if l.style.is_labels() {
            items.extend([("e", "outline"), ("T", "label table")]);
        }
    }
    items.push(("a", "add"));
    if layer.is_some() {
        items.push(("d", "remove"));
    }
    items.push(("w b c r", "window, colours"));

    let cell = |(key, what): (&str, &str)| (key.chars().count(), what.chars().count());
    let n = items.len();
    // the most columns that fit, two spaces apart
    let (cols, nrows, widths) = (1..=n)
        .rev()
        .find_map(|c| {
            let nr = n.div_ceil(c);
            let c = n.div_ceil(nr);
            let widths: Vec<(usize, usize)> = (0..c)
                .map(|j| {
                    items[j * nr..((j + 1) * nr).min(n)]
                        .iter()
                        .map(|&it| cell(it))
                        .fold((0, 0), |a, b| (a.0.max(b.0), a.1.max(b.1)))
                })
                .collect();
            let total: usize = widths.iter().map(|(kw, dw)| kw + 1 + dw).sum::<usize>() + 2 * (c - 1);
            (total <= width || c == 1).then_some((c, nr, widths))
        })
        .unwrap_or((1, n, vec![(0, 0)]));
    let mut hits = Vec::new();
    let mut lines = Vec::new();
    for r in 0..nrows {
        let (mut x, y) = (0u16, r as u16);
        let mut spans = Vec::new();
        for (j, &(kw, dw)) in widths.iter().enumerate().take(cols) {
            let Some(&(key, what)) = items.get(j * nrows + r) else { break };
            let last = j + 1 == cols || items.get((j + 1) * nrows + r).is_none();
            let pad = kw.saturating_sub(key.chars().count());
            spans.push(keys::label(" ".repeat(pad), theme::key(), None, &mut x, y, &mut hits));
            spans.extend(keys::keys(key, theme::key(), &mut x, y, &mut hits));
            spans.push(keys::label(" ".into(), theme::key(), None, &mut x, y, &mut hits));
            spans.push(keys::label(what.to_string(), theme::dim(), keys::single(key), &mut x, y, &mut hits));
            if !last {
                let gap = dw.saturating_sub(what.chars().count()) + 2;
                spans.push(keys::label(" ".repeat(gap), theme::dim(), None, &mut x, y, &mut hits));
            }
        }
        lines.push(Line::from(spans));
    }
    (lines, hits)
}

/// Whether the key grid fits under the tallest selection's stack and details in `height` text lines; decided
/// once for all selections, so the grid doesn't come and go while ↑↓.
fn sizes(app: &App, base: &Volume, width: usize) -> (usize, usize) {
    (0..app.stack.layers.rows()).map(|r| app.stack.layers.sel_at(r)).fold((0, 0), |(b, k), sel| {
        let x = build(app, base, sel, width);
        (b.max(x.body.len()), k.max(x.keys.len()))
    })
}

/// The panel's lines for the current selection, fitting `height` text lines when possible, and its mouse targets.
pub fn lines(app: &App, base: &Volume, width: usize, height: usize, at: &mut Targets) -> Vec<Line<'static>> {
    let (body, keys) = sizes(app, base, width);
    let b = build(app, base, app.stack.sel, width);
    at.rows = b.rows;
    at.stack = b.stack;
    at.dots = b.dots;
    let mut out = b.body;
    if body + 1 + keys <= height {
        // keep the grid in the same place for every selection
        out.resize(body, Line::from(""));
        out.push(Line::styled("─".repeat(width.max(20)), Style::new().fg(theme::faint())));
        let top = out.len() as u16;
        at.buttons = b.buttons.into_iter().map(|(r, k)| (ratatui::layout::Rect { y: r.y + top, ..r }, k)).collect();
        out.extend(b.keys);
    }
    out
}

/// Lines the stack and the tallest selection's details take (without the key grid), at `width` text columns.
pub fn body_height(app: &App, base: &Volume, width: usize) -> usize {
    sizes(app, base, width).0
}

/// The layers panel's height (borders included) in a column `max_h` tall with `width` text columns: the tallest
/// selection's content, the key grid if it fits, and no more.
pub fn height(app: &App, base: &Volume, width: usize, max_h: u16) -> u16 {
    let inner = max_h.saturating_sub(2) as usize;
    let (body, keys) = sizes(app, base, width);
    let need = if body + 1 + keys <= inner { body + 1 + keys } else { body };
    (need.min(inner) as u16 + 2).min(max_h)
}

/// `s` wrapped to `width`, breaking after one of `seps` where it can (a path after `/`, a file name after `_`).
fn wrap_at(s: &str, width: usize, seps: &[char]) -> Vec<String> {
    let w = width.max(8);
    let mut out = Vec::new();
    let mut cur = String::new();
    for part in s.split_inclusive(seps) {
        if !cur.is_empty() && cur.chars().count() + part.chars().count() > w {
            out.push(std::mem::take(&mut cur));
        }
        cur.push_str(part);
        while cur.chars().count() > w {
            let head: String = cur.chars().take(w).collect();
            cur = cur.chars().skip(w).collect();
            out.push(head);
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Plain word-wrap (long words are split).
fn wrap_plain(s: &str, width: usize) -> Vec<String> {
    let w = width.max(8);
    let mut out = Vec::new();
    let mut cur = String::new();
    for word in s.split(' ') {
        let mut word = word.to_string();
        while word.chars().count() > w {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            let head: String = word.chars().take(w).collect();
            word = word.chars().skip(w).collect();
            out.push(head);
        }
        if cur.is_empty() {
            cur = word;
        } else if cur.chars().count() + 1 + word.chars().count() <= w {
            cur.push(' ');
            cur.push_str(&word);
        } else {
            out.push(std::mem::replace(&mut cur, word));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}
