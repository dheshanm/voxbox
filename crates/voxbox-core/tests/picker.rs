//! The picker's directory browser: cold open, moving around, filtering, choosing, and the files tab beside it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use voxbox_core::input::{KeyCode, KeyEvent, KeyModifiers};

use voxbox_core::app::{App, Device, Purpose, Row, Tab, absolute};
use voxbox_core::files::Entry;
use voxbox_core::load::{Loading, Msg};
use voxbox_core::render::cmap::ColorMode;

fn key(a: &mut App, code: KeyCode, mods: KeyModifiers) {
    a.handle_key(KeyEvent::new(code, mods));
}

fn press(a: &mut App, keys: &str) {
    for k in keys.split_whitespace() {
        let code = match k {
            "Tab" => KeyCode::Tab,
            "Up" => KeyCode::Up,
            "Down" => KeyCode::Down,
            "Left" => KeyCode::Left,
            "Right" => KeyCode::Right,
            "Enter" => KeyCode::Enter,
            "Esc" => KeyCode::Esc,
            "Backspace" => KeyCode::Backspace,
            "Space" => KeyCode::Char(' '),
            s => KeyCode::Char(s.chars().next().unwrap()),
        };
        key(a, code, KeyModifiers::NONE);
    }
}

fn type_text(a: &mut App, s: &str) {
    for c in s.chars() {
        key(a, KeyCode::Char(c), KeyModifiers::NONE);
    }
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

/// Feed the browser the listing it asked for, as the main loop does (`load::start_listing`, then its message).
fn list(a: &mut App) {
    let (dir, id) = a.req.listing.take().expect("a listing was asked for");
    let (tx, rx) = crossbeam_channel::unbounded();
    voxbox_core::load::start_listing(dir, id, tx);
    a.on_msg(rx.recv().expect("a listing"));
}

/// Names of the browser's rows (directories end in `/`).
fn rows(a: &App) -> Vec<String> {
    let p = a.files.picker.as_ref().unwrap();
    let entries = p.browse.entries.as_deref().unwrap_or_default();
    a.browse_rows()
        .iter()
        .map(|r| match r {
            Row::Parent => "../".to_string(),
            Row::Device(Device::Files) => "[files]".to_string(),
            Row::Device(Device::Folder) => "[folder]".to_string(),
            Row::Entry(i) if entries[*i].is_dir => format!("{}/", entries[*i].name),
            Row::Entry(i) => entries[*i].name.clone(),
            Row::Series(k) => a.browse_series().unwrap()[*k].label(),
        })
        .collect()
}

fn select(a: &mut App, name: &str) {
    let i = rows(a).iter().position(|r| r == name).unwrap_or_else(|| panic!("{name} not in {:?}", rows(a)));
    a.files.picker.as_mut().unwrap().sel = i;
}

fn sel_name(a: &App) -> String {
    rows(a)[a.files.picker.as_ref().unwrap().sel].clone()
}

fn touch(p: &Path) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, "").unwrap();
}

/// study/{sub-01/anat/T1w.nii.gz, sub-01/notes.txt, sub-02/, .cache/x.nii, b.nii, A.mgz}
fn study() -> (tempfile::TempDir, PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let root = absolute(&d.path().join("study"));
    for f in ["sub-01/anat/T1w.nii.gz", "sub-01/notes.txt", ".cache/x.nii", "b.nii", "A.mgz"] {
        touch(&root.join(f));
    }
    std::fs::create_dir_all(root.join("sub-02")).unwrap();
    (d, root)
}

/// A session started without files, browsing `dir`.
fn cold(dir: &Path) -> App {
    let mut a = App::new(String::new(), ColorMode::TrueColor, 2.0);
    a.set_files(Vec::new());
    a.open_picker(Purpose::Open);
    assert_eq!(a.files.picker.as_ref().unwrap().tab, Tab::Browse);
    list(&mut a);
    type_text(&mut a, &format!("{}/", dir.display()));
    press(&mut a, "Enter");
    list(&mut a);
    a
}

#[test]
fn listing_is_one_level_directories_first() {
    let (_d, root) = study();
    let e = voxbox_core::files::list_dir(&root).unwrap();
    let names: Vec<(&str, bool)> = e.iter().map(|e| (e.name.as_str(), e.is_dir)).collect();
    assert_eq!(names, [(".cache", true), ("sub-01", true), ("sub-02", true), ("A.mgz", false), ("b.nii", false)]);
    assert!(voxbox_core::files::list_dir(&root.join("nope")).unwrap_err().contains("nope"));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.join("sub-01"), root.join("link")).unwrap();
        let e = voxbox_core::files::list_dir(&root).unwrap();
        assert!(e.iter().any(|e| e.name == "link" && e.is_dir), "a symlinked directory is a directory");
    }
}

#[test]
fn cold_open_browses_and_opens_a_file() {
    let (_d, root) = study();
    let mut a = cold(&root);
    assert_eq!(a.files.picker.as_ref().unwrap().browse.dir, root, "a typed directory is browsed");
    // images and directories only, hidden ones left out
    assert_eq!(rows(&a), ["../", "sub-01/", "sub-02/", "A.mgz", "b.nii"]);
    assert!(!a.has_files_tab(), "nothing to list yet");
    // into sub-01: only the directory with images matters, notes.txt is left out
    select(&mut a, "sub-01/");
    press(&mut a, "Right");
    list(&mut a);
    assert_eq!(rows(&a), ["../", "anat/"]);
    assert_eq!(sel_name(&a), "anat/", "the first entry is selected, not ..");
    press(&mut a, "Down Enter");
    list(&mut a);
    assert_eq!(rows(&a), ["../", "T1w.nii.gz"]);
    // up again: the directory we came from is selected
    press(&mut a, "Left");
    list(&mut a);
    assert_eq!(sel_name(&a), "anat/");
    press(&mut a, "Enter");
    list(&mut a);
    press(&mut a, "Down Enter");
    assert!(a.files.picker.is_none());
    assert_eq!(a.files.list, [root.join("sub-01/anat/T1w.nii.gz")]);
    assert_eq!(a.files.want, Some(0), "the first file opens even though file_idx is already 0");
    assert_eq!(a.files.browse_dir.as_deref(), Some(root.join("sub-01/anat").as_path()));
}

#[test]
fn escape_from_a_cold_open_leaves_a_hint() {
    let mut a = App::new(String::new(), ColorMode::TrueColor, 2.0);
    a.set_files(Vec::new());
    a.open_picker(Purpose::Open);
    press(&mut a, "Esc");
    assert!(a.files.picker.is_none() && !a.req.quit);
    let text = frame(&a, 100, 20);
    assert!(text.contains("neuroimaging viewer for the terminal") && text.contains("open a file"), "{text}");
    press(&mut a, "o");
    assert_eq!(a.files.picker.as_ref().unwrap().tab, Tab::Browse);
    press(&mut a, "Esc q");
    assert!(a.req.quit);
}

#[test]
fn filtering_hidden_entries_and_backspace() {
    let (_d, root) = study();
    let mut a = cold(&root);
    type_text(&mut a, "SUB");
    assert_eq!(rows(&a), ["sub-01/", "sub-02/"], "every word, ignoring case; no .. while filtering");
    press(&mut a, "Backspace Backspace Backspace");
    type_text(&mut a, ".ca");
    assert_eq!(rows(&a), [".cache/"], "a leading . lists hidden entries");
    press(&mut a, "Backspace Backspace Backspace");
    assert_eq!(a.files.picker.as_ref().unwrap().browse.dir, root);
    // Backspace with nothing typed goes up
    press(&mut a, "Backspace");
    assert_eq!(a.files.picker.as_ref().unwrap().browse.dir, root.parent().unwrap());
    list(&mut a);
    assert_eq!(sel_name(&a), "study/");
}

#[test]
fn stale_listings_are_dropped_and_leave_loads_alone() {
    let (_d, root) = study();
    let mut a = App::new(String::new(), ColorMode::TrueColor, 2.0);
    a.set_files(vec!["x.nii".into()]);
    let (_, _id) = a.begin_load().unwrap();
    a.loading = Some(Loading { read: Arc::new(AtomicU64::new(0)), total: 1, started: std::time::Instant::now() });
    press(&mut a, "o");
    let (dir, old) = a.req.listing.take().unwrap();
    type_text(&mut a, &format!("{}/", root.display()));
    press(&mut a, "Enter");
    let (_, new) = a.req.listing.clone().unwrap();
    assert!(new > old);
    // the first directory's listing arrives late: dropped
    a.on_msg(Msg::Listed(
        old,
        dir.clone(),
        Ok(vec![Entry { name: "zzz".into(), path: dir.join("zzz"), is_dir: true }]),
    ));
    assert!(a.files.picker.as_ref().unwrap().browse.entries.is_none());
    list(&mut a);
    assert!(rows(&a).contains(&"b.nii".to_string()));
    assert!(a.loading.is_some(), "a listing is not the base file's load");
    // an unreadable directory says why
    a.files.picker.as_mut().unwrap().query = root.join("sub-02").display().to_string();
    press(&mut a, "Enter");
    let (_, id) = a.req.listing.take().unwrap();
    a.on_msg(Msg::Listed(id, root.join("sub-02"), Err("sub-02: permission denied".into())));
    assert!(frame(&a, 100, 24).contains("permission denied"));
}

#[test]
fn a_browsed_file_is_appended_or_found_in_the_list() {
    let (_d, root) = study();
    let mut a = App::new(String::new(), ColorMode::TrueColor, 2.0);
    a.set_files(vec![root.join("A.mgz"), root.join("b.nii")]);
    a.begin_load();
    // several files: o lists them, Tab browses (where the current file is, with it selected)
    press(&mut a, "o");
    assert_eq!(a.files.picker.as_ref().unwrap().tab, Tab::Files);
    press(&mut a, "Tab");
    assert_eq!(a.files.picker.as_ref().unwrap().tab, Tab::Browse);
    list(&mut a);
    assert_eq!(a.files.picker.as_ref().unwrap().browse.dir, root);
    assert_eq!(sel_name(&a), "A.mgz");
    // one already in the list: go to it
    select(&mut a, "b.nii");
    press(&mut a, "Enter");
    assert_eq!((a.files.list.len(), a.files.want), (2, Some(1)));
    // a new one: appended
    press(&mut a, "o Tab");
    list(&mut a);
    assert_eq!(a.files.picker.as_ref().unwrap().browse.dir, root, "the browser reopens where a file was last chosen");
    type_text(&mut a, "sub-01/anat/T1w.nii.gz");
    press(&mut a, "Enter");
    assert_eq!(a.files.list.len(), 3);
    assert_eq!(a.files.list[2], root.join("sub-01/anat/T1w.nii.gz"));
    assert_eq!(a.files.want, Some(2));
}

#[test]
fn typed_directories_navigate_and_ctrl_o_finds_everything() {
    let (_d, root) = study();
    let mut a = App::new(String::new(), ColorMode::TrueColor, 2.0);
    a.set_files(vec![root.join("A.mgz"), root.join("b.nii")]);
    a.begin_load();
    // from the files tab, a directory is browsed rather than searched
    press(&mut a, "o");
    type_text(&mut a, &root.join("sub-01").display().to_string());
    press(&mut a, "Enter");
    assert!(a.req.expand.is_none());
    let p = a.files.picker.as_ref().unwrap();
    assert_eq!((p.tab, p.browse.dir.clone()), (Tab::Browse, root.join("sub-01")));
    list(&mut a);
    // relative paths are taken from the directory browsed
    type_text(&mut a, "../sub-02");
    press(&mut a, "Enter");
    assert_eq!(a.files.picker.as_ref().unwrap().browse.dir, root.join("sub-02"));
    list(&mut a);
    type_text(&mut a, "../*.nii");
    press(&mut a, "Enter");
    assert_eq!(a.req.expand.take(), Some(root.join("*.nii").display().to_string()), "a glob is expanded");
    // Ctrl-O: everything under the selected directory
    press(&mut a, "Left");
    list(&mut a);
    select(&mut a, "sub-01/");
    key(&mut a, KeyCode::Char('o'), KeyModifiers::CONTROL);
    let q = a.req.expand.take().unwrap();
    assert_eq!(q, root.join("sub-01").display().to_string());
    a.on_expanded(voxbox_core::files::expand(&q));
    let p = a.files.picker.as_ref().unwrap();
    assert_eq!(p.tab, Tab::Files, "the files found are listed");
    assert_eq!(a.files.list, [root.join("sub-01/anat/T1w.nii.gz")]);
    assert_eq!(a.files.want, Some(0));
}

#[test]
fn snapshot_browser() {
    let mut a = App::new(String::new(), ColorMode::TrueColor, 2.0);
    a.set_files(Vec::new());
    a.open_picker(Purpose::Open);
    let (_, id) = a.req.listing.take().unwrap();
    // a fixed directory, so the snapshot doesn't depend on where the tests run
    let dir = PathBuf::from("/data/study/sub-01");
    a.files.picker.as_mut().unwrap().browse.dir = dir.clone();
    let e = |n: &str, d: bool| Entry { name: n.into(), path: dir.join(n), is_dir: d };
    let entries =
        vec![e("anat", true), e("func", true), e(".git", true), e("README.md", false), e("T1w.nii.gz", false)];
    a.on_msg(Msg::Listed(id, dir.clone(), Ok(entries)));
    press(&mut a, "Down Down");
    insta::assert_snapshot!(frame(&a, 90, 18));
}

fn click(a: &mut App, col: u16, row: u16) {
    use voxbox_core::input::{MouseButton, MouseEvent, MouseEventKind};
    for kind in [MouseEventKind::Down(MouseButton::Left), MouseEventKind::Up(MouseButton::Left)] {
        a.handle_mouse(MouseEvent { kind, column: col, row, modifiers: KeyModifiers::NONE });
    }
}

/// Click the row named `name` once (or twice: a double-click), after drawing the picker.
fn click_row(a: &mut App, name: &str, times: usize) {
    frame(a, 100, 30);
    let i = rows(a).iter().position(|r| r == name).unwrap_or_else(|| panic!("{name} not in {:?}", rows(a)));
    let r = a.pointer.hits.borrow().picker_rows.iter().find(|r| r.0 == i).expect("the row is on screen").1;
    for _ in 0..times {
        click(a, r.x + 4, r.y);
    }
}

fn click_button(a: &mut App, code: KeyCode) {
    frame(a, 100, 30);
    let r = a.pointer.hits.borrow().keys.iter().find(|k| k.1.code == code).map(|k| k.0);
    let r = r.unwrap_or_else(|| panic!("no {code:?} button"));
    click(a, r.x, r.y);
}

#[test]
fn the_picker_works_with_the_mouse() {
    let (_d, root) = study();
    let mut a = cold(&root);
    // one click selects, nothing more
    click_row(&mut a, "sub-02/", 1);
    assert_eq!(sel_name(&a), "sub-02/");
    assert_eq!(a.files.picker.as_ref().unwrap().browse.dir, root);
    // two clicks far apart in time are two single clicks
    a.pointer.last_click = a.pointer.last_click.map(|(t, c, r)| (t - voxbox_core::app::DOUBLE_CLICK * 2, c, r));
    click_row(&mut a, "sub-02/", 1);
    assert_eq!(a.files.picker.as_ref().unwrap().browse.dir, root);
    // a double-click goes into a directory
    click_row(&mut a, "sub-01/", 2);
    list(&mut a);
    assert_eq!(rows(&a), ["../", "anat/"]);
    // the title's folders: back up to the study, the folder we came from selected
    frame(&a, 100, 30);
    let crumb = a.pointer.hits.borrow().picker_crumbs.iter().find(|c| c.0 == root).map(|c| c.1).expect("a crumb");
    click(&mut a, crumb.x, crumb.y);
    list(&mut a);
    assert_eq!(a.files.picker.as_ref().unwrap().browse.dir, root);
    assert_eq!(sel_name(&a), "sub-01/");
    // a double-click on a file opens it
    click_row(&mut a, "b.nii", 2);
    assert!(a.files.picker.is_none());
    assert_eq!(a.files.list, [root.join("b.nii")]);
    assert_eq!(a.files.want, Some(0));
}

#[test]
fn the_pickers_keys_are_buttons_and_the_footer_under_it_is_not() {
    let (_d, root) = study();
    let mut a = cold(&root);
    frame(&a, 100, 30);
    // the footer row: the picker covers its buttons, so a click there types nothing
    let footer_hit = a.pointer.hits.borrow().keys.iter().any(|k| k.0.y == 29);
    assert!(!footer_hit, "no footer buttons while the picker is open");
    click(&mut a, 2, 29);
    assert_eq!(a.files.picker.as_ref().unwrap().query, "");
    // ← up
    click_button(&mut a, KeyCode::Left);
    list(&mut a);
    assert_eq!(a.files.picker.as_ref().unwrap().browse.dir, root.parent().unwrap());
    // Esc close
    click_button(&mut a, KeyCode::Esc);
    assert!(a.files.picker.is_none());
}

#[test]
fn crumbs_sit_on_their_folder_names_even_when_the_path_is_cut() {
    let (_d, root) = study();
    let mut a = cold(&root.join("sub-01/anat"));
    for cols in [100, 44] {
        let text = frame(&a, cols, 30);
        let crumbs = a.pointer.hits.borrow().picker_crumbs.clone();
        assert!(!crumbs.is_empty(), "{cols}");
        for (dir, r) in crumbs {
            let line = text.lines().nth(r.y as usize).unwrap();
            let under: String = line.chars().skip(r.x as usize).take(r.width as usize).collect();
            let name = match dir.file_name() {
                Some(n) => n.to_string_lossy().to_string(),
                None => "/".into(),
            };
            assert!(name.ends_with(&under) || under == "~", "{cols}: {under:?} for {dir:?}\n{text}");
            assert!(dir != a.files.picker.as_ref().unwrap().browse.dir, "the folder shown is not a crumb");
        }
    }
    // a click on the cut path's last crumb goes up one
    frame(&a, 44, 30);
    let last = a.pointer.hits.borrow().picker_crumbs.last().cloned().unwrap();
    click(&mut a, last.1.x, last.1.y);
    list(&mut a);
    assert_eq!(a.files.picker.as_ref().unwrap().browse.dir, root.join("sub-01"));
    assert_eq!(sel_name(&a), "anat/");
}

fn marked(a: &App) -> Vec<PathBuf> {
    a.files.picker.as_ref().unwrap().marked.clone()
}

#[test]
fn space_marks_files_across_folders_and_enter_opens_them_all() {
    let (_d, root) = study();
    let mut a = App::new(String::new(), ColorMode::TrueColor, 2.0);
    a.set_files(vec![root.join("b.nii")]);
    a.begin_load();
    press(&mut a, "o");
    list(&mut a);
    assert_eq!(a.files.picker.as_ref().unwrap().browse.dir, root);
    // a folder isn't marked, only stepped over; a file is marked and the selection moves on
    select(&mut a, "sub-02/");
    press(&mut a, "Space");
    assert_eq!((marked(&a), sel_name(&a)), (vec![], "A.mgz".to_string()));
    press(&mut a, "Space Space");
    assert_eq!(marked(&a), [root.join("A.mgz"), root.join("b.nii")]);
    // marking again unmarks
    select(&mut a, "A.mgz");
    press(&mut a, "Space");
    assert_eq!(marked(&a), [root.join("b.nii")]);
    select(&mut a, "A.mgz");
    press(&mut a, "Space");
    // the marks stay while the browser moves to another folder
    select(&mut a, "sub-01/");
    press(&mut a, "Right");
    list(&mut a);
    press(&mut a, "Right");
    list(&mut a);
    select(&mut a, "T1w.nii.gz");
    press(&mut a, "Space");
    let t1 = root.join("sub-01/anat/T1w.nii.gz");
    assert_eq!(marked(&a), [root.join("b.nii"), root.join("A.mgz"), t1.clone()]);
    let f = frame(&a, 100, 16);
    assert!(f.contains("3 marked"), "{f}");
    assert!(f.contains("✓ T1w.nii.gz"), "{f}");
    assert!(f.contains("Enter open 3"), "{f}");
    // Enter, wherever the selection is: all are opened; b.nii was already there, the others are appended
    select(&mut a, "../");
    press(&mut a, "Enter");
    assert!(a.files.picker.is_none());
    assert_eq!(a.files.list, [root.join("b.nii"), root.join("A.mgz"), t1]);
    assert_eq!(a.files.want, Some(0), "the first marked one is shown (nothing is loaded here)");
    assert_eq!(a.files.browse_dir.as_deref(), Some(root.as_path()));
}

#[test]
fn the_first_marked_file_is_shown() {
    let (_d, root) = study();
    let mut a = cold(&root);
    select(&mut a, "b.nii");
    press(&mut a, "Space");
    select(&mut a, "A.mgz");
    press(&mut a, "Space Enter");
    assert_eq!(a.files.list, [root.join("b.nii"), root.join("A.mgz")]);
    assert_eq!(a.files.want, Some(0));
}

#[test]
fn space_types_while_filtering_and_ctrl_space_marks() {
    let (_d, root) = study();
    let mut a = cold(&root);
    type_text(&mut a, "b");
    press(&mut a, "Space");
    assert_eq!(a.files.picker.as_ref().unwrap().query, "b ", "Space separates filter words");
    assert!(marked(&a).is_empty());
    key(&mut a, KeyCode::Backspace, KeyModifiers::NONE);
    assert_eq!(rows(&a), ["sub-01/", "sub-02/", "b.nii"]);
    select(&mut a, "b.nii");
    key(&mut a, KeyCode::Char(' '), KeyModifiers::CONTROL);
    assert_eq!(marked(&a), [root.join("b.nii")]);
    assert_eq!(a.files.picker.as_ref().unwrap().query, "b");
    // a typed path still goes there, marks or not
    press(&mut a, "Backspace");
    type_text(&mut a, "sub-01/");
    press(&mut a, "Enter");
    assert!(a.files.picker.is_some());
    list(&mut a);
    assert_eq!(a.files.picker.as_ref().unwrap().browse.dir, root.join("sub-01"));
    assert_eq!(marked(&a), [root.join("b.nii")]);
}

#[test]
fn marked_files_in_the_files_tab_are_opened() {
    let (_d, root) = study();
    let mut a = App::new(String::new(), ColorMode::TrueColor, 2.0);
    let files = vec![root.join("A.mgz"), root.join("b.nii"), root.join("sub-01/anat/T1w.nii.gz")];
    a.set_files(files.clone());
    a.begin_load();
    press(&mut a, "o");
    assert_eq!(a.files.picker.as_ref().unwrap().tab, Tab::Files);
    press(&mut a, "Down Space");
    assert_eq!(marked(&a), [root.join("b.nii")]);
    press(&mut a, "Enter");
    assert_eq!(a.files.list, files, "nothing is duplicated");
    assert_eq!(a.files.want, Some(1));
}

#[test]
fn marked_layers_are_all_added_the_last_selected() {
    let (_d, root) = study();
    let mut a = App::new(String::new(), ColorMode::TrueColor, 2.0);
    a.set_files(vec![root.join("b.nii")]);
    a.open_picker(Purpose::AddLayer);
    list(&mut a);
    select(&mut a, "A.mgz");
    press(&mut a, "Space Space Enter");
    assert!(a.files.picker.is_none());
    let added: Vec<(PathBuf, bool)> = a.stack.want.iter().map(|(s, sel)| (s.path.clone(), *sel)).collect();
    assert_eq!(added, [(root.join("A.mgz"), false), (root.join("b.nii"), true)]);
}

#[test]
fn a_colour_table_is_one_file_so_space_is_typed() {
    let (_d, root) = study();
    let mut a = App::new(String::new(), ColorMode::TrueColor, 2.0);
    a.set_files(vec![root.join("b.nii")]);
    a.open_picker(Purpose::Lut(0));
    list(&mut a);
    press(&mut a, "Space");
    let p = a.files.picker.as_ref().unwrap();
    assert_eq!((p.query.as_str(), p.marked.len()), (" ", 0));
    assert!(!frame(&a, 100, 16).contains("mark"));
}

// ---- files from the user's computer (the browser) ----

#[test]
fn the_browser_offers_the_computers_files_first() {
    let (_d, root) = study();
    let mut a = App::new(String::new(), ColorMode::TrueColor, 2.0);
    a.host.device_files = true;
    a.files.browse_dir = Some(root.clone());
    a.open_picker(Purpose::Open);
    list(&mut a);
    let r = rows(&a);
    assert_eq!(&r[..3], ["[files]", "[folder]", "../"], "{r:?}");
    // the listing selects the first entry, as without these rows
    assert_eq!(sel_name(&a), r[3], "{r:?}");
    assert!(frame(&a, 100, 30).contains("files from this computer"));
    // choosing one asks the host for its chooser; the picker stays for what comes back
    select(&mut a, "[folder]");
    press(&mut a, "Enter");
    assert_eq!(a.req.device, Some(Device::Folder));
    assert!(a.files.picker.is_some());
    // a colour table is one file: no folder row
    a.files.picker.as_mut().unwrap().purpose = Purpose::Lut(0);
    assert_eq!(rows(&a)[..2], ["[files]", "../"]);
    // the terminal has no such rows
    a.host.device_files = false;
    assert_eq!(rows(&a)[0], "../");
}

#[test]
fn files_from_the_computer_go_where_the_picker_would_put_them() {
    let root = Path::new("/picker-device-test");
    for f in ["a.nii", "sub/b.nii.gz", "notes.txt"] {
        voxbox_core::vfs::insert(root.join(f), b"".to_vec());
    }
    // nothing open, no picker: dropped files open, all of them in the session, the first one shown
    let mut a = App::new(String::new(), ColorMode::TrueColor, 2.0);
    a.on_device_files(&[root.to_string_lossy()]);
    assert_eq!(a.files.list, vec![root.join("a.nii"), root.join("sub/b.nii.gz")]);
    assert_eq!(a.files.want, Some(0));
    assert_eq!(a.files.browse_dir.as_deref(), Some(root));
    // opening more from the picker appends them (an image already there is not added twice)
    a.open_picker(Purpose::Open);
    a.files.want = None;
    a.on_device_files(&["/picker-device-test/sub/b.nii.gz", "/picker-device-test/c.nii"]);
    assert!(a.files.picker.is_none(), "chosen: the picker closes");
    assert_eq!(a.files.list.len(), 2, "c.nii isn't there, b.nii.gz is: {:?}", a.files.list);
    assert!(
        a.panels.flash.as_ref().is_some_and(|f| f.error && f.text.contains("c.nii")),
        "the missing one is reported"
    );
    // adding layers, they become layers
    a.open_picker(Purpose::AddLayer);
    a.on_device_files(&[root.join("a.nii").to_string_lossy(), root.join("sub").to_string_lossy()]);
    let added: Vec<PathBuf> = a.begin_layer_loads().into_iter().map(|(p, _)| p).collect();
    assert_eq!(added, vec![root.join("a.nii"), root.join("sub/b.nii.gz")]);
    // a colour table among no tables: the picker says why and stays open
    a.open_picker(Purpose::Lut(0));
    a.on_device_files(&[root.join("a.nii").to_string_lossy()]);
    let p = a.files.picker.as_ref().expect("still open");
    assert!(p.note.as_ref().is_some_and(|(t, err)| *err && t.contains("colour table")), "{:?}", p.note);
    // nothing usable, no picker: the footer says so
    a.files.picker = None;
    a.panels.flash = None;
    a.on_device_files(&[root.join("notes.txt").to_string_lossy()]);
    assert!(a.panels.flash.as_ref().is_some_and(|f| f.error), "an error message");
    voxbox_core::vfs::remove_under(root);
}

#[test]
fn an_analyze_img_named_itself_opens_but_a_dropped_pair_opens_once() {
    let root = Path::new("/picker-img-test");
    for f in ["pair.hdr", "pair.img"] {
        voxbox_core::vfs::insert(root.join(f), b"".to_vec());
    }
    // a link to the `.img`: opened by it, as the terminal opens a file it's given
    let mut a = App::new(String::new(), ColorMode::TrueColor, 2.0);
    a.on_device_files(&[root.join("pair.img").to_string_lossy()]);
    assert_eq!(a.files.list, vec![root.join("pair.img")]);
    // both halves dropped together: the pair once, by its `.hdr`
    let mut a = App::new(String::new(), ColorMode::TrueColor, 2.0);
    a.on_device_files(&[root.join("pair.hdr").to_string_lossy(), root.join("pair.img").to_string_lossy()]);
    assert_eq!(a.files.list, vec![root.join("pair.hdr")]);
    voxbox_core::vfs::remove_under(root);
}
