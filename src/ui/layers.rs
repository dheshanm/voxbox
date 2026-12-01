//! The layers panel (`L`): the base image and the layers over it, the selected one's details, and the keys.

use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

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
/// volume it shows alongside base volume `t` (of `base_nt`): `· vol 7/40`.
pub fn style_summary(l: &Layer, t: usize, base_nt: usize) -> String {
    let pct = |o: f32| if o >= 1.0 { String::new() } else { format!(" · {:.0}%", o * 100.0) };
    let mut s = match &l.style {
        LStyle::Scalar { window, cmap, opacity } => {
            format!("{} {}…{}{}", cmap.name(), num(window.lo as f64), num(window.hi as f64), pct(*opacity))
        }
        LStyle::Labels { opacity, outline, .. } => {
            format!("labels{}{}", if *outline { " · outline" } else { "" }, pct(*opacity))
        }
    };
    if l.vol.nt > 1 {
        s.push_str(&format!(" · vol {}/{}", l.volume_index(t, base_nt), l.vol.nt));
    }
    s
}

/// The value of a layer at the cursor, as shown: a number, or a label (`17 Left-Hippocampus`, `#17`); None
/// outside the layer or where it is transparent background.
pub fn value_text(app: &App, base: &Volume, l: &Layer) -> Option<String> {
    let v = sample_at(base, l, app.cursor, app.t);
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

/// The panel's lines. `rows` receives (selection index, line index) of each layer row, for the mouse.
pub fn lines(app: &App, base: &Volume, width: usize, rows: &mut Vec<(usize, usize)>) -> Vec<Line<'static>> {
    let mut out: Vec<Line<'static>> = Vec::new();
    let k = |s: &str| Span::styled(format!("{s:<8}"), theme::dim());
    // one row per layer, base first (bottom of the stack)
    let row = |sel: usize, visible: bool, name: String, look: String, tag: &str| -> Line<'static> {
        let on = app.sel == sel;
        let mark = if on { "▶" } else { " " };
        let dot = if visible { "●" } else { "○" };
        let lookw = look.chars().count();
        let tagw = tag.chars().count();
        let namew = width.saturating_sub(7 + lookw + tagw + 2).max(6);
        let mut st = if visible { Style::new() } else { theme::dim() };
        if on {
            st = st.fg(theme::ACCENT).add_modifier(Modifier::BOLD);
        }
        Line::from(vec![
            Span::styled(
                format!("{mark}{dot} {:>2} ", app.layers.row_of(sel) + 1),
                if on { theme::key() } else { theme::dim() },
            ),
            Span::styled(format!("{:<namew$} ", tail(&name, namew)), st),
            Span::styled(look, if visible { Style::new() } else { theme::dim() }),
            Span::styled(format!(" {tag}"), theme::dim()),
        ])
    };
    // the stack, bottom first (the base wherever it has been moved to)
    let bs = app.layers.base();
    for r in 0..app.layers.rows() {
        let sel = app.layers.sel_at(r);
        rows.push((sel, out.len()));
        out.push(match sel.checked_sub(1).and_then(|i| app.layers.get(i)) {
            Some(l) => row(sel, l.visible, l.name(), style_summary(l, app.t, base.nt), ""),
            None => {
                let pct = if bs.opacity < 1.0 { format!(" · {:.0}%", bs.opacity * 100.0) } else { String::new() };
                let vol = if base.nt > 1 { format!(" · vol {}/{}", app.t, base.nt) } else { String::new() };
                let look = format!(
                    "{} {}…{}{pct}{vol}",
                    app.cmap.name(),
                    num(app.window.lo as f64),
                    num(app.window.hi as f64)
                );
                row(0, bs.visible, base.name(), look, "base")
            }
        });
    }
    for ll in &app.layer_loads {
        let pct = ll.loading.as_ref().map_or(0.0, |l| l.fraction() * 100.0);
        let name = ll.spec.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        out.push(Line::styled(
            format!("      {} · loading {pct:.0}%", tail(&name, width.saturating_sub(24))),
            theme::dim(),
        ));
    }
    if let Some(e) = &app.layer_error {
        for part in wrap_plain(&format!("could not add a layer: {e}"), width) {
            out.push(Line::styled(part, Style::new().fg(theme::CRIT)));
        }
    }
    if app.layers.is_empty() && app.layer_loads.is_empty() {
        out.push(Line::from(""));
        out.push(Line::styled("No layers. Press a to add one (a statistical map, mask or", theme::dim()));
        out.push(Line::styled("segmentation), or start with --overlay / --labels.", theme::dim()));
    }

    // details of the selected layer
    out.push(Line::from(""));
    match app.selected() {
        None => {
            out.push(Line::from(vec![k("base"), Span::styled(base.name(), theme::bold())]));
            out.push(Line::from(vec![k("value"), Span::raw(num(base.at(app.cursor, app.t) as f64))]));
            if base.nt > 1 {
                out.push(Line::from(vec![k("volume"), Span::raw(format!("{} of {}", app.t, base.nt))]));
            }
            let keys = if base.nt > 1 { "w b c r ←→" } else { "w b c r" };
            out.push(Line::styled(format!("{keys} act on the base image"), theme::dim()));
            out.push(Line::styled("it sets the grid the panes show, so it can't be removed", theme::dim()));
            if !bs.visible {
                out.push(Line::styled("hidden: drawn black (Space or v shows it)", theme::dim()));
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
            out.push(Line::from(vec![k("layer"), Span::styled(l.name(), theme::bold())]));
            for part in wrap_plain(&v.path.display().to_string(), width.saturating_sub(8)) {
                out.push(Line::from(vec![k(""), Span::styled(part, theme::dim())]));
            }
            let dims = v.canon.dims.map(|d| d.to_string()).join("×");
            let sp = v.canon.spacing.map(num).join("×");
            out.push(Line::from(vec![k("grid"), Span::raw(format!("{dims} · {sp} {}", v.hdr.space_unit()))]));
            out.push(Line::from(vec![k(""), Span::styled(l.grid_note(base), theme::dim())]));
            if v.nt > 1 {
                let shown = l.volume_index(app.t, base.nt);
                let how = match l.t {
                    LayerT::Follow if v.nt == base.nt => "follows the base",
                    LayerT::Follow => "first (volume counts differ)",
                    LayerT::Fixed(_) => "fixed",
                };
                out.push(Line::from(vec![k("volume"), Span::raw(format!("{shown} of {} · {how}", v.nt))]));
                let f = if matches!(l.t, LayerT::Fixed(_)) { "f: follow the base" } else { "f: pin it here" };
                out.push(Line::from(vec![k(""), Span::styled(format!("←→ step it · {f}"), theme::dim())]));
            }
            if let LStyle::Labels { lut, .. } = &l.style {
                let src = match &lut.source {
                    Some(p) => format!("{} ({} labels)", p.display(), lut.count()),
                    None => "generated colours (lut= to name labels)".into(),
                };
                for (j, part) in wrap_plain(&src, width.saturating_sub(8)).into_iter().enumerate() {
                    out.push(Line::from(vec![k(if j == 0 { "lut" } else { "" }), Span::raw(part)]));
                }
            }
            let at = value_text(app, base, l).unwrap_or_else(|| "—".into());
            let what = if l.style.is_labels() { "label" } else { "value" };
            out.push(Line::from(vec![k(what), Span::styled(at, theme::bold())]));
            for n in l.notes(base) {
                out.push(Line::styled(format!("⚠ {n}"), Style::new().fg(theme::WARN)));
            }
            if !l.visible {
                out.push(Line::styled("hidden (Space or v shows it)", theme::dim()));
            }
            if app.can_promote(app.sel - 1) {
                out.push(Line::styled("m makes it the base (they trade places)", theme::dim()));
            }
        }
    }

    out.push(Line::from(""));
    let keys: &[(&str, &str)] = &[
        ("↑↓", "select"),
        ("Space", "show / hide"),
        ("+ -", "opacity"),
        ("⇧↑↓", "move"),
        ("←→", "volume of the selection (4D)"),
        ("f", "follow the base's volume / pin"),
        ("m", "make it the base"),
        ("e", "outline (labels)"),
        ("a", "add"),
        ("d", "remove"),
        ("w b c r", "window, colours of the selection"),
    ];
    for (key, what) in keys {
        out.push(Line::from(vec![
            Span::styled(format!("{key:>8}  "), theme::key()),
            Span::styled(*what, theme::dim()),
        ]));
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
