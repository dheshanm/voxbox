//! The menubar (File, View, …) on the top row, and the open menu's box under its title. Every row shows the key that
//! does the same thing, so the menus teach the keys. Clicks and keys are handled in `App` (`menu_mouse`, `menu_key`).

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};

use super::{panel, theme};
use crate::action::{Action, Item, MENUS};
use crate::app::App;
use crate::render::gfx::Job;

/// The app's name at the left of the bar, before the menus (it moves here from the header, which then describes only
/// the open image).
const BRAND: &str = " voxbox ";

/// Where each title sits on a bar at the top of `area`: ` File ` ` View ` …, after the app's name.
pub fn title_rects(area: Rect) -> Vec<Rect> {
    let mut x = area.x + BRAND.len() as u16;
    MENUS
        .iter()
        .map(|(name, _)| {
            let w = name.chars().count() as u16 + 2;
            let r = Rect::new(x, area.y, w, 1).intersection(area);
            x = x.saturating_add(w);
            r
        })
        .collect()
}

/// The open menu's box (in the whole screen `area`), under its title, kept on screen; None when no menu is open.
/// The panes ask for it before drawing, to keep terminal images out of it.
pub fn drop_rect(app: &App, area: Rect) -> Option<Rect> {
    let m = app.panels.menu?;
    let items = MENUS[m.top].1;
    let (lw, kw) = widths(items);
    // border, a blank, the tick, the label, a gap, the key, a blank, border
    let w = (1 + 1 + 2 + lw + 3 + kw + 1 + 1).min(area.width);
    let h = (items.len() as u16 + 2).min(area.height.saturating_sub(1));
    let title = title_rects(area)[m.top];
    let x = title.x.min(area.right().saturating_sub(w)).max(area.x);
    let r = Rect::new(x, area.y + 1, w, h).intersection(area);
    (!r.is_empty()).then_some(r)
}

/// The widest label and the widest key of a menu's rows.
fn widths(items: &[Item]) -> (u16, u16) {
    items
        .iter()
        .filter_map(|i| match i {
            Item::Act(label, a) => Some((label.chars().count() as u16, a.key().chars().count() as u16)),
            Item::Sep => None,
        })
        .fold((0, 0), |(l, k), (a, b)| (l.max(a), k.max(b)))
}

/// Drop the images a menu box covers: terminal images are drawn over the text, so they would hide it.
pub fn uncover(app: &App, area: Rect, jobs: &mut Vec<Job>) {
    if let Some(d) = drop_rect(app, area) {
        jobs.retain(|j| !j.rect.intersects(d));
    }
}

/// The highlighted row's colours, and an open title's.
fn chosen() -> Style {
    theme::chosen()
}

/// The menubar in row `r`; its titles are buttons unless something modal (picker, prompt, help) is open.
pub fn bar(f: &mut Frame, app: &App, r: Rect) {
    let rects = title_rects(r);
    let mut spans = vec![Span::styled(BRAND, theme::heading())];
    for (i, (name, _)) in MENUS.iter().enumerate() {
        let st = if app.panels.menu.is_some_and(|m| m.top == i) {
            chosen().add_modifier(Modifier::BOLD)
        } else {
            Style::new()
        };
        spans.push(Span::styled(format!(" {name} "), st));
    }
    // on the right: how the terminal draws images (about the terminal, not the image), then the keys; the hint goes
    // first when there is no room for both
    let used: u16 = spans.iter().map(|s| s.width() as u16).sum();
    let hint = if app.panels.menu.is_some() { "↑↓←→ letter Enter · Esc close " } else { "M menu " };
    let renderer = app.graphics().map_or("half-blocks", |g| g.name());
    let sep = Span::styled(" │ ", Style::new().fg(theme::faint()));
    let right = [
        vec![Span::styled(renderer, theme::dim()), sep, Span::styled(hint, theme::dim())],
        vec![Span::styled(renderer, theme::dim()), Span::raw(" ")],
    ]
    .into_iter()
    .find(|s| used + s.iter().map(|s| s.width() as u16).sum::<u16>() < r.width);
    if let Some(right) = right {
        let w: u16 = right.iter().map(|s| s.width() as u16).sum();
        spans.push(Span::raw(" ".repeat((r.width - used - w) as usize)));
        spans.extend(right);
    }
    f.render_widget(Clear, r);
    f.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::new().bg(theme::header_bg()).fg(theme::header_fg())),
        r,
    );
    // the titles are buttons, also over the picker (not over prompts and boxes that any click closes)
    let modal = app.modes.goto.is_some() || app.modes.jump.is_some() || app.panels.show_help || app.panels.show_about;
    if !modal {
        app.pointer.hits.borrow_mut().menu_titles = rects.into_iter().enumerate().map(|(i, r)| (r, i)).collect();
    }
}

/// The open menu's box (in the whole screen `area`). While it is open nothing else is a button.
pub fn dropdown(f: &mut Frame, app: &App, area: Rect) {
    let (Some(m), Some(r)) = (app.panels.menu, drop_rect(app, area)) else { return };
    let items = MENUS[m.top].1;
    let (lw, _) = widths(items);
    f.render_widget(Clear, r);
    let block = panel("");
    let inner = block.inner(r);
    f.render_widget(block, r);
    let mut rows = Vec::new();
    for (i, item) in items.iter().enumerate().take(inner.height as usize) {
        let y = inner.y + i as u16;
        let line = match *item {
            Item::Sep => {
                // a rule across the box, joined to its border
                let st = Style::new().fg(theme::border());
                let buf = f.buffer_mut();
                buf[(r.x, y)].set_symbol("├").set_style(st);
                buf[(r.right() - 1, y)].set_symbol("┤").set_style(st);
                Line::styled("─".repeat(inner.width as usize), st)
            }
            Item::Act(label, a) => {
                let on = app.enabled(a);
                let tick = match app.checked(a) {
                    Some(true) => "✓ ",
                    _ => "  ",
                };
                let key = a.key();
                let pad = inner.width.saturating_sub(1 + 2 + key.chars().count() as u16 + 1) as usize;
                let text = format!("{label:<w$}", w = (lw as usize).min(pad));
                // Focus axial / coronal / sagittal: their keys in the plane's colour, as the pane titles
                let plane = match a {
                    Action::FocusAxial => Some(crate::render::Plane::Axial),
                    Action::FocusCoronal => Some(crate::render::Plane::Coronal),
                    Action::FocusSagittal => Some(crate::render::Plane::Sagittal),
                    _ => None,
                };
                let key_st = match plane.filter(|_| app.display.plane_colors) {
                    Some(p) => Style::new().fg(theme::axis(p.normal(), app.display.mode)).add_modifier(Modifier::BOLD),
                    None => theme::key(),
                };
                let (base, kst) = match (i == m.item && on, on) {
                    (true, _) => (chosen(), chosen().add_modifier(Modifier::BOLD)),
                    (false, true) => (Style::new(), key_st),
                    (false, false) => (Style::new().fg(theme::faint()), Style::new().fg(theme::faint())),
                };
                rows.push((Rect::new(inner.x, y, inner.width, 1), i));
                Line::from(vec![
                    Span::styled(" ", base),
                    Span::styled(tick, base),
                    Span::styled(format!("{text:<pad$}"), base),
                    Span::styled(key, kst),
                    Span::styled(" ", base),
                ])
            }
        };
        f.render_widget(Paragraph::new(line), Rect::new(inner.x, y, inner.width, 1));
    }
    let mut h = app.pointer.hits.borrow_mut();
    h.keys.clear();
    h.menu_items = rows;
    h.menu_drop = Some(r);
}
