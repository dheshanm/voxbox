//! The file picker (`o`, cold open, `a` / `T` in the layers panel): the files given (or found), filtered by what is
//! typed; or a directory browser, read one directory at a time. A path, directory or glob typed + Enter goes there.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};

use super::{centered, keys, panel, theme};
use crate::app::{App, Device, Purpose, Row, Tab};

/// Where each folder name of the title's path sits, and the folder it stands for: `shown` is `full` (the browsed
/// `dir` as `home` writes it) as drawn from column `x0`, maybe cut at the left (`…/sub-01/anat`). The folder shown
/// itself and the cut-off part are left out.
fn crumbs(dir: &std::path::Path, full: &str, shown: &str, x0: u16, y: u16) -> Vec<(std::path::PathBuf, Rect)> {
    let chars: Vec<char> = full.chars().collect();
    let n = chars.len();
    // names as char ranges: the root `/` (or `~`), then each name between slashes
    let mut segs = Vec::new();
    let mut start = 0;
    if chars.first() == Some(&'/') {
        segs.push((0, 1));
        start = 1;
    }
    for name in chars[start..].split(|c| *c == '/') {
        if !name.is_empty() {
            segs.push((start, start + name.len()));
        }
        start += name.len() + 1;
    }
    // a cut path starts with `…` in place of the first `shift` chars less one
    let cut = shown != full;
    let shift = if cut { n + 1 - shown.chars().count() } else { 0 };
    let col = |i: usize| if cut { 1 + i - shift } else { i } as u16;
    let ancestors: Vec<&std::path::Path> = dir.ancestors().collect();
    let m = segs.len();
    segs.iter()
        .enumerate()
        .take(m.saturating_sub(1))
        .filter_map(|(k, &(s, e))| {
            let folder = ancestors.get(m - 1 - k)?;
            let s = s.max(shift);
            (s < e).then(|| (folder.to_path_buf(), Rect::new(x0 + col(s), y, (e - s) as u16, 1)))
        })
        .collect()
}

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

/// One list row: a mark (`✓` for a file marked with Space, else `●` for the file shown), the text, highlighted when
/// selected.
fn row<'a>(text: String, style: Style, current: bool, marked: bool, selected: bool, w: usize) -> Line<'a> {
    let mark = if marked {
        Span::styled("✓ ", theme::key())
    } else if current {
        Span::styled("● ", theme::key())
    } else {
        Span::raw("  ")
    };
    let mut style = if current { style.patch(theme::bold()) } else { style };
    if selected {
        style = style.patch(theme::row_bg()).fg(theme::accent()).add_modifier(Modifier::BOLD);
    }
    Line::from(vec![mark, Span::styled(format!("{text:<w$}"), style)])
}

pub fn draw(f: &mut Frame, app: &App, area: Rect) {
    let Some(p) = &app.files.picker else { return };
    let browse = p.tab == Tab::Browse;
    let n_rows = if browse { app.browse_rows().len() } else { app.picker_matches().len() };
    let w = area.width.saturating_sub(4).min(110);
    // input, note, blank, list, blank, keys + borders
    let h = (n_rows.max(1) as u16 + 7).clamp(10, area.height.saturating_sub(2).max(10));
    let r = centered(area, w, h);
    f.render_widget(Clear, r);
    let mut hits = app.pointer.hits.borrow_mut();
    // modal: only the picker's own buttons (a click on the footer under it must not type into the query)
    hits.keys.clear();
    let inner_w = r.width.saturating_sub(2) as usize;
    let rows = r.height.saturating_sub(7) as usize;
    let verb = match p.purpose {
        Purpose::Open => "open",
        Purpose::AddLayer => "add a layer",
        Purpose::Lut(_) => "colour table",
    };
    let n_marked = p.marked.len();
    let marks = if n_marked > 0 { format!(" · {n_marked} marked") } else { String::new() };
    let marked: std::collections::HashSet<&std::path::Path> = p.marked.iter().map(|m| m.as_path()).collect();
    let title = if browse {
        let full = home(&p.browse.dir);
        let shown = tail(&full, inner_w.saturating_sub(verb.len() + 6 + marks.chars().count()));
        // the title starts after the corner and a space; each folder name in it is a click away
        let x0 = r.x + 2 + format!("{verb} · ").chars().count() as u16;
        hits.picker_crumbs = crumbs(&p.browse.dir, &full, &shown, x0, r.y)
            .into_iter()
            .map(|(d, c)| (d, c.intersection(r)))
            .filter(|(_, c)| !c.is_empty())
            .collect();
        format!("{verb} · {shown}{marks}")
    } else {
        let n = app.picker_files().len();
        let files = if n == 1 { "file" } else { "files" };
        if n_rows == n {
            format!("{verb} · {n} {files}{marks}")
        } else {
            format!("{verb} · {n_rows} of {n} {files}{marks}")
        }
    };
    let can_mark = !matches!(p.purpose, Purpose::Lut(_));

    let mut lines = vec![Line::from(vec![
        Span::styled("› ", theme::key()),
        Span::raw(p.query.clone()),
        Span::styled("▏", Style::new().fg(theme::accent())),
    ])];
    let hint = match (browse, can_mark) {
        (true, true) => "type to filter (. for hidden) · ← up · → into · Space marks · a path or glob + Enter",
        (true, false) => "type to filter (. for hidden) · ← up · → into · a path or glob + Enter",
        (false, true) => "type to filter, or a path, directory or glob (**/*.nii.gz) + Enter · Space marks",
        (false, false) => "type to filter, or a path, directory or glob (**/*.nii.gz) + Enter",
    };
    lines.push(match &p.note {
        Some((e, true)) => Line::styled(e.clone(), Style::new().fg(theme::crit())),
        Some((n, false)) => Line::styled(n.clone(), Style::new().fg(theme::accent())),
        None => Line::styled(hint, theme::dim()),
    });
    lines.push(Line::from(""));

    let sel = p.sel.min(n_rows.saturating_sub(1));
    let first = (sel + 1).saturating_sub(rows);
    let text_w = inner_w.saturating_sub(2);
    let name_w = inner_w.saturating_sub(3);
    // the next line's screen row (the list's rows are clickable)
    let line_y = |lines: &Vec<Line>| r.y + 1 + lines.len() as u16;
    let row_rect = |y: u16| Rect::new(r.x + 1, y, inner_w as u16, 1);
    if browse {
        let b = &p.browse;
        let entries = b.entries.as_deref().unwrap_or_default();
        let series = app.browse_series();
        let shown = (p.purpose == Purpose::Open && app.vol.is_some())
            .then(|| app.files.list.get(app.files.idx).map(|f| crate::app::absolute(f)))
            .flatten();
        let empty = match (&b.entries, &b.error) {
            (None, _) => Some(("reading…".to_string(), theme::dim())),
            (_, Some(e)) => Some((e.clone(), Style::new().fg(theme::crit()))),
            _ if n_rows > 0 => None,
            _ if !p.query.trim().is_empty() => Some(("no match: Enter tries it as a path".into(), theme::dim())),
            _ if matches!(p.purpose, Purpose::Lut(_)) => Some(("no colour tables here".into(), theme::dim())),
            _ => Some(("no images here".into(), theme::dim())),
        };
        if let Some((msg, style)) = empty {
            lines.push(Line::styled(format!("  {msg}"), style));
        }
        for (i, r) in app.browse_rows().iter().enumerate().skip(first).take(rows) {
            let (text, style, current, mark) = match *r {
                Row::Parent => ("../".to_string(), Style::new().fg(theme::accent()), false, false),
                Row::Device(d) => {
                    let what = match d {
                        Device::Files => "⇪ files from this computer…",
                        Device::Folder => "⇪ a folder from this computer…",
                    };
                    (what.to_string(), Style::new().fg(theme::accent()), false, false)
                }
                Row::Series(k) => match series.as_ref().and_then(|s| s.get(k)) {
                    Some(g) => {
                        let current = shown.as_ref().is_some_and(|f| g.files.contains(f));
                        let mark = g.files.first().is_some_and(|f| marked.contains(f.as_path()));
                        (g.label(), Style::new(), current, mark)
                    }
                    None => (String::new(), Style::new(), false, false),
                },
                Row::Entry(j) => {
                    let e = &entries[j];
                    if e.is_dir {
                        (format!("{}/", e.name), Style::new().fg(theme::accent()), false, false)
                    } else {
                        let current = shown.as_ref() == Some(&e.path);
                        (e.name.clone(), Style::new(), current, marked.contains(e.path.as_path()))
                    }
                }
            };
            hits.picker_rows.push((i, row_rect(line_y(&lines))));
            lines.push(row(tail(&text, name_w), style, current, mark, i == sel, text_w));
        }
    } else {
        let list = app.picker_files();
        if n_rows == 0 {
            let msg = if p.query.trim().is_empty() { "no files" } else { "no match: Enter opens it as a path or glob" };
            lines.push(Line::styled(format!("  {msg}"), theme::dim()));
        }
        let matches = app.picker_matches();
        for (i, &j) in matches.iter().enumerate().skip(first).take(rows) {
            let current = p.purpose == Purpose::Open && p.list.is_none() && j == app.files.idx;
            let name = tail(&list[j].to_string_lossy(), name_w);
            let mark = n_marked > 0 && marked.contains(crate::app::absolute(&list[j]).as_path());
            hits.picker_rows.push((i, row_rect(line_y(&lines))));
            lines.push(row(name, Style::new(), current, mark, i == sel, text_w));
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
    let enter = if n_marked > 0 { format!("{enter} {n_marked}") } else { enter.to_string() };
    let mut key_hints: Vec<(&str, String)> = vec![("↑↓", "select".into()), ("Enter", enter)];
    if can_mark {
        key_hints.push(("Space", "mark".into()));
    }
    if browse {
        key_hints.push(("←", "up".into()));
        if !matches!(p.purpose, Purpose::Lut(_)) {
            key_hints.push(("Ctrl-O", "all images in folder".into()));
        }
    } else {
        key_hints.push(("Ctrl-U", "clear".into()));
    }
    if app.has_files_tab() {
        key_hints.push(("Tab", if browse { "file list" } else { "browse" }.into()));
    }
    key_hints.push(("Esc", "close".into()));
    let (mut x, y) = (r.x + 1, line_y(&lines));
    let mut spans = Vec::new();
    for (k, d) in key_hints {
        spans.extend(keys::keys(k, theme::key(), &mut x, y, &mut hits.keys));
        spans.push(keys::label(" ".into(), theme::dim(), None, &mut x, y, &mut hits.keys));
        spans.push(keys::label(d, theme::dim(), keys::single(k), &mut x, y, &mut hits.keys));
        spans.push(keys::label("  ".into(), theme::dim(), None, &mut x, y, &mut hits.keys));
    }
    // buttons past the right border don't count
    hits.keys.retain(|k| k.0.right() < r.right());
    lines.push(Line::from(spans));
    f.render_widget(Paragraph::new(lines).block(panel(&title)), r);
}
