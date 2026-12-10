//! The file picker (`o`): the files tab, the directory browser and choosing a file, a layer or a table.

use super::*;

/// The file picker (`o`, cold open, `a` and `T` in the layers panel): a list of files to filter (the session's, or
/// what a glob found), or a directory browser, read one directory at a time.
#[derive(Debug, Clone, Default)]
pub struct Picker {
    pub query: String,
    /// Selected row of `App::picker_matches` (Files tab) or `App::browse_rows` (Browse tab).
    pub sel: usize,
    /// The outcome of the last path / glob (`true`: an error), shown under the input.
    pub note: Option<(String, bool)>,
    pub purpose: Purpose,
    pub tab: Tab,
    /// `AddLayer`: the files a typed glob (or `Ctrl-O`) found (None: the session's files). The session's own list
    /// is never changed from here.
    pub list: Option<Vec<PathBuf>>,
    pub browse: Browser,
    /// Files marked with Space (absolute, in the order marked), opened or added all at once by Enter. They stay
    /// while the browser moves between folders and tabs.
    pub marked: Vec<PathBuf>,
    /// The colour table chosen, being read by the host first (`App::want_read`); used once it's here (`on_read`).
    pub reading: Option<PathBuf>,
}

/// Which list the picker shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    /// The session's files (or, adding a layer, what a glob found), filtered by the query.
    #[default]
    Files,
    /// One directory's entries, filtered by the query.
    Browse,
}

/// The picker's directory browser.
#[derive(Debug, Clone, Default)]
pub struct Browser {
    /// The directory shown (absolute).
    pub dir: PathBuf,
    /// Its entries; None while they are being read.
    pub entries: Option<Vec<crate::files::Entry>>,
    /// Why the directory could not be read.
    pub error: Option<String>,
    /// Id of the listing asked for last (`App::want_listing`); older listings are dropped.
    pub id: u64,
    /// Select this entry once the listing arrives (the directory we came up from).
    pub reselect: Option<PathBuf>,
}

/// A row of the directory browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    /// `..`: the parent directory.
    Parent,
    /// `Browser::entries[i]`.
    Entry(usize),
    /// A DICOM series among the folder's files: `App::browse_series()[k]` (its files aren't rows of their own).
    Series(usize),
    /// Files from the user's computer, through the host's own chooser (the browser: `App::device_files`).
    Device(Device),
}

/// What the host's file chooser picks (`App::want_device`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Device {
    Files,
    Folder,
}

/// What the picker's choice is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Purpose {
    /// Show this file (`o`).
    #[default]
    Open,
    /// Add it as a layer over the current image (`a` in the layers panel).
    AddLayer,
    /// Use it as the colour table of this labels layer (`layers[i]`; `T` in the layers panel).
    Lut(usize),
}

/// Every word of `q`, ignoring case, appears in `s`.
fn words_match(q: &str, s: &str) -> bool {
    let s = s.to_lowercase();
    q.to_lowercase().split_whitespace().all(|w| s.contains(w))
}

/// A query the browser takes as a path rather than a filter: it has a `/` or a glob, or starts with `~`.
fn looks_like_path(q: &str) -> bool {
    q.contains('/') || q.starts_with('~') || crate::files::is_glob(q)
}

/// Files the browser lists for this purpose (directories are always listed).
fn wanted_file(purpose: Purpose, p: &Path) -> bool {
    match purpose {
        Purpose::Lut(_) => crate::files::is_table(p),
        _ => crate::files::is_image(p),
    }
}

impl App {
    /// Indices of the files that match the picker's query: every word, ignoring case, appears in the path.
    pub fn picker_matches(&self) -> Vec<usize> {
        let q = self.files.picker.as_ref().map(|p| p.query.as_str()).unwrap_or_default();
        let files = self.picker_files();
        (0..files.len()).filter(|&i| words_match(q, &files[i].to_string_lossy())).collect()
    }

    /// The files the picker lists: its own (adding a layer from a typed glob) or the session's.
    pub fn picker_files(&self) -> &[PathBuf] {
        self.files.picker.as_ref().and_then(|p| p.list.as_deref()).unwrap_or(&self.files.list)
    }

    /// The browser's rows: the computer's files and folders (the browser, while nothing is typed), `..` (while nothing
    /// is typed), then the directories and the files the picker is for
    /// (images, or colour tables for `T`) whose name has every word of the query. Hidden entries are listed once
    /// the query starts with `.`; a query that is a path filters out everything (Enter goes there).
    pub fn browse_rows(&self) -> Vec<Row> {
        let Some(p) = &self.files.picker else { return Vec::new() };
        let Some(entries) = &p.browse.entries else { return Vec::new() };
        let q = p.query.trim();
        if looks_like_path(q) {
            return Vec::new();
        }
        let mut rows = Vec::new();
        // the user's own computer first (the browser), wherever the browser is
        if q.is_empty() && self.host.device_files {
            rows.push(Row::Device(Device::Files));
            if !matches!(p.purpose, Purpose::Lut(_)) {
                rows.push(Row::Device(Device::Folder));
            }
        }
        if q.is_empty() && p.browse.dir.parent().is_some() {
            rows.push(Row::Parent);
        }
        let hidden = q.starts_with('.');
        // a folder's DICOM files, once its series are known (`vol::dicom::dir_series`), are a row per series, after
        // the folders; until then (or if they never are) each file is a row of its own, so every one can be reached
        let series = if matches!(p.purpose, Purpose::Lut(_)) { None } else { self.browse_series() };
        let in_series: std::collections::HashSet<&Path> =
            series.iter().flat_map(|s| s.iter().flat_map(|g| g.files.iter().map(PathBuf::as_path))).collect();
        let mut series_shown = series.is_none();
        let push_series = |rows: &mut Vec<Row>| {
            for (k, g) in series.iter().flat_map(|s| s.iter().enumerate()) {
                let label = g.label();
                let names = g.files.iter().filter_map(|f| f.file_name()).map(|n| n.to_string_lossy());
                if q.is_empty() || words_match(q, &label) || names.into_iter().any(|n| words_match(q, &n)) {
                    rows.push(Row::Series(k));
                }
            }
        };
        for (i, e) in entries.iter().enumerate() {
            if !e.is_dir && !series_shown {
                push_series(&mut rows);
                series_shown = true;
            }
            if !e.is_dir && in_series.contains(e.path.as_path()) {
                continue;
            }
            let wanted = e.is_dir || wanted_file(p.purpose, &e.path);
            if wanted && (hidden || !e.hidden()) && words_match(q, &e.name) {
                rows.push(Row::Entry(i));
            }
        }
        if !series_shown {
            push_series(&mut rows);
        }
        rows
    }

    /// The DICOM series among the files of the folder the browser shows, if they are known.
    pub fn browse_series(&self) -> Option<std::sync::Arc<Vec<crate::vol::dicom::SeriesGroup>>> {
        let p = self.files.picker.as_ref()?;
        crate::vol::dicom::dir_series(&p.browse.dir).filter(|s| !s.is_empty())
    }

    /// Rows in the picker's current tab.
    fn picker_rows(&self) -> usize {
        match self.files.picker.as_ref().map(|p| p.tab) {
            Some(Tab::Browse) => self.browse_rows().len(),
            Some(Tab::Files) => self.picker_matches().len(),
            None => 0,
        }
    }

    /// Whether the picker has a list of files besides the browser (`Tab` switches): the session's files when
    /// opening, those or a glob's when adding a layer; never for a colour table.
    pub fn has_files_tab(&self) -> bool {
        match self.files.picker.as_ref() {
            Some(p) => match p.purpose {
                Purpose::Open => !self.files.list.is_empty(),
                Purpose::AddLayer => p.list.is_some() || !self.files.list.is_empty(),
                Purpose::Lut(_) => false,
            },
            None => false,
        }
    }

    /// Open the picker: on the session's files when there are several to choose from (`o`), otherwise on the
    /// directory browser.
    pub fn open_picker(&mut self, purpose: Purpose) {
        let files_tab = purpose == Purpose::Open && self.files.list.len() > 1;
        let sel = if files_tab { self.files.idx } else { 0 };
        self.files.picker = Some(Picker { sel, purpose, ..Picker::default() });
        if !files_tab {
            self.browse_start();
        }
    }

    /// Show the browser where it starts: the colour table's (or the labels image's) directory for `T`; the current
    /// file's for a layer; otherwise the last directory browsed, else the current file's (with that file selected),
    /// else the working directory.
    fn browse_start(&mut self) {
        let Some(p) = &self.files.picker else { return };
        let current = self.files.list.get(self.files.idx).map(|f| absolute(f));
        let (dir, reselect) = match p.purpose {
            Purpose::Lut(i) => {
                let near = self.stack.layers.get(i).map(|l| match &l.style {
                    Style::Labels { lut: crate::render::layer::Lut { source: Some(s), .. }, .. } => absolute(s),
                    _ => absolute(&l.vol.path),
                });
                (near.as_deref().and_then(Path::parent).map(Path::to_path_buf), near)
            }
            // layers usually sit beside the base image
            Purpose::AddLayer if current.is_some() => {
                (current.as_deref().and_then(Path::parent).map(Path::to_path_buf), None)
            }
            _ => match &self.files.browse_dir {
                Some(d) => (Some(d.clone()), current.filter(|f| f.parent() == Some(d))),
                None => (current.as_deref().and_then(Path::parent).map(Path::to_path_buf), current),
            },
        };
        let dir = dir.unwrap_or_else(|| absolute(Path::new(".")));
        self.navigate(dir, reselect);
    }

    /// Show `dir` in the browser: its entries are asked for (`req.listing`), and `reselect` is selected once they
    /// arrive.
    fn navigate(&mut self, dir: PathBuf, reselect: Option<PathBuf>) {
        let Some(p) = self.files.picker.as_mut() else { return };
        self.files.next_list_id += 1;
        let id = self.files.next_list_id;
        p.tab = Tab::Browse;
        p.browse = Browser { dir: dir.clone(), entries: None, error: None, id, reselect };
        p.query.clear();
        p.sel = 0;
        p.note = None;
        self.req.listing = Some((dir, id));
    }

    /// A directory listing arrived; one for a directory the browser has since left is dropped.
    pub(super) fn on_listed(&mut self, id: u64, _dir: PathBuf, r: Result<Vec<crate::files::Entry>, String>) {
        let Some(p) = self.files.picker.as_mut() else { return };
        if p.browse.id != id {
            return;
        }
        match r {
            Ok(entries) => p.browse.entries = Some(entries),
            Err(e) => {
                p.browse.entries = Some(Vec::new());
                p.browse.error = Some(e);
            }
        }
        let target = p.browse.reselect.take();
        let rows = self.browse_rows();
        let series = self.browse_series();
        let Some(p) = self.files.picker.as_mut() else { return };
        let entries = p.browse.entries.as_deref().unwrap_or_default();
        let found = target.and_then(|t| {
            rows.iter().position(|r| match r {
                Row::Entry(i) => entries[*i].path == t,
                Row::Series(k) => series.as_ref().is_some_and(|s| s[*k].files.contains(&t)),
                _ => false,
            })
        });
        // the directory we came from; else the first entry rather than `..` (or the rows for the computer's files),
        // so `→ → →` goes down (unless a key has already moved the selection)
        match found {
            Some(r) => p.sel = r,
            None if p.sel == 0 => {
                p.sel = rows.iter().position(|r| matches!(r, Row::Entry(_) | Row::Series(_))).unwrap_or(0)
            }
            None => {}
        }
    }

    /// The browser goes up a directory, selecting the one it came from.
    fn browse_up(&mut self) {
        let Some(p) = &self.files.picker else { return };
        let dir = p.browse.dir.clone();
        if let Some(parent) = dir.parent() {
            self.navigate(parent.to_path_buf(), Some(dir));
        }
    }

    /// The selected browser row (`→` / Enter): a directory (or `..`) is entered, a file chosen.
    fn browse_activate(&mut self) {
        let rows = self.browse_rows();
        let Some(p) = &self.files.picker else { return };
        let entry = match rows.get(p.sel) {
            Some(Row::Parent) => return self.browse_up(),
            Some(Row::Entry(i)) => p.browse.entries.as_ref().map(|e| e[*i].clone()),
            Some(Row::Series(k)) => {
                if let Some(first) = self.browse_series().and_then(|s| s.get(*k)?.files.first().cloned()) {
                    self.choose(first);
                }
                return;
            }
            Some(Row::Device(d)) => {
                self.req.device = Some(*d);
                return;
            }
            None => None,
        };
        match entry {
            Some(e) if e.is_dir => self.navigate(e.path, None),
            Some(e) => self.choose(e.path),
            _ => {}
        }
    }

    /// `Tab`: switch between the files and the browser (opened where it starts the first time).
    fn switch_tab(&mut self) {
        if !self.has_files_tab() {
            return;
        }
        let file_idx = self.files.idx;
        let Some(p) = self.files.picker.as_mut() else { return };
        p.query.clear();
        p.note = None;
        match p.tab {
            Tab::Browse => {
                p.tab = Tab::Files;
                p.sel = if p.purpose == Purpose::Open { file_idx } else { 0 };
            }
            // never browsed yet (listing ids start at 1)
            Tab::Files if p.browse.id == 0 => self.browse_start(),
            Tab::Files => {
                p.tab = Tab::Browse;
                p.sel = 0;
            }
        }
    }

    pub(super) fn close_picker(&mut self) {
        self.files.picker = None;
        // images under the dialog must be sent again
        self.req.clear = self.graphics().is_some();
    }

    pub(super) fn picker_key(&mut self, k: KeyEvent) {
        let n = self.picker_rows();
        let Some(p) = self.files.picker.as_mut() else { return };
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let browse = p.tab == Tab::Browse;
        let step = |sel: usize, d: isize| (sel as isize + d).clamp(0, n.saturating_sub(1) as isize) as usize;
        match k.code {
            KeyCode::Esc => self.close_picker(),
            KeyCode::Enter => self.picker_submit(),
            KeyCode::Tab | KeyCode::BackTab => self.switch_tab(),
            KeyCode::Up => p.sel = step(p.sel, -1),
            KeyCode::Down => p.sel = step(p.sel, 1),
            KeyCode::PageUp => p.sel = step(p.sel, -10),
            KeyCode::PageDown => p.sel = step(p.sel, 10),
            KeyCode::Home => p.sel = 0,
            KeyCode::End => p.sel = n.saturating_sub(1),
            KeyCode::Left if browse => self.browse_up(),
            KeyCode::Right if browse => self.browse_activate(),
            KeyCode::Backspace if browse && p.query.is_empty() => self.browse_up(),
            KeyCode::Char('o') if ctrl => self.expand_here(),
            // Space marks while nothing is typed (then it separates filter words); Ctrl-Space always marks
            KeyCode::Char(' ') if !matches!(p.purpose, Purpose::Lut(_)) && (ctrl || p.query.is_empty()) => {
                self.toggle_mark()
            }
            KeyCode::Char('u') if ctrl => {
                p.query.clear();
                p.sel = 0;
            }
            KeyCode::Backspace => {
                p.query.pop();
                p.sel = 0;
            }
            KeyCode::Char(c) if !ctrl => {
                p.query.push(c);
                p.sel = 0;
                p.note = None;
            }
            _ => {}
        }
    }

    /// The file of the selected row (absolute), if it is a file.
    fn sel_file(&self) -> Option<PathBuf> {
        let p = self.files.picker.as_ref()?;
        match p.tab {
            Tab::Browse => match self.browse_rows().get(p.sel)? {
                Row::Entry(i) => p.browse.entries.as_ref()?.get(*i).filter(|e| !e.is_dir).map(|e| e.path.clone()),
                Row::Series(k) => self.browse_series()?.get(*k)?.files.first().cloned(),
                Row::Parent | Row::Device(_) => None,
            },
            Tab::Files => self.picker_matches().get(p.sel).map(|&i| absolute(&self.picker_files()[i])),
        }
    }

    /// Space: mark the selected file, or unmark it, and move down a row (on a folder, only move down).
    fn toggle_mark(&mut self) {
        let n = self.picker_rows();
        let file = self.sel_file();
        let Some(p) = self.files.picker.as_mut() else { return };
        if matches!(p.purpose, Purpose::Lut(_)) {
            return;
        }
        if let Some(f) = file {
            match p.marked.iter().position(|m| *m == f) {
                Some(i) => {
                    p.marked.remove(i);
                }
                None => p.marked.push(f),
            }
        }
        p.sel = (p.sel + 1).min(n.saturating_sub(1));
    }

    /// `Ctrl-O` in the browser: every image under the selected directory (or the one shown), searched recursively,
    /// becomes the file list (adding a layer: the picker's own list).
    fn expand_here(&mut self) {
        let rows = self.browse_rows();
        let Some(p) = &self.files.picker else { return };
        if p.tab != Tab::Browse || matches!(p.purpose, Purpose::Lut(_)) {
            return;
        }
        let entries = p.browse.entries.as_deref().unwrap_or_default();
        let dir = match rows.get(p.sel) {
            Some(Row::Entry(i)) if entries[*i].is_dir => entries[*i].path.clone(),
            _ => p.browse.dir.clone(),
        };
        self.req.expand = Some(dir.to_string_lossy().into_owned());
    }

    /// Enter. Browser: enter the selected directory or choose the file; a typed path is gone to. Files: open the
    /// selected file; or, for a glob or a query no file matches, take the query as a path.
    fn picker_submit(&mut self) {
        let Some(p) = &self.files.picker else { return };
        let q = p.query.trim().to_string();
        if p.tab == Tab::Browse {
            if looks_like_path(&q) || (!q.is_empty() && self.browse_rows().is_empty()) {
                self.submit_path(&q);
            } else if !p.marked.is_empty() {
                self.choose_marked();
            } else {
                self.browse_activate();
            }
            return;
        }
        let matches = self.picker_matches();
        // adding a layer, a file named outright is taken as it is (opening, the highlighted file wins)
        let named = p.purpose == Purpose::AddLayer && crate::vfs::is_file(Path::new(&q));
        if !q.is_empty() && (crate::files::is_glob(&q) || matches.is_empty() || named) {
            self.submit_path(&q);
            return;
        }
        if !p.marked.is_empty() {
            return self.choose_marked();
        }
        self.files_activate();
    }

    /// The selected row of the files tab is chosen (whatever is typed).
    fn files_activate(&mut self) {
        let matches = self.picker_matches();
        let Some(p) = &self.files.picker else { return };
        let Some(&i) = matches.get(p.sel) else { return };
        match p.purpose {
            Purpose::Open => {
                self.files.want = (i != self.files.idx).then_some(i);
                self.close_picker();
            }
            _ => {
                let path = self.picker_files()[i].clone();
                self.choose(path);
            }
        }
    }

    /// A double-clicked picker row: a directory (or `..`) is entered, a file chosen.
    fn picker_activate(&mut self) {
        match self.files.picker.as_ref().map(|p| p.tab) {
            Some(Tab::Browse) => self.browse_activate(),
            Some(Tab::Files) => self.files_activate(),
            None => {}
        }
    }

    /// A left click in the picker: a folder of the title goes there (selecting the folder we came from), a row is
    /// selected, and chosen on a double-click. Clicks elsewhere do nothing.
    pub(super) fn picker_click(&mut self, col: u16, row: u16, double: bool) {
        let pos = (col, row).into();
        let (crumb, hit) = {
            let h = self.pointer.hits.borrow();
            (
                h.picker_crumbs.iter().find(|c| c.1.contains(pos)).map(|c| c.0.clone()),
                h.picker_rows.iter().find(|r| r.1.contains(pos)).map(|r| r.0),
            )
        };
        if let Some(dir) = crumb {
            let from = self.files.picker.as_ref().map(|p| p.browse.dir.clone());
            let child = from.and_then(|f| f.ancestors().find(|a| a.parent() == Some(&dir)).map(Path::to_path_buf));
            self.navigate(dir, child);
            return;
        }
        let Some(i) = hit else { return };
        if let Some(p) = self.files.picker.as_mut() {
            p.sel = i;
        }
        // the rows for the computer's files are buttons: one click
        let button = self.files.picker.as_ref().is_some_and(|p| p.tab == Tab::Browse)
            && matches!(self.browse_rows().get(i), Some(Row::Device(_)));
        if double || button {
            self.picker_activate();
        }
    }

    /// A path typed in the picker (`~` allowed; relative to the directory browsed, or in the files tab to the
    /// working directory): a directory is browsed, a file chosen, a glob (or anything else) expanded.
    fn submit_path(&mut self, q: &str) {
        let Some(p) = self.files.picker.as_mut() else { return };
        let mut path = crate::files::tilde(q);
        if p.tab == Tab::Browse && path.is_relative() {
            path = normalize(&p.browse.dir.join(path));
        }
        if !crate::files::is_glob(q) && crate::vfs::is_dir(&path) {
            self.navigate(absolute(&path), None);
        } else if !crate::files::is_glob(q)
            && (crate::vfs::is_file(&path) || (matches!(p.purpose, Purpose::Lut(_)) && crate::vfs::is_remote(&path)))
        {
            // (a remote colour table in a folder not listed yet: the host lists it and reads the table, `req.read`)
            self.choose(path);
        } else if matches!(p.purpose, Purpose::Lut(_)) {
            let why = if crate::files::is_glob(q) { "a colour table is one file" } else { "no such file" };
            p.note = Some((format!("{q}: {why}"), true));
        } else {
            self.req.expand =
                Some(if p.tab == Tab::Browse { path.to_string_lossy().into_owned() } else { q.to_string() });
        }
    }

    /// The picker's choice: a file to show (appended to the session's files unless already there), a layer to add,
    /// or a colour table for a labels layer.
    pub(super) fn choose(&mut self, path: PathBuf) {
        let Some(purpose) = self.files.picker.as_ref().map(|p| p.purpose) else { return };
        let abs = absolute(&path);
        match purpose {
            Purpose::Open => {
                let i = self.append_file(path);
                self.show_file(i);
            }
            Purpose::AddLayer => self.add_layer(LayerSpec::new(path, Kind::Auto), true),
            Purpose::Lut(i) => {
                // a remote table not here yet: read first, then used (`on_read`)
                if crate::vfs::is_lazy(&path) || (crate::vfs::is_remote(&path) && !crate::vfs::is_file(&path)) {
                    if let Some(p) = self.files.picker.as_mut() {
                        let name = path
                            .file_name()
                            .map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
                        p.note = Some((format!("reading {name}…"), false));
                        p.reading = Some(path.clone());
                    }
                    self.req.read = Some(path);
                    return;
                }
                if !self.use_lut(i, &path) {
                    return;
                }
            }
        }
        if !matches!(purpose, Purpose::Lut(_)) {
            self.files.browse_dir = abs.parent().map(Path::to_path_buf);
        }
        self.close_picker();
    }

    /// Read the colour table at `path` into labels layer `i`; false (the picker says why) if it can't be read.
    pub(super) fn use_lut(&mut self, i: usize, path: &Path) -> bool {
        match crate::render::layer::Lut::read(path) {
            Ok(table) => {
                if let Some(Layer { style: Style::Labels { lut, .. }, .. }) = self.stack.layers.get_mut(i) {
                    *lut = table;
                }
                true
            }
            Err(e) => {
                if let Some(p) = self.files.picker.as_mut() {
                    p.note = Some((e, true));
                }
                false
            }
        }
    }

    /// Enter with files marked: opening, all are appended to the session's files (those not there yet) and the first
    /// is shown; adding layers, each becomes a layer, the last one selected.
    fn choose_marked(&mut self) {
        let Some(p) = self.files.picker.as_mut() else { return };
        let purpose = p.purpose;
        let marked = std::mem::take(&mut p.marked);
        let Some(first) = marked.first().cloned() else { return };
        match purpose {
            Purpose::Open => {
                let idx: Vec<usize> = marked.into_iter().map(|f| self.append_file(f)).collect();
                self.show_file(idx[0]);
            }
            Purpose::AddLayer => {
                let n = marked.len();
                for (k, f) in marked.into_iter().enumerate() {
                    self.add_layer(LayerSpec::new(f, Kind::Auto), k + 1 == n);
                }
            }
            Purpose::Lut(_) => return,
        }
        self.files.browse_dir = first.parent().map(Path::to_path_buf);
        self.close_picker();
    }
}
