//! The menubar: drawing, keys (M, arrows, letters, Enter), the mouse, and that a menu row does what its key does whatever
//! has the focus.

use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use voxbox_core::input::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind as K};

use voxbox_core::action::{Action, MENUS};
use voxbox_core::app::{App, Meta};
use voxbox_core::render::cmap::{ColorMode, Colormap};
use voxbox_core::vol::synth::{self, Spec};
use voxbox_core::vol::{DType, Volume};

fn phantom() -> Box<Volume> {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Spec::new([24, 28, 26, 1], DType::I16, synth::diag([24, 28, 26], [-6.0, 7.0, 6.5]));
    s.descrip = "test phantom".into();
    let p = synth::write_phantom(&dir.path().join("phantom.nii"), &s).unwrap();
    let mut v = Volume::open(&p, &Arc::new(AtomicU64::new(0))).unwrap();
    v.path = "data/phantom.nii".into();
    Box::new(v)
}

/// A viewer with the menubar on, as `voxbox` starts without `--no-menu`.
fn app() -> App {
    let mut a = App::new("phantom.nii".into(), ColorMode::TrueColor, 2.0);
    a.set_volume(phantom());
    a.panels.show_menu = true;
    a
}

fn key(a: &mut App, code: KeyCode) {
    a.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn mouse(a: &mut App, kind: K, col: u16, row: u16) {
    a.handle_mouse(MouseEvent { kind, column: col, row, modifiers: KeyModifiers::NONE });
}

fn click(a: &mut App, col: u16, row: u16) {
    mouse(a, K::Down(MouseButton::Left), col, row);
    mouse(a, K::Up(MouseButton::Left), col, row);
}

fn frame(a: &App, cols: u16, rows: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(cols, rows)).unwrap();
    term.draw(|f| voxbox_core::ui::draw(f, a)).unwrap();
    let buf = term.backend().buffer();
    (0..rows)
        .map(|y| (0..cols).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>().trim_end().to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Where the title of menu `name` was drawn.
fn title(a: &App, name: &str) -> (u16, u16) {
    let i = MENUS.iter().position(|(n, _)| *n == name).unwrap();
    let h = a.pointer.hits.borrow();
    let r = h.menu_titles.iter().find(|t| t.1 == i).unwrap().0;
    (r.x + 1, r.y)
}

/// Where the open menu's row labelled `label` was drawn.
fn row(a: &App, label: &str) -> (u16, u16) {
    let m = a.panels.menu.expect("a menu is open");
    let i =
        MENUS[m.top].1.iter().position(|it| matches!(it, voxbox_core::action::Item::Act(l, _) if *l == label)).unwrap();
    let h = a.pointer.hits.borrow();
    let r = h.menu_items.iter().find(|t| t.1 == i).unwrap().0;
    (r.x + 2, r.y)
}

/// The action of the open menu's highlighted row.
fn highlighted(a: &App) -> Action {
    let m = a.panels.menu.unwrap();
    MENUS[m.top].1[m.item].action().unwrap()
}

#[test]
fn snapshot_menubar() {
    let a = app();
    insta::assert_snapshot!(frame(&a, 100, 24));
}

#[test]
fn snapshot_file_menu_open() {
    let mut a = app();
    key(&mut a, KeyCode::Char('M'));
    insta::assert_snapshot!(frame(&a, 100, 24));
}

#[test]
fn no_menu_leaves_the_layout_as_it_was() {
    let mut a = app();
    a.panels.show_menu = false;
    let text = frame(&a, 100, 24);
    assert!(text.lines().next().unwrap().starts_with(" voxbox "), "{text}");
    assert!(!text.contains(" File "), "{text}");
    // M still opens the menus, the bar shown over the header while one is open
    key(&mut a, KeyCode::Char('M'));
    let text = frame(&a, 100, 24);
    assert!(text.lines().next().unwrap().contains(" File  View "), "{text}");
    key(&mut a, KeyCode::Esc);
    assert!(a.panels.menu.is_none());
    assert!(!a.req.quit, "Esc closes the menu, not voxbox");
}

#[test]
fn keys_move_through_menus_and_skip_greyed_rows() {
    let mut a = app();
    frame(&a, 100, 24);
    key(&mut a, KeyCode::Char('M'));
    assert_eq!(a.panels.menu.unwrap().top, 0);
    assert_eq!(highlighted(&a), Action::Open);
    // one file: next / previous file are greyed out, so ↓ goes from Add layer to the snapshot
    key(&mut a, KeyCode::Down);
    assert_eq!(highlighted(&a), Action::AddLayer);
    key(&mut a, KeyCode::Down);
    assert_eq!(highlighted(&a), Action::Snapshot);
    // ↑ from the top wraps to the bottom
    key(&mut a, KeyCode::Up);
    key(&mut a, KeyCode::Up);
    key(&mut a, KeyCode::Up);
    assert_eq!(highlighted(&a), Action::Quit);
    // → View: zoom out / fit / centre are greyed outside the zoom view
    key(&mut a, KeyCode::Right);
    assert_eq!(MENUS[a.panels.menu.unwrap().top].0, "View");
    assert_eq!(highlighted(&a), Action::Zoom);
    key(&mut a, KeyCode::Down);
    assert_eq!(highlighted(&a), Action::Lightbox);
    key(&mut a, KeyCode::Down);
    key(&mut a, KeyCode::Down);
    assert_eq!(highlighted(&a), Action::Crosshair);
    // ← from File wraps to Help
    key(&mut a, KeyCode::Left);
    key(&mut a, KeyCode::Left);
    assert_eq!(MENUS[a.panels.menu.unwrap().top].0, "Help");
    // other keys do nothing while a menu is open (a letter only moves the highlight: see `letters_seek_rows`)
    let cursor = a.nav.cursor;
    key(&mut a, KeyCode::Char('q'));
    key(&mut a, KeyCode::Char('k'));
    assert!(!a.req.quit && a.nav.cursor == cursor && a.panels.menu.is_some());
}

#[test]
fn enter_picks_the_row_and_closes_the_menu() {
    let mut a = app();
    frame(&a, 100, 24);
    assert_eq!(a.display.cmap, Colormap::Gray);
    key(&mut a, KeyCode::Char('M'));
    key(&mut a, KeyCode::Right);
    key(&mut a, KeyCode::Right);
    assert_eq!(highlighted(&a), Action::NextCmap);
    key(&mut a, KeyCode::Enter);
    assert!(a.panels.menu.is_none());
    assert_eq!(a.display.cmap, Colormap::Gray.next());
}

#[test]
fn clicks_open_switch_pick_and_close() {
    let mut a = app();
    frame(&a, 100, 24);
    let (x, y) = title(&a, "View");
    click(&mut a, x, y);
    assert_eq!(MENUS[a.panels.menu.unwrap().top].0, "View");
    // the pointer over another title opens that menu instead
    frame(&a, 100, 24);
    let (dx, dy) = title(&a, "Display");
    mouse(&mut a, K::Moved, dx, dy);
    assert_eq!(MENUS[a.panels.menu.unwrap().top].0, "Display");
    mouse(&mut a, K::Moved, x, y);
    assert_eq!(MENUS[a.panels.menu.unwrap().top].0, "View");
    // a click on a row: its action, and the menu goes
    frame(&a, 100, 24);
    let crosshair = a.display.crosshair;
    let (rx, ry) = row(&a, "Crosshair");
    mouse(&mut a, K::Moved, rx, ry);
    assert_eq!(highlighted(&a), Action::Crosshair);
    click(&mut a, rx, ry);
    assert!(a.panels.menu.is_none());
    assert_eq!(a.display.crosshair, !crosshair);
    // a greyed-out row does nothing, and the menu stays
    frame(&a, 100, 24);
    click(&mut a, x, y);
    frame(&a, 100, 24);
    let (zx, zy) = row(&a, "Zoom out");
    click(&mut a, zx, zy);
    assert!(a.panels.menu.is_some() && a.layout.zoom.is_none());
    // its own title again closes it
    click(&mut a, x, y);
    assert!(a.panels.menu.is_none());
}

#[test]
fn a_click_outside_closes_the_menu_and_does_nothing_else() {
    let mut a = app();
    frame(&a, 100, 24);
    key(&mut a, KeyCode::Char('M'));
    frame(&a, 100, 24);
    let cursor = a.nav.cursor;
    let drop = a.pointer.hits.borrow().menu_drop.unwrap();
    click(&mut a, drop.right() + 20, drop.bottom() + 2);
    assert!(a.panels.menu.is_none());
    assert_eq!(a.nav.cursor, cursor, "the click only closed the menu");
}

#[test]
fn a_menu_row_works_whatever_has_the_focus() {
    // the window box focused takes letters as its own keys (`f`: full range, digits typed into a field); the menu's
    // rows still do what they say
    let mut a = app();
    frame(&a, 140, 40);
    key(&mut a, KeyCode::Char('M'));
    key(&mut a, KeyCode::Right);
    key(&mut a, KeyCode::Right);
    frame(&a, 140, 40);
    let (wx, wy) = row(&a, "Window / level…");
    click(&mut a, wx, wy);
    assert_eq!(a.panels.meta, Some(Meta::Layers));
    assert!(a.win_focused());
    frame(&a, 140, 40);
    let (x, y) = title(&a, "Display");
    click(&mut a, x, y);
    frame(&a, 140, 40);
    let (cx, cy) = row(&a, "Next colormap");
    click(&mut a, cx, cy);
    assert_eq!(a.display.cmap, Colormap::Gray.next());
    assert!(a.win_focused(), "the focus stays where it was");
    // and M reaches the menus from there too
    key(&mut a, KeyCode::Char('M'));
    assert!(a.panels.menu.is_some());
    key(&mut a, KeyCode::Esc);
    assert!(a.win_focused());
}

#[test]
fn a_ticked_panel_row_closes_the_panel_even_without_the_focus() {
    // `L` from a pane focuses an open layers panel; the menu's ticked row closes it instead
    let mut a = app();
    key(&mut a, KeyCode::Char('L'));
    key(&mut a, KeyCode::Char('1'));
    assert_eq!(a.panels.meta, Some(Meta::Layers));
    assert!(!a.panels.meta_focus);
    frame(&a, 140, 40);
    let (x, y) = title(&a, "Panels");
    click(&mut a, x, y);
    frame(&a, 140, 40);
    let (lx, ly) = row(&a, "Layers");
    click(&mut a, lx, ly);
    assert_eq!(a.panels.meta, None);
    assert!(!a.panels.meta_focus);
}

#[test]
fn ticks_and_greyed_rows_follow_the_state() {
    let mut a = app();
    assert_eq!(a.checked(Action::Crosshair), Some(a.display.crosshair));
    assert_eq!(a.checked(Action::Open), None);
    assert!(!a.enabled(Action::NextFile) && !a.enabled(Action::TimeSeries) && !a.enabled(Action::Sidecar));
    assert!(!a.enabled(Action::ZoomOut));
    key(&mut a, KeyCode::Char('z'));
    assert!(a.enabled(Action::ZoomOut) && !a.enabled(Action::HidePane));
    assert_eq!(a.checked(Action::Zoom), Some(true));
}

#[test]
fn the_dropdown_keeps_terminal_images_out_of_its_box() {
    let mut a = app();
    let mut picker = ratatui_image::picker::Picker::halfblocks();
    picker.set_protocol_type(ratatui_image::picker::ProtocolType::Iterm2);
    a.set_gfx(Some(voxbox::term::gfx(picker)), None);
    let starts = |a: &App| {
        let mut term = Terminal::new(TestBackend::new(120, 40)).unwrap();
        term.draw(|f| voxbox_core::ui::draw(f, a)).unwrap();
        let buf = term.backend().buffer();
        (0..40u16)
            .flat_map(|y| (0..120u16).map(move |x| (x, y)))
            .filter(|&(x, y)| buf[(x, y)].symbol().contains("]1337;File="))
            .count()
    };
    let before = starts(&a);
    assert_eq!(before, 3, "one image per pane");
    a.req.clear = false;
    key(&mut a, KeyCode::Char('M'));
    assert!(a.req.clear, "opening a menu sends the images again");
    // the File menu covers the axial pane (top left): it shows half blocks while the menu is open, not an image
    assert_eq!(starts(&a), 2);
    let axial = frame(&a, 120, 40);
    let below = axial.lines().nth(20).unwrap();
    assert!(below.chars().take(30).filter(|c| *c == '▀').count() > 10, "the axial slice is still drawn\n{axial}");
    // and says why it looks coarse; the panes that keep their images say nothing
    assert_eq!(axial.matches("low res while menu is open").count(), 1, "{axial}");
    assert!(!axial.contains("half-blocks · low res"), "{axial}");
    a.req.clear = false;
    key(&mut a, KeyCode::Esc);
    assert!(a.req.clear, "closing it too");
    assert_eq!(starts(&a), 3);
    assert!(!frame(&a, 120, 40).contains("low res"), "full resolution again: no note");
}

#[test]
fn low_res_note_says_why_and_shortens_to_fit() {
    use voxbox_core::ui::panes::low_res_note;
    let text = |menu, w| low_res_note(menu, w).map(|l| l.to_string());
    assert_eq!(text(false, 80).as_deref(), Some(" half-blocks · low res "));
    assert_eq!(text(true, 80).as_deref(), Some(" low res while menu is open "));
    assert_eq!(text(true, 12).as_deref(), Some(" low res "));
    assert_eq!(text(false, 5), None);
}

/// A test backend that remembers which cells a draw wrote.
struct Recording {
    inner: TestBackend,
    written: std::collections::HashSet<(u16, u16)>,
}

impl ratatui::backend::Backend for Recording {
    type Error = <TestBackend as ratatui::backend::Backend>::Error;
    fn draw<'a, I>(&mut self, content: I) -> Result<(), Self::Error>
    where
        I: Iterator<Item = (u16, u16, &'a ratatui::buffer::Cell)>,
    {
        let cells: Vec<_> = content.collect();
        self.written.extend(cells.iter().map(|&(x, y, _)| (x, y)));
        self.inner.draw(cells.into_iter())
    }
    fn hide_cursor(&mut self) -> Result<(), Self::Error> {
        self.inner.hide_cursor()
    }
    fn show_cursor(&mut self) -> Result<(), Self::Error> {
        self.inner.show_cursor()
    }
    fn get_cursor_position(&mut self) -> Result<ratatui::layout::Position, Self::Error> {
        self.inner.get_cursor_position()
    }
    fn set_cursor_position<P: Into<ratatui::layout::Position>>(&mut self, p: P) -> Result<(), Self::Error> {
        self.inner.set_cursor_position(p)
    }
    fn clear(&mut self) -> Result<(), Self::Error> {
        self.inner.clear()
    }
    fn clear_region(&mut self, t: ratatui::backend::ClearType) -> Result<(), Self::Error> {
        self.inner.clear_region(t)
    }
    fn size(&self) -> Result<ratatui::layout::Size, Self::Error> {
        self.inner.size()
    }
    fn window_size(&mut self) -> Result<ratatui::backend::WindowSize, Self::Error> {
        self.inner.window_size()
    }
    fn flush(&mut self) -> Result<(), Self::Error> {
        self.inner.flush()
    }
}

#[test]
fn help_from_the_menu_is_not_covered_by_the_images_sent_again() {
    // Help → Keyboard shortcuts closes the menu, which asks for a full redraw: the images are sent again, and the
    // help box's blank cells must be written after them, or the slices show through every space in it
    let mut a = app();
    let mut picker = ratatui_image::picker::Picker::halfblocks();
    picker.set_protocol_type(ratatui_image::picker::ProtocolType::Iterm2);
    a.set_gfx(Some(voxbox::term::gfx(picker)), None);
    let mut term = Terminal::new(Recording { inner: TestBackend::new(120, 40), written: Default::default() }).unwrap();
    voxbox_core::ui::frame(&mut term, &mut a).unwrap();
    let (x, y) = title(&a, "Help");
    click(&mut a, x, y);
    voxbox_core::ui::frame(&mut term, &mut a).unwrap();
    let (rx, ry) = row(&a, "Keyboard shortcuts");
    click(&mut a, rx, ry);
    assert!(a.panels.show_help && a.req.clear, "help is open, after a full redraw");
    term.backend_mut().written.clear();
    voxbox_core::ui::frame(&mut term, &mut a).unwrap();
    let buf = term.backend().inner.buffer().clone();
    let shown = |x: u16, y: u16| buf[(x, y)].symbol().to_string();
    // the help box: its top border carries the title "keys"
    let top = (0..40u16).find(|&y| (0..120u16).map(|x| shown(x, y)).collect::<String>().contains("keys")).unwrap();
    let row_text = |y: u16| (0..120u16).map(|x| shown(x, y)).collect::<String>();
    let left = row_text(top).find('┌').or_else(|| row_text(top).find('╭')).map(|i| row_text(top)[..i].chars().count());
    let left = left.expect("the help box's corner") as u16;
    let right = (left + 1..120).find(|&x| matches!(shown(x, top).as_str(), "┐" | "╮")).unwrap();
    let bottom = (top + 1..40).find(|&y| matches!(shown(left, y).as_str(), "└" | "╰")).unwrap();
    let missed: Vec<_> = (top..=bottom)
        .flat_map(|y| (left..=right).map(move |x| (x, y)))
        .filter(|p| !term.backend().written.contains(p))
        .collect();
    assert!(missed.is_empty(), "cells of the help box not written: {missed:?}");
}

#[test]
fn help_about_opens_a_box_that_any_key_or_click_closes() {
    let mut a = app();
    frame(&a, 100, 30);
    key(&mut a, KeyCode::Char('M'));
    key(&mut a, KeyCode::Left);
    key(&mut a, KeyCode::Down);
    assert_eq!(highlighted(&a), Action::About);
    key(&mut a, KeyCode::Enter);
    assert!(a.panels.show_about && a.panels.menu.is_none());
    let text = frame(&a, 100, 30);
    for want in [
        "╭ about ",
        &format!("voxbox {}", voxbox_core::VERSION),
        "Terminal viewer for neuroimaging volumes",
        "drawing with half blocks",
        "any key or click closes",
    ] {
        assert!(text.contains(want), "{want:?} missing\n{text}");
    }
    // the mark beside the text, where there is room, and the text alone where there isn't
    assert!(text.contains("▄▄▀▀▄▄        voxbox"), "the mark is left of the name\n{text}");
    let narrow = frame(&a, 70, 20);
    assert!(narrow.contains("│ voxbox") && !narrow.contains("▄▄        voxbox"), "{narrow}");
    // while it is open the menubar is not a button, and a key only closes it
    assert!(a.pointer.hits.borrow().menu_titles.is_empty());
    key(&mut a, KeyCode::Char('c'));
    assert!(!a.panels.show_about);
    assert_eq!(a.display.cmap, Colormap::Gray, "the key only closed the box");
    // a click closes it too (and does nothing else)
    a.act(Action::About);
    frame(&a, 100, 30);
    let cursor = a.nav.cursor;
    click(&mut a, 10, 10);
    assert!(!a.panels.show_about);
    assert_eq!(a.nav.cursor, cursor);
}

// ---- M, and letters in an open menu ----

fn open_title(a: &App) -> &'static str {
    MENUS[a.panels.menu.expect("a menu is open").top].0
}

#[test]
fn m_opens_and_closes_the_menus_and_nothing_else_does() {
    let mut a = app();
    frame(&a, 100, 24);
    key(&mut a, KeyCode::Char('M'));
    assert_eq!(open_title(&a), "File");
    // M again closes them, as Esc does
    key(&mut a, KeyCode::Char('M'));
    assert!(a.panels.menu.is_none() && !a.req.quit);
    // one key for the menus on every platform: not F10, not Alt and a title's letter (Alt-c is still `c`)
    key(&mut a, KeyCode::F(10));
    a.handle_key(KeyEvent::new(KeyCode::Char('v'), KeyModifiers::ALT));
    assert!(a.panels.menu.is_none());
    a.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::ALT));
    assert!(a.panels.menu.is_none());
    assert_eq!(a.display.cmap, Colormap::Gray.next());
}

#[test]
fn letters_seek_rows() {
    let mut a = app();
    frame(&a, 100, 24);
    key(&mut a, KeyCode::Char('M'));
    key(&mut a, KeyCode::Right);
    assert_eq!(open_title(&a), "View");
    assert_eq!(highlighted(&a), Action::Zoom);
    // a letter goes to the next row that starts with it, wrapping, and skips greyed rows (zoom out / fit / centre
    // outside the zoom view)
    key(&mut a, KeyCode::Char('z'));
    assert_eq!(highlighted(&a), Action::ZoomIn);
    key(&mut a, KeyCode::Char('z'));
    assert_eq!(highlighted(&a), Action::Zoom);
    key(&mut a, KeyCode::Char('r'));
    assert_eq!(highlighted(&a), Action::Radiological);
    // a letter only highlights: nothing is done until Enter
    assert!(!a.display.radiological && a.panels.menu.is_some());
    key(&mut a, KeyCode::Enter);
    assert!(a.display.radiological && a.panels.menu.is_none());
    // q in a menu with a Quit row highlights it, and doesn't quit
    key(&mut a, KeyCode::Char('M'));
    key(&mut a, KeyCode::Char('q'));
    assert_eq!(highlighted(&a), Action::Quit);
    assert!(!a.req.quit);
    // a letter no row starts with leaves the highlight where it is
    key(&mut a, KeyCode::Char('j'));
    assert_eq!(highlighted(&a), Action::Quit);
}

#[test]
fn the_bar_says_m() {
    let mut a = app();
    let text = frame(&a, 100, 24);
    assert!(text.lines().next().unwrap().ends_with("│ M menu"), "{text}");
    key(&mut a, KeyCode::Char('M'));
    assert!(frame(&a, 100, 24).lines().next().unwrap().ends_with("│ ↑↓←→ Enter · Esc close"));
}

// ---- menus over the picker ----

#[test]
fn the_menus_open_over_the_picker() {
    let mut a = app();
    a.open_picker(voxbox_core::app::Purpose::Open);
    // the picker is a text field: M is typed into it, and F10 does nothing
    key(&mut a, KeyCode::Char('x'));
    key(&mut a, KeyCode::Char('M'));
    key(&mut a, KeyCode::F(10));
    assert_eq!(a.files.picker.as_ref().unwrap().query, "xM");
    assert!(a.panels.menu.is_none());
    // the menus open with a click on a title, drawn over the picker; Esc goes back to the picker as it was
    frame(&a, 120, 40);
    let (x, y) = title(&a, "File");
    click(&mut a, x, y);
    assert!(a.panels.menu.is_some() && a.files.picker.is_some());
    let text = frame(&a, 120, 40);
    assert!(text.contains("Open…"), "the dropdown is drawn over the picker:\n{text}");
    key(&mut a, KeyCode::Esc);
    assert!(a.panels.menu.is_none() && a.files.picker.is_some());
    assert_eq!(a.files.picker.as_ref().unwrap().query, "xM");
    // a click on a title opens its menu; a row does what it does (Help → About, over the picker)
    frame(&a, 120, 40);
    let (x, y) = title(&a, "Help");
    click(&mut a, x, y);
    assert!(a.panels.menu.is_some(), "clicking the menubar works over the picker");
    frame(&a, 120, 40);
    let (x, y) = row(&a, "About voxbox");
    click(&mut a, x, y);
    assert!(a.panels.show_about && a.files.picker.is_some());
    // closing About leaves the picker
    key(&mut a, KeyCode::Esc);
    assert!(!a.panels.show_about && a.files.picker.is_some());
}

#[test]
fn the_welcome_screen_has_the_menus_and_its_keys_are_buttons() {
    let mut a = App::new(String::new(), ColorMode::TrueColor, 2.0);
    a.panels.show_menu = true;
    let text = frame(&a, 120, 40);
    // (the box's choices are spaced `key  words`; the footer's hints `key words`)
    assert!(text.contains("o  open a file") && text.contains("M  menus") && text.contains("q  quit"), "{text}");
    assert!(!text.contains("drop them"), "the terminal can't take dropped files");
    assert!(text.contains("▄▄▀▀▄▄        voxbox"), "the mark is left of the name\n{text}");
    // M in the box is a button, and so is its word
    let (y, line) = text.lines().enumerate().find(|(_, l)| l.contains("M  menus")).unwrap();
    let x = line[..line.find("M  menus").unwrap()].chars().count() as u16;
    click(&mut a, x, y as u16);
    assert!(a.panels.menu.is_some(), "the M button opens the menus");
    key(&mut a, KeyCode::Esc);
    click(&mut a, x + 4, y as u16);
    assert!(a.panels.menu.is_some(), "the word opens them too");
    key(&mut a, KeyCode::Esc);
    // the browser's: dropping, nothing uploaded, no quit
    a.host.device_files = true;
    let text = frame(&a, 120, 40);
    assert!(text.contains("open files or a folder") && text.contains("drop them anywhere"), "{text}");
    assert!(text.contains("nothing is uploaded") && !text.contains("q  quit"), "{text}");
    // the picker over it hides it (its box is smaller, and the welcome box's edges would show round it)
    a.open_picker(voxbox_core::app::Purpose::Open);
    assert!(!frame(&a, 120, 40).contains("drop them anywhere"));
}
