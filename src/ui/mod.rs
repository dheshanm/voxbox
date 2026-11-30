//! Drawing: header line, pane grid (or loading / error screen), footer, help overlay.

pub mod panes;
pub mod theme;

use ratatui::Frame;
use ratatui::layout::{Constraint, Flex, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Gauge, Paragraph, Wrap};

use crate::app::App;

pub fn draw(f: &mut Frame, app: &App) {
    let [head, body, foot] =
        Layout::vertical([Constraint::Length(1), Constraint::Min(1), Constraint::Length(1)]).areas(f.area());
    header(f, app, head);
    match (&app.vol, &app.error, &app.loading) {
        (Some(v), _, _) => panes::draw(f, app, v, body),
        (None, Some(e), _) => {
            let r = centered(body, 80, 6);
            let p = Paragraph::new(vec![
                Line::styled(format!("cannot open {}", app.file), theme::bold()),
                Line::from(""),
                Line::styled(e.clone(), Style::new().fg(theme::CRIT)),
            ])
            .wrap(Wrap { trim: false })
            .block(panel("error"));
            f.render_widget(p, r);
        }
        (None, None, Some(l)) => {
            let r = centered(body, 60, 3);
            let mb = l.total as f64 / 1e6;
            let g = Gauge::default()
                .block(panel("loading"))
                .gauge_style(Style::new().fg(theme::ACCENT).bg(theme::HEADER_BG))
                .ratio(l.fraction())
                .label(format!("{:.0}% of {mb:.1} MB", l.fraction() * 100.0));
            f.render_widget(g, r);
        }
        (None, None, None) => {}
    }
    footer(f, app, foot);
    if app.show_help {
        help(f, app, f.area());
    }
}

/// Panel whose border shows keyboard focus.
pub fn panel_focus(title: &str, focused: bool) -> Block<'_> {
    let b = panel(title);
    if focused { b.border_style(Style::new().fg(theme::ACCENT)).border_type(BorderType::Thick) } else { b }
}

/// Standard bordered panel with a title.
pub fn panel(title: &str) -> Block<'_> {
    let b = Block::new()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(theme::BORDER));
    if title.is_empty() {
        b
    } else {
        b.title(Span::styled(format!(" {title} "), Style::new().fg(theme::ACCENT).add_modifier(Modifier::BOLD)))
    }
}

fn centered(r: Rect, w: u16, h: u16) -> Rect {
    let [r] = Layout::vertical([Constraint::Length(h.min(r.height))]).flex(Flex::Center).areas(r);
    let [r] = Layout::horizontal([Constraint::Length(w.min(r.width))]).flex(Flex::Center).areas(r);
    r
}

fn header(f: &mut Frame, app: &App, r: Rect) {
    let sep = || Span::styled(" │ ", Style::new().fg(theme::FAINT));
    let mut spans = vec![Span::styled(" voxbox ", Style::new().fg(theme::ACCENT).add_modifier(Modifier::BOLD))];
    match &app.vol {
        Some(v) => {
            let h = &v.hdr;
            let sh = h.shape();
            spans.push(Span::styled(v.name(), theme::bold()));
            if v.nt > 1 {
                spans.push(sep());
                spans.push(Span::styled(
                    format!("vol {}/{}", app.t + 1, v.nt),
                    Style::new().fg(theme::ACCENT).add_modifier(Modifier::BOLD),
                ));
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
            spans.push(sep());
            spans.push(Span::raw(format!("{}→RAS", v.canon.code())));
            if v.canon.oblique {
                spans.push(Span::styled(format!(" oblique {:.0}°", v.canon.obliquity), Style::new().fg(theme::WARN)));
            }
        }
        None => spans.push(Span::styled(app.file.clone(), theme::bold())),
    }
    if app.vol.is_some() {
        spans.push(sep());
        let mode = match app.graphics() {
            Some(g) => format!("{}{}", g.name(), if app.smooth { "" } else { " · nearest" }),
            None => "half-blocks".into(),
        };
        spans.push(Span::styled(mode, theme::dim()));
    }
    f.render_widget(Paragraph::new(Line::from(spans)).style(Style::new().bg(theme::HEADER_BG)), r);
}

fn footer(f: &mut Frame, app: &App, r: Rect) {
    let mut left = match &app.vol {
        Some(v) => panes::cursor_spans(app, v),
        None => vec![],
    };
    let mut hints: Vec<(&str, &str)> = vec![("Tab", "pane"), ("↑↓", "slice")];
    if app.vol.as_ref().is_some_and(|v| v.nt > 1) {
        hints.push(("←→", "volume"));
    }
    hints.extend([("x", "hide"), ("z", "zoom")]);
    if app.gfx.is_some() {
        hints.push(("g", if app.use_gfx { "half-blocks" } else { "images" }));
    }
    hints.extend([("?", "help"), ("q", "quit")]);
    let mut right: Vec<Span> = Vec::new();
    for (k, d) in hints {
        right.push(Span::styled(format!(" {k}"), theme::key()));
        right.push(Span::styled(format!(" {d}"), theme::dim()));
    }
    right.push(Span::raw(" "));
    let lw: usize = left.iter().map(|s| s.width()).sum();
    let rw: usize = right.iter().map(|s| s.width()).sum();
    if lw + rw < r.width as usize {
        left.push(Span::raw(" ".repeat(r.width as usize - lw - rw)));
        left.extend(right);
    } else if lw == 0 {
        left = right;
    }
    f.render_widget(Paragraph::new(Line::from(left)), r);
}

const HELP: &[(&str, &str)] = &[
    ("Tab / Shift-Tab", "next / previous pane"),
    ("1 2 3", "focus Axial / Coronal / Sagittal (shows it if hidden)"),
    ("↑ ↓  k j", "next / previous slice in the active pane"),
    ("PgUp PgDn", "±10 slices"),
    ("Home End", "first / last slice"),
    ("← →  h l", "previous / next volume (4D)"),
    ("[ ]", "±10 volumes"),
    ("x", "hide the active pane"),
    ("X", "show all panes"),
    ("z  Enter", "maximise / restore the active pane"),
    ("+", "toggle the crosshair"),
    ("g", "images (kitty/sixel/iTerm2) ↔ half blocks"),
    ("s", "smooth / nearest-voxel enlarging (images)"),
    ("?", "this help"),
    ("q  Esc  Ctrl-C", "quit"),
];

fn help(f: &mut Frame, app: &App, area: Rect) {
    let mut lines = vec![
        Line::styled("All panes show the slice through one shared cursor.", theme::dim()),
        Line::styled("Stepping the active pane moves the cursor; the others follow.", theme::dim()),
        Line::from(""),
    ];
    for (k, d) in HELP {
        lines.push(Line::from(vec![Span::styled(format!("{k:>16}  "), theme::key()), Span::raw(*d)]));
    }
    lines.push(Line::from(""));
    let mode = match (&app.gfx, app.use_gfx) {
        (Some(g), true) => format!("drawing with {} images", g.name()),
        (Some(g), false) => format!("drawing with half blocks ({} images available: g)", g.name()),
        (None, _) => "drawing with half blocks (no terminal image support detected)".into(),
    };
    lines.push(Line::styled(mode, theme::dim()));
    if let Some(n) = &app.gfx_note {
        lines.push(Line::styled(n.clone(), Style::new().fg(theme::WARN)));
    }
    lines.push(Line::styled("any key closes", theme::dim()));
    let w = lines.iter().map(|l| l.width()).max().unwrap_or(0).max(60) as u16 + 4;
    let r = centered(area, w, lines.len() as u16 + 2);
    f.render_widget(Clear, r);
    f.render_widget(Paragraph::new(lines).block(panel("keys")), r);
}
