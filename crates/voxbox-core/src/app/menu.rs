//! The menubar and its menus, from the keyboard and the mouse.

use super::*;
use crate::action::Item;

impl App {
    /// Open menu `top` (of `action::MENUS`) on its first row that can be picked. Its box is drawn over the images, as
    /// the About box is; going over to another menu sends the images again, so the cells the last box covered show
    /// them again.
    pub fn open_menu(&mut self, top: usize) {
        let top = top % MENUS.len();
        let item = self.menu_step(top, None, 1).unwrap_or(0);
        if self.panels.menu.is_some_and(|m| m.top != top) {
            self.req.clear = self.graphics().is_some();
        }
        self.panels.menu = Some(MenuOpen { top, item });
    }

    /// Close the open menu (images under it are sent again).
    pub fn close_menu(&mut self) {
        if self.panels.menu.take().is_some() {
            self.req.clear = self.graphics().is_some();
        }
    }

    /// The next row of menu `top` that can be picked, `d` (±1) from `from` (None: from the edge), wrapping around.
    fn menu_step(&self, top: usize, from: Option<usize>, d: isize) -> Option<usize> {
        let items = MENUS[top].1;
        let n = items.len() as isize;
        let start = from.map_or(if d > 0 { -1 } else { n }, |i| i as isize);
        (1..=n)
            .map(|s| (start + d * s).rem_euclid(n) as usize)
            .find(|&i| items[i].action().is_some_and(|a| self.enabled(a)))
    }

    /// Pick row `item` of the open menu: its action, if it can be picked now, and the menu closes.
    fn menu_pick(&mut self, item: usize) {
        let Some(m) = self.panels.menu else { return };
        let Some(a) = MENUS[m.top].1.get(item).and_then(|i| i.action()).filter(|a| self.enabled(*a)) else {
            return;
        };
        self.close_menu();
        // a ticked panel item unticks: the panel closes, wherever the focus is (its key focuses it first)
        if matches!(a, Action::HeaderInfo | Action::Sidecar | Action::LayersPanel) && self.checked(a) == Some(true) {
            self.panels.meta = None;
            self.panels.meta_focus = false;
            self.set_win_focus(false);
            return;
        }
        self.act(a);
    }

    /// The next row of menu `top` after `from` that can be picked and whose label starts with `c` (case ignored),
    /// wrapping around: pressing the letter again goes on to the next such row.
    fn menu_seek(&self, top: usize, from: usize, c: char) -> Option<usize> {
        let items = MENUS[top].1;
        let n = items.len();
        (1..=n).map(|s| (from + s) % n).find(|&i| match items[i] {
            Item::Act(label, a) => label.chars().next().is_some_and(|f| f.eq_ignore_ascii_case(&c)) && self.enabled(a),
            Item::Sep => false,
        })
    }

    /// Keys while a menu is open: arrows move, a letter goes to the next row that starts with it, Enter / Space picks,
    /// Esc / `M` closes; other keys do nothing. A letter only highlights, so a stray `q` can't quit.
    pub(super) fn menu_key(&mut self, k: KeyEvent) {
        let Some(m) = self.panels.menu else { return };
        match k.code {
            KeyCode::Esc | KeyCode::Char('M') => self.close_menu(),
            KeyCode::Left => self.open_menu(m.top + MENUS.len() - 1),
            KeyCode::Right => self.open_menu(m.top + 1),
            KeyCode::Up | KeyCode::Down => {
                let d = if k.code == KeyCode::Up { -1 } else { 1 };
                if let Some(item) = self.menu_step(m.top, Some(m.item), d) {
                    self.panels.menu = Some(MenuOpen { item, ..m });
                }
            }
            KeyCode::Enter | KeyCode::Char(' ') => self.menu_pick(m.item),
            KeyCode::Char(c) if !k.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => {
                if let Some(item) = self.menu_seek(m.top, m.item, c) {
                    self.panels.menu = Some(MenuOpen { item, ..m });
                }
            }
            _ => {}
        }
    }

    /// The mouse while a menu is open or on the menubar; true when it took the event.
    pub(super) fn menu_mouse(&mut self, m: MouseEvent) -> bool {
        let pos = (m.column, m.row).into();
        let (title, item, inside) = {
            let h = self.pointer.hits.borrow();
            (
                h.menu_titles.iter().find(|t| t.0.contains(pos)).map(|t| t.1),
                h.menu_items.iter().find(|t| t.0.contains(pos)).map(|t| t.1),
                h.menu_drop.is_some_and(|r| r.contains(pos)),
            )
        };
        let Some(open) = self.panels.menu else {
            // closed: a click on a title opens that menu
            if m.kind == MouseEventKind::Down(MouseButton::Left)
                && let Some(t) = title
            {
                self.open_menu(t);
                return true;
            }
            return false;
        };
        match m.kind {
            // the pointer over another title opens that menu instead; over a row, highlights it
            MouseEventKind::Moved | MouseEventKind::Drag(_) => {
                if let Some(t) = title.filter(|t| *t != open.top) {
                    self.open_menu(t);
                } else if let Some(i) = item.filter(|i| MENUS[open.top].1[*i].action().is_some_and(|a| self.enabled(a)))
                {
                    self.panels.menu = Some(MenuOpen { item: i, ..open });
                }
            }
            MouseEventKind::Down(MouseButton::Left) => match (title, item) {
                (Some(t), _) if t == open.top => self.close_menu(),
                (Some(t), _) => self.open_menu(t),
                (None, Some(i)) => self.menu_pick(i),
                // a separator or a greyed-out row: the menu stays open
                (None, None) if inside => {}
                (None, None) => self.close_menu(),
            },
            MouseEventKind::Down(_) if !inside && title.is_none() => self.close_menu(),
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let d = if m.kind == MouseEventKind::ScrollUp { -1 } else { 1 };
                if let Some(item) = self.menu_step(open.top, Some(open.item), d) {
                    self.panels.menu = Some(MenuOpen { item, ..open });
                }
            }
            _ => {}
        }
        true
    }
}
