//! The files given (`n` / `p`), loading the next one, and what the host reads, lists or expands for the app.

use super::*;

/// The files given and the one shown, loading the next one, and the file picker.
pub struct FileNav {
    /// Files given on the command line (`n` / `p` switch between them) and the one shown.
    pub list: Vec<PathBuf>,
    pub idx: usize,
    /// File to load next. The main loop starts it with `begin_load` once no other load is running.
    pub want: Option<usize>,
    /// Id of the most recent load; results of older loads are dropped.
    pub(super) load_id: u64,
    /// World position (mm) and volume of the previous file, kept when switching files.
    pub(super) carry: Option<([f64; 3], usize)>,
    /// The file picker, if open.
    pub picker: Option<Picker>,
    pub(super) next_list_id: u64,
    /// The last directory browsed for a file or layer, where the browser opens next time.
    pub browse_dir: Option<PathBuf>,
}

impl App {
    /// Set the files to show and ask for the first one.
    pub fn set_files(&mut self, files: Vec<PathBuf>) {
        self.files.idx = 0;
        self.file = files.first().map(|f| f.display().to_string()).unwrap_or_default();
        self.files.want = (!files.is_empty()).then_some(0);
        self.files.list = files;
    }

    /// `n` / `p`: ask for the file `d` places on from the current (or already requested) one; no wrap-around.
    pub(super) fn step_file(&mut self, d: isize) {
        if self.files.list.len() < 2 {
            return;
        }
        self.playback.run = None;
        let from = self.files.want.unwrap_or(self.files.idx);
        let to = (from as isize + d).clamp(0, self.files.list.len() as isize - 1) as usize;
        if to != from {
            // back to the file being shown (or still loading): nothing to do
            self.files.want = (to != self.files.idx).then_some(to);
        }
    }

    /// The host has read the file the picker asked for (`req.read`), or couldn't: a colour table still waited for
    /// is used now (closing the picker), else the picker says why. One the picker no longer waits for is dropped.
    pub fn on_read(&mut self, path: &Path, result: Result<(), String>) {
        let Some(p) = self.files.picker.as_mut() else { return };
        if p.reading.as_deref() != Some(path) {
            return;
        }
        p.reading = None;
        let Purpose::Lut(i) = p.purpose else { return };
        match result {
            Ok(()) => {
                if self.use_lut(i, path) {
                    self.close_picker();
                }
            }
            Err(e) => p.note = Some((format!("{}: {e}", path.display()), true)),
        }
    }

    /// `path`'s index in the session's files, appended to the end if it isn't there yet.
    pub(super) fn append_file(&mut self, path: PathBuf) -> usize {
        let abs = absolute(&path);
        match self.files.list.iter().position(|f| absolute(f) == abs) {
            Some(i) => i,
            None => {
                self.files.list.push(path);
                self.files.list.len() - 1
            }
        }
    }

    /// Show session file `i` (nothing to do if it is the one shown, or loading).
    pub(super) fn show_file(&mut self, i: usize) {
        let shown = self.vol.is_some() || self.loading.is_some();
        self.files.want = (i != self.files.idx || !shown).then_some(i);
    }

    /// Files the user handed over from their computer (the host's chooser, or dropped on the page), as the paths they
    /// now have (in memory, `crate::vfs`): files, or folders to search. They go where the open picker would put its
    /// choice: opened (appended to the session's files, the first one shown), added as layers, or used as the colour
    /// table. With no picker open, they are opened.
    pub fn on_device_files<S: AsRef<str>>(&mut self, roots: &[S]) {
        let purpose = self.files.picker.as_ref().map_or(Purpose::Open, |p| p.purpose);
        let refuse = |app: &mut App, why: String| match app.files.picker.as_mut() {
            Some(p) => p.note = Some((why, true)),
            None => app.notify(why, true),
        };
        if let Purpose::Lut(_) = purpose {
            let table = roots.iter().map(|r| PathBuf::from(r.as_ref())).find(|p| crate::files::is_table(p));
            match table {
                Some(t) => self.choose(t),
                None => refuse(self, "no colour table (.txt .lut .ctbl) among them".into()),
            }
            return;
        }
        // only the images: sidecars, `.img` halves and anything else chosen with them stay beside them in memory
        let (found, errors) = crate::files::expand_all(roots);
        let mut images: Vec<PathBuf> = found.into_iter().filter(|f| crate::files::is_openable(f)).collect();
        // the `.img` half of an Analyze pair named itself (a link to it), as the terminal opens a file it's given: kept,
        // unless its `.hdr` is among them already (the two dropped together open once)
        for root in roots.iter().map(|r| PathBuf::from(r.as_ref())) {
            let name = root.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
            if (name.ends_with(".img") || name.ends_with(".img.gz")) && crate::vfs::is_file(&root) {
                let hdr = crate::vol::nifti::resolve(&root).map(|(h, _)| h).ok();
                if !images.contains(&root) && !hdr.is_some_and(|h| images.contains(&h)) {
                    images.push(root);
                }
            }
        }
        let Some(first) = images.first().cloned() else {
            let why = errors
                .into_iter()
                .next()
                .unwrap_or_else(|| "no NIfTI, Analyze, MGH, NRRD, MRtrix or DICOM images among them".into());
            return refuse(self, why);
        };
        match purpose {
            Purpose::AddLayer => {
                let n = images.len();
                for (k, f) in images.into_iter().enumerate() {
                    self.add_layer(LayerSpec::new(f, Kind::Auto), k + 1 == n);
                }
            }
            _ => {
                let idx: Vec<usize> = images.into_iter().map(|f| self.append_file(f)).collect();
                self.show_file(idx[0]);
            }
        }
        self.files.browse_dir = first.parent().map(Path::to_path_buf);
        if self.files.picker.is_some() {
            self.close_picker();
        }
        if let Some(e) = errors.into_iter().next() {
            self.notify(e, true);
        }
    }

    /// The files a path / directory / glob from the picker expanded to, shown in the files tab. Opening, they replace
    /// the session's list: the file shown stays if it is among them; otherwise the first one opens. The picker stays
    /// open to choose from the new list.
    pub fn on_expanded(&mut self, r: Result<Vec<PathBuf>, String>) {
        let Some(p) = self.files.picker.as_mut() else { return };
        let list = match r {
            Err(e) => {
                p.note = Some((e, true));
                return;
            }
            Ok(list) => list,
        };
        let n = list.len();
        let more = if n >= crate::files::MAX_FILES { " (stopped there)" } else { "" };
        p.note = Some((format!("{n} file{}{more}", if n == 1 { "" } else { "s" }), false));
        p.query.clear();
        p.sel = 0;
        p.tab = Tab::Files;
        match p.purpose {
            // the picker's own list: the session's files are left alone
            Purpose::AddLayer => p.list = Some(list),
            Purpose::Lut(_) => {}
            Purpose::Open => {
                let current = self.files.list.get(self.files.idx).and_then(|f| list.iter().position(|g| g == f));
                self.files.list = list;
                match current {
                    Some(i) => {
                        self.files.idx = i;
                        self.files.want = None;
                    }
                    None => {
                        self.files.idx = 0;
                        self.files.want = Some(0);
                    }
                }
                p.sel = self.files.idx;
            }
        }
    }

    /// Start the requested file, unless a load is still running (it is dropped when it finishes, see `on_msg`).
    /// Returns the path and load id for `load::start`; the caller then sets `loading`.
    pub fn begin_load(&mut self) -> Option<(PathBuf, u64)> {
        if self.loading.is_some() {
            return None;
        }
        let i = self.files.want.take()?;
        if let Some(v) = &self.vol {
            self.files.carry = Some((v.canon.world(self.nav.cursor), self.nav.t));
        }
        self.vol = None;
        self.error = None;
        self.files.idx = i;
        self.file = self.files.list[i].display().to_string();
        self.layout.zooms = [Zoom::default(); 3];
        self.panels.meta_scroll = [0; 3];
        self.req.clear = true;
        self.files.load_id += 1;
        Some((self.files.list[i].clone(), self.files.load_id))
    }
}
