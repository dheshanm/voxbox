//! The file picker (`o`): the files given (or found), filtered by what is typed; a path, directory or glob replaces
//! the list.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};

use super::{centered, panel, theme};
use crate::app::{App, Purpose};

/// `s` cut to `w` columns from the left, so the file name stays visible: `…/anat/sub-01_T1w.nii.gz`.
fn tail(s: &str, w: usize) -> String {
    let n = s.chars().count();
    if n <= w || w < 2 {
        return s.to_string();
    }
    let keep: String = s.chars().skip(n - (w - 1)).collect();
    format!("…{keep}")
}

pub fn draw(f: &mut Frame, app: &App, area: Rect) {
    let Some(p) = &app.picker else { return };
    let matches = app.picker_matches();
    let w = area.width.saturating_sub(4).min(110);
    // input, note, blank, list, blank, keys + borders
    let h = (matches.len() as u16 + 7).clamp(10, area.height.saturating_sub(2).max(10));
    let r = centered(area, w, h);
    f.render_widget(Clear, r);
    let adding = p.purpose == Purpose::AddLayer;
    let list = app.picker_files();
    let n = list.len();
    let files = if n == 1 { "file" } else { "files" };
    let verb = if adding { "add a layer" } else { "open" };
    let title = if matches.len() == n {
        format!("{verb} · {n} {files}")
    } else {
        format!("{verb} · {} of {n} {files}", matches.len())
    };
    let inner_w = r.width.saturating_sub(2) as usize;
    let rows = r.height.saturating_sub(7) as usize;

    let mut lines = vec![Line::from(vec![
        Span::styled("› ", theme::key()),
        Span::raw(p.query.clone()),
        Span::styled("▏", Style::new().fg(theme::ACCENT)),
    ])];
    lines.push(match &p.note {
        Some((e, true)) => Line::styled(e.clone(), Style::new().fg(theme::CRIT)),
        Some((n, false)) => Line::styled(n.clone(), Style::new().fg(theme::ACCENT)),
        None => Line::styled("type to filter, or a path, directory or glob (**/*.nii.gz) + Enter", theme::dim()),
    });
    lines.push(Line::from(""));

    if matches.is_empty() {
        let msg = if p.query.trim().is_empty() { "no files" } else { "no match: Enter opens it as a path or glob" };
        lines.push(Line::styled(format!("  {msg}"), theme::dim()));
    }
    let sel = p.sel.min(matches.len().saturating_sub(1));
    let first = (sel + 1).saturating_sub(rows);
    for (row, &i) in matches.iter().enumerate().skip(first).take(rows) {
        let current = !adding && p.list.is_none() && i == app.file_idx;
        let mark = if current { Span::styled("● ", theme::key()) } else { Span::raw("  ") };
        let name = tail(&list[i].to_string_lossy(), inner_w.saturating_sub(3));
        let mut style = if current { theme::bold() } else { Style::new() };
        if row == sel {
            style = style.bg(theme::HEADER_BG).fg(theme::ACCENT).add_modifier(Modifier::BOLD);
        }
        lines.push(Line::from(vec![mark, Span::styled(format!("{name:<w$}", w = inner_w.saturating_sub(2)), style)]));
    }
    while lines.len() < r.height.saturating_sub(3) as usize {
        lines.push(Line::from(""));
    }
    lines.push(Line::from(vec![
        Span::styled("↑↓", theme::key()),
        Span::styled(" select  ", theme::dim()),
        Span::styled("Enter", theme::key()),
        Span::styled(if adding { " add  " } else { " open  " }, theme::dim()),
        Span::styled("Ctrl-U", theme::key()),
        Span::styled(" clear  ", theme::dim()),
        Span::styled("Esc", theme::key()),
        Span::styled(" close", theme::dim()),
    ]));
    f.render_widget(Paragraph::new(lines).block(panel(&title)), r);
}
