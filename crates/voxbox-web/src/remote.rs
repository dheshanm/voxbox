//! Remote files: what the page lists from the server it came from (`voxbox-server`) or an `https://` URL, and what
//! waits on those listings.
//!
//! A remote folder (`voxbox_core::vfs::set_remote`) is empty here until the page lists it (`voxbox_list`, answered
//! by `voxbox_listed`). Listings asked for together share a token (`Wait`); once all are in, what waited on them
//! (`Then`) goes on: opening a link, showing a folder, searching a typed path, or loading an image whose sidecars
//! are in the folders around it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use voxbox_core::link::{Link, Share};
use voxbox_core::load::{self, Msg};
use voxbox_core::vfs;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

use crate::{Host, Job, Pending, window};

/// How many folders above a remote file are listed with it: voxbox looks up to five for a dataset's sidecars.
pub(crate) const ANCESTORS: usize = 6;

/// What to do once the page has listed remote folders (`Host::list`).
pub(crate) enum Then {
    /// Open what a link names.
    Link(Box<Link>),
    /// Show a folder in the browser.
    Listing(PathBuf, u64),
    /// Search a typed path, folder or glob.
    Expand(String),
    /// Load an image (its sidecars are known now).
    Load { layer: bool, path: PathBuf, id: u64, read: Arc<AtomicU64>, lut: Option<PathBuf> },
    /// Read a file the picker chose (its folder is listed now).
    Read(PathBuf),
    /// Go on with a load whose header named files at a URL, now looked for (`Host::probe`).
    Resume(Box<Pending>),
}

/// Listings asked of the page, all answered under one token, then `then`.
pub(crate) struct Wait {
    token: u64,
    left: usize,
    error: Option<String>,
    then: Then,
}

/// Ask the page to list `path` (a folder, or a file's folder), `ancestors` folders above it, and with `recursive`
/// everything below; it answers `voxbox_listed(token, error)`.
fn list_js(token: u64, path: &Path, ancestors: usize, recursive: bool) -> Result<(), String> {
    let f = js_sys::Reflect::get(&window(), &"voxbox_list".into())
        .ok()
        .and_then(|f| f.dyn_into::<js_sys::Function>().ok())
        .ok_or("the page can't list remote folders")?;
    let args = js_sys::Array::of4(
        &(token as f64).into(),
        &path.to_string_lossy().as_ref().into(),
        &(ancestors as f64).into(),
        &recursive.into(),
    );
    f.apply(&JsValue::NULL, &args).map(drop).map_err(|e| e.as_string().unwrap_or_else(|| format!("{e:?}")))
}

/// Ask the page which files the DICOM series of `path` is (`voxbox_series`); it answers `voxbox_listed(token, _)`.
fn series_js(token: u64, path: &Path) -> Result<(), String> {
    let f = js_sys::Reflect::get(&window(), &"voxbox_series".into())
        .ok()
        .and_then(|f| f.dyn_into::<js_sys::Function>().ok())
        .ok_or("the page can't ask for a DICOM series")?;
    f.call2(&JsValue::NULL, &(token as f64).into(), &path.to_string_lossy().as_ref().into())
        .map(drop)
        .map_err(|e| e.as_string().unwrap_or_else(|| format!("{e:?}")))
}

/// Ask the page whether the files at `paths` (URLs) are there, and hold those that are by size (`voxbox_probe`); it
/// answers `voxbox_listed(token, error)`, the error naming those it couldn't reach.
fn probe_js(token: u64, paths: &[PathBuf]) -> Result<(), String> {
    let f = js_sys::Reflect::get(&window(), &"voxbox_probe".into())
        .ok()
        .and_then(|f| f.dyn_into::<js_sys::Function>().ok())
        .ok_or("the page can't look for files beside a URL")?;
    let list: js_sys::Array = paths.iter().map(|p| JsValue::from(p.to_string_lossy().as_ref())).collect();
    f.call2(&JsValue::NULL, &(token as f64).into(), &list)
        .map(drop)
        .map_err(|e| e.as_string().unwrap_or_else(|| format!("{e:?}")))
}

/// A remote folder the page hasn't listed yet.
pub(crate) fn unlisted(dir: &Path) -> bool {
    vfs::is_remote(dir) && !vfs::is_listed(dir)
}

/// Whether loading `path` needs listings first: its folder (and, on the server, those above it, for the dataset's
/// sidecars).
pub(crate) fn needs_listing(path: &Path) -> bool {
    if !vfs::is_remote(path) {
        return false;
    }
    if vfs::URL_ROOTS.iter().any(|(root, _)| path.starts_with(root)) {
        return path.parent().is_some_and(unlisted);
    }
    path.ancestors().skip(1).take(ANCESTORS).any(unlisted)
}

/// The folder a typed remote path or glob searches (the part before any glob character), if it is remote.
pub(crate) fn remote_search(q: &str) -> Option<PathBuf> {
    let p = Path::new(q.trim());
    // (not `is_absolute`: on this target no path is)
    if !p.has_root() {
        return None;
    }
    let prefix: PathBuf =
        p.components().take_while(|c| !voxbox_core::files::is_glob(&c.as_os_str().to_string_lossy())).collect();
    vfs::is_remote(&prefix).then_some(prefix)
}

impl Host {
    /// Ask the page for listings (`path`, folders above, everything below), then do `then`.
    pub(crate) fn list(&mut self, lists: Vec<(PathBuf, usize, bool)>, then: Then) {
        self.next_wait += 1;
        let token = self.next_wait;
        self.waits.push(Wait { token, left: lists.len(), error: None, then });
        if lists.is_empty() {
            return self.listed(token, None);
        }
        for (path, ancestors, recursive) in lists {
            if let Err(e) = list_js(token, &path, ancestors, recursive) {
                self.listed(token, Some(e));
            }
        }
    }

    /// Ask the page (and its server) which files `path`'s DICOM series is, then do `then`, as after a listing.
    pub(crate) fn series(&mut self, path: PathBuf, then: Then) {
        self.next_wait += 1;
        let token = self.next_wait;
        self.waits.push(Wait { token, left: 1, error: None, then });
        if series_js(token, &path).is_err() {
            // a page without it: the folder is read, as before
            voxbox_core::vol::dicom::set_series(&path, Vec::new());
            self.listed(token, None);
        }
    }

    /// Ask the page whether the files at `paths` are there (files at a URL, which no listing names), then do `then`,
    /// as after a listing.
    pub(crate) fn probe(&mut self, paths: Vec<PathBuf>, then: Then) {
        self.next_wait += 1;
        let token = self.next_wait;
        self.waits.push(Wait { token, left: 1, error: None, then });
        if let Err(e) = probe_js(token, &paths) {
            self.listed(token, Some(e));
        }
    }

    /// One listing asked for under `token` is in (or failed); once all are, do what was waiting on them.
    pub(crate) fn listed(&mut self, token: u64, error: Option<String>) {
        let Some(k) = self.waits.iter().position(|w| w.token == token) else { return };
        let w = &mut self.waits[k];
        w.left = w.left.saturating_sub(1);
        if w.error.is_none() {
            w.error = error;
        }
        if w.left > 0 {
            return;
        }
        let Wait { error, then, .. } = self.waits.remove(k);
        match then {
            Then::Link(link) => {
                if let Some(e) = &error {
                    self.app.notify(e.clone(), true);
                }
                link.apply(&mut self.app);
                let roots: Vec<String> = link.open_paths().iter().map(|p| p.to_string_lossy().into_owned()).collect();
                if !roots.is_empty() {
                    self.app.on_device_files(&roots);
                }
            }
            Then::Listing(dir, id) => match error {
                Some(e) => drop(self.tx.send(Msg::Listed(id, dir, Err(e)))),
                None => load::start_listing(dir, id, self.tx.clone()),
            },
            Then::Expand(q) => {
                let r = voxbox_core::files::expand(&q).map_err(|e| error.unwrap_or(e));
                self.app.on_expanded(r);
            }
            Then::Load { layer, path, id, read, lut } => match error {
                Some(e) => {
                    let p = Pending {
                        job: Job::load(layer),
                        path,
                        id,
                        read,
                        needs: Vec::new(),
                        fetches: Vec::new(),
                        probed: false,
                    };
                    self.fail(p, &e)
                }
                // listed: it goes on now (needs_listing may still be true for a folder that can't be listed)
                None => self.fetch_for(layer, path, id, read, lut),
            },
            Then::Read(path) => match error {
                Some(e) => self.app.on_read(&path, Err(e)),
                None => self.fetch_read(path),
            },
            // the files found are held by size now: fetch them with the rest, then the load runs
            Then::Resume(p) => match error {
                Some(e) => self.fail(*p, &e),
                None => {
                    let mut p = *p;
                    p.needs.extend(p.unfetched());
                    self.fetch_all(p);
                }
            },
        }
    }

    /// The page is set up: where it is, whether a server is behind it (and where FreeSurfer's colour table is on it,
    /// `voxbox-server --freesurfer-home`), and the link it was opened with.
    pub(crate) fn start(&mut self, query: &str, base: String, start: String, freesurfer: String) {
        if !freesurfer.is_empty() {
            self.app.host.freesurfer_lut = Some(PathBuf::from(freesurfer));
        }
        if !start.is_empty() {
            // the server's files are remote, but for those dropped on the page (`/@device`)
            vfs::set_remote("/", true);
            vfs::set_remote("/@device", false);
            self.app.files.browse_dir = Some(PathBuf::from(&start));
        }
        self.app.host.share = Some(Share { base, mounts: None });
        // the address as opened: not set again until the view differs from it
        self.url_shown = crate::address();
        let link = match Link::decode(query) {
            Ok(l) => l,
            Err(e) => return self.app.notify(format!("this link: {e}"), true),
        };
        if link == Link::default() {
            return;
        }
        let mut lists: Vec<(PathBuf, usize, bool)> =
            link.open_paths().into_iter().filter(|p| vfs::is_remote(p)).map(|p| (p, ANCESTORS, true)).collect();
        for l in link.layer_specs() {
            let table = l.table(self.app.host.freesurfer_lut.as_deref());
            lists.extend(
                [Some(l.path), table]
                    .into_iter()
                    .flatten()
                    .filter(|p| vfs::is_remote(p))
                    .map(|p| (p, ANCESTORS, false)),
            );
        }
        if let Some(first) = link.open_paths().first() {
            self.app.file = first.display().to_string();
        }
        self.list(lists, Then::Link(Box::new(link)));
    }
}
