//! The file picker (`o`, cold open, `a` / `T` in the layers panel): the files given (or found), filtered by what is
//! typed; or a directory browser, read one directory at a time. A path, directory or glob typed + Enter goes there.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};

use super::{centered, panel, theme};
use crate::app::{App, Purpose, Row, Tab};

/// `s` cut to `w` columns from the left, so the file name stays visible: `…/anat/sub-01_T1w.nii.gz`.
fn tail(s: &str, w: usize) -> String {
    let n = s.chars().count();
    if n <= w || w < 2 {
        return s.to_string();
    }
    let keep: String = s.chars().skip(n - (w - 1)).collect();
    format!("…{keep}")
}

/// `path` with the home directory shown as `~`.
pub(crate) fn home(path: &std::path::Path) -> String {
    if let Some(h) = std::env::var_os("HOME").filter(|h| !h.is_empty())
        && let Ok(rest) = path.strip_prefix(&h)
    {
        return if rest.as_os_str().is_empty() { "~".into() } else { format!("~/{}", rest.display()) };
    }
    path.display().to_string()
}

/// One list row: a mark (`●` for the file shown), the text, highlighted when selected.
fn row<'a>(text: String, style: Style, current: bool, selected: bool, w: usize) -> Line<'a> {
    let mark = if current { Span::styled("● ", theme::key()) } else { Span::raw("  ") };
    let mut style = if current { style.patch(theme::bold()) } else { style };
    if selected {
        style = style.bg(theme::HEADER_BG).fg(theme::ACCENT).add_modifier(Modifier::BOLD);
    }
    Line::from(vec![mark, Span::styled(format!("{text:<w$}"), style)])
}

pub fn draw(f: &mut Frame, app: &App, area: Rect) {
    let Some(p) = &app.picker else { return };
    let browse = p.tab == Tab::Browse;
    let n_rows = if browse { app.browse_rows().len() } else { app.picker_matches().len() };
    let w = area.width.saturating_sub(4).min(110);
    // input, note, blank, list, blank, keys + borders
    let h = (n_rows.max(1) as u16 + 7).clamp(10, area.height.saturating_sub(2).max(10));
    let r = centered(area, w, h);
    f.render_widget(Clear, r);
    let inner_w = r.width.saturating_sub(2) as usize;
    let rows = r.height.saturating_sub(7) as usize;
    let verb = match p.purpose {
        Purpose::Open => "open",
        Purpose::AddLayer => "add a layer",
        Purpose::Lut(_) => "colour table",
    };
    let title = if browse {
        format!("{verb} · {}", tail(&home(&p.browse.dir), inner_w.saturating_sub(verb.len() + 6)))
    } else {
        let n = app.picker_files().len();
        let files = if n == 1 { "file" } else { "files" };
        if n_rows == n { format!("{verb} · {n} {files}") } else { format!("{verb} · {n_rows} of {n} {files}") }
    };

    let mut lines = vec![Line::from(vec![
        Span::styled("› ", theme::key()),
        Span::raw(p.query.clone()),
        Span::styled("▏", Style::new().fg(theme::ACCENT)),
    ])];
    let hint = if browse {
        "type to filter (. for hidden) · ← up · → into · a path or glob + Enter"
    } else {
        "type to filter, or a path, directory or glob (**/*.nii.gz) + Enter"
    };
    lines.push(match &p.note {
        Some((e, true)) => Line::styled(e.clone(), Style::new().fg(theme::CRIT)),
        Some((n, false)) => Line::styled(n.clone(), Style::new().fg(theme::ACCENT)),
        None => Line::styled(hint, theme::dim()),
    });
    lines.push(Line::from(""));

    let sel = p.sel.min(n_rows.saturating_sub(1));
    let first = (sel + 1).saturating_sub(rows);
    let text_w = inner_w.saturating_sub(2);
    let name_w = inner_w.saturating_sub(3);
    if browse {
        let b = &p.browse;
        let entries = b.entries.as_deref().unwrap_or_default();
        let shown = (p.purpose == Purpose::Open && app.vol.is_some())
            .then(|| app.files.get(app.file_idx).map(|f| crate::app::absolute(f)))
            .flatten();
        let empty = match (&b.entries, &b.error) {
            (None, _) => Some(("reading…".to_string(), theme::dim())),
            (_, Some(e)) => Some((e.clone(), Style::new().fg(theme::CRIT))),
            _ if n_rows > 0 => None,
            _ if !p.query.trim().is_empty() => Some(("no match: Enter tries it as a path".into(), theme::dim())),
            _ if matches!(p.purpose, Purpose::Lut(_)) => Some(("no colour tables here".into(), theme::dim())),
            _ => Some(("no images here".into(), theme::dim())),
        };
        if let Some((msg, style)) = empty {
            lines.push(Line::styled(format!("  {msg}"), style));
        }
        for (i, r) in app.browse_rows().iter().enumerate().skip(first).take(rows) {
            let (text, style, current) = match *r {
                Row::Parent => ("../".to_string(), Style::new().fg(theme::ACCENT), false),
                Row::Entry(j) => {
                    let e = &entries[j];
                    if e.is_dir {
                        (format!("{}/", e.name), Style::new().fg(theme::ACCENT), false)
                    } else {
                        (e.name.clone(), Style::new(), shown.as_ref() == Some(&e.path))
                    }
                }
            };
            lines.push(row(tail(&text, name_w), style, current, i == sel, text_w));
        }
    } else {
        let list = app.picker_files();
        if n_rows == 0 {
            let msg = if p.query.trim().is_empty() { "no files" } else { "no match: Enter opens it as a path or glob" };
            lines.push(Line::styled(format!("  {msg}"), theme::dim()));
        }
        let matches = app.picker_matches();
        for (i, &j) in matches.iter().enumerate().skip(first).take(rows) {
            let current = p.purpose == Purpose::Open && p.list.is_none() && j == app.file_idx;
            let name = tail(&list[j].to_string_lossy(), name_w);
            lines.push(row(name, Style::new(), current, i == sel, text_w));
        }
    }
    while lines.len() < r.height.saturating_sub(3) as usize {
        lines.push(Line::from(""));
    }
    let enter = match p.purpose {
        Purpose::Open => "open",
        Purpose::AddLayer => "add",
        Purpose::Lut(_) => "use",
    };
    let mut keys: Vec<(&str, String)> = vec![("↑↓", "select".into()), ("Enter", enter.into())];
    if browse {
        keys.push(("←", "up".into()));
        if !matches!(p.purpose, Purpose::Lut(_)) {
            keys.push(("Ctrl-O", "all images in folder".into()));
        }
    } else {
        keys.push(("Ctrl-U", "clear".into()));
    }
    if app.has_files_tab() {
        keys.push(("Tab", if browse { "file list" } else { "browse" }.into()));
    }
    keys.push(("Esc", "close".into()));
    let mut spans = Vec::new();
    for (k, d) in keys {
        spans.push(Span::styled(k, theme::key()));
        spans.push(Span::styled(format!(" {d}  "), theme::dim()));
    }
    lines.push(Line::from(spans));
    f.render_widget(Paragraph::new(lines).block(panel(&title)), r);
}
