//! voxbox in the browser.
//!
//! The terminal app's UI (`voxbox_core::ui`) drawn by Ratzilla's WebGL2 backend, with full-resolution slices on
//! canvases laid over the text grid (`voxbox_core::render::gfx`'s canvas output). Files come from the page:
//! `index.html` takes what is dropped, or chosen in the browser's file chooser (the picker's "from this computer"
//! rows, through `voxbox_choose`), and hands it over, then the paths to `voxbox_open`. They live in memory
//! (`voxbox_core::vfs`) and never leave the browser.
//!
//! Small files (sidecars, gradient tables, colour tables) are copied in at once (`voxbox_add`). Images are only
//! named (`voxbox_add_lazy`): the page keeps their file handles, and when one is opened its worker
//! (`src/bin/worker.rs`) reads and decompresses it off this thread (`voxbox_fetch`), reporting progress
//! (`voxbox_progress`) until the bytes arrive (`voxbox_fetched`). They are parsed here, then let go of again.
//!
//! Files can also be remote: on the server the page came from (`voxbox-server`, its files by their paths there), or
//! at an `https://` URL (`/@https/host/…`, `voxbox_core::vfs::URL_ROOTS`). The page lists them when they are needed
//! (`voxbox_list`, answered by `voxbox_listed`): a folder before the browser shows it, a typed path before it is
//! searched, and the folders around an image (for its sidecars) before it loads. Their bytes come through the same
//! worker, downloaded. A link's query (`voxbox_core::link`) says what to open first (`voxbox_start`); `Y` copies one
//! (`voxbox_copy`). The address bar follows the view: once it has been still for a moment, its link replaces the
//! page's address (`history.replaceState`: no history entries, so Back still leaves the page), so the tab's URL can
//! be copied, bookmarked or reloaded as it is.
//!
//! This is the terminal app's main loop (`src/main.rs`) turned inside out: instead of waiting on channels, the page's
//! events (keys, mouse, resizes, files) and timers each run `frame`, which does what the loop body does and then
//! asks for the next wake-up.

mod grid;
mod keys;
mod overlay;
mod remote;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, unbounded};
use ratzilla::backend::webgl2::WebGl2BackendOptions;
use ratzilla::ratatui::Terminal;
use ratzilla::{CellSized, FontAtlasConfig, WebGl2Backend};
use voxbox_core::app::{App, Device, Settle};
use voxbox_core::link::Link;
use voxbox_core::load::{self, Loading, Msg};
use voxbox_core::render::cmap::ColorMode;
use voxbox_core::render::gfx::Gfx;
use voxbox_core::vfs;
use voxbox_core::vol::nifti;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use web_time::Instant;

use crate::grid::Grid;
use crate::overlay::Overlays;
use crate::remote::{ANCESTORS, Then, Wait, needs_listing, remote_search, unlisted};

/// The font of the text grid (CSS font families, size in CSS pixels).
const FONT: &[&str] = &["Menlo", "Consolas", "DejaVu Sans Mono", "monospace"];
const FONT_SIZE: f32 = 15.0;

/// Where in-memory snapshots go (they are downloaded straight away).
const SNAP_DIR: &str = "/snapshots";

/// The page's address is set to the view's link once the view has been still this long (`Host::sync_url`).
const URL_DEBOUNCE: Duration = Duration::from_millis(400);

/// Loading progress is redrawn this often.
const PROGRESS: Duration = Duration::from_millis(100);

/// The bytes the worker sends are copied into this program's memory this much per frame, so a large image doesn't
/// stop the page for the whole copy.
const COPY_STEP: u32 = 32 << 20;

/// What a pending load does once its files are here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Job {
    /// Load the base image (`load::start`).
    Image,
    /// Load a layer (`load::start_layer`).
    Layer,
    /// Hand the picker the file it chose (`App::want_read`, `App::on_read`): a colour table.
    Read,
}

impl Job {
    fn load(layer: bool) -> Job {
        if layer { Job::Layer } else { Job::Image }
    }
}

/// A load waiting for its files: shown as loading at once, and run (parsed on this thread, which blocks the page
/// briefly) once every file it needs is here. Files held lazily are read by the page's worker first (`Fetch`).
struct Pending {
    job: Job,
    path: PathBuf,
    id: u64,
    /// The progress the loading gauge shows (`Loading::read`): compressed bytes read of all its files.
    read: Arc<AtomicU64>,
    /// Every file the load reads (an image, or a `.hdr` and its `.img`): kept until no pending load needs them.
    needs: Vec<PathBuf>,
    /// The files it asked the worker for.
    fetches: Vec<Fetch>,
    /// Whether the page was asked already for the files its header names (`unknown`): asked once only.
    probed: bool,
}

/// A file the worker is reading for a pending load.
struct Fetch {
    id: u64,
    path: PathBuf,
    /// Its size as given (compressed), to hold it by again once parsed (`vfs::unload`).
    len: u64,
    read: u64,
    /// Its bytes, here from the worker and being copied in (`Host::copy_in`).
    incoming: Option<Incoming>,
    done: bool,
}

/// A file's bytes from the worker, and the copy of them in this program's memory so far.
struct Incoming {
    from: js_sys::Uint8Array,
    to: Vec<u8>,
}

impl Pending {
    fn ready(&self) -> bool {
        self.fetches.iter().all(|f| f.done)
    }

    /// Image files a load reads that it doesn't know yet and aren't here: those its header names once it is here
    /// (a `.nhdr`'s data file), or a DICOM series' other files once its first shows it is DICOM.
    fn unfetched(&self) -> Vec<PathBuf> {
        if matches!(self.job, Job::Read) {
            return Vec::new();
        }
        let files = voxbox_core::vol::files(&self.path);
        files.into_iter().filter(|f| !self.needs.contains(f) && vfs::is_lazy(f)).collect()
    }

    /// Files at a URL its (fetched) header names that nothing has told about: a `.nhdr`'s or `.mih`'s data file
    /// beside a file opened by its URL, which has no folder listing. The page is asked whether they are there
    /// (`Host::probe`), once.
    fn unknown(&self) -> Vec<PathBuf> {
        if self.probed || matches!(self.job, Job::Read) {
            return Vec::new();
        }
        let at_url = |f: &PathBuf| vfs::URL_ROOTS.iter().any(|(root, _)| f.starts_with(root));
        let files = voxbox_core::vol::files(&self.path);
        files.into_iter().filter(|f| !self.needs.contains(f) && !vfs::is_file(f) && at_url(f)).collect()
    }
}

struct Host {
    app: App,
    term: Terminal<Grid>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    settle: Settle,
    overlays: Overlays,
    pending: Vec<Pending>,
    /// The last id given to a fetch.
    next_fetch: u64,
    /// Listings the page is busy with.
    waits: Vec<Wait>,
    next_wait: u64,
    /// A frame is already asked for (animation frame or timer).
    raf: bool,
    timer: Option<i32>,
    /// What wakes `frame`, made once.
    wake: Closure<dyn FnMut()>,
    /// The page's address as last set (or as it was opened), and the view's link waiting to replace it, with when
    /// it last changed (`sync_url`).
    url_shown: Option<String>,
    url_next: Option<(String, Instant)>,
}

thread_local! {
    static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
}

/// Run `f` on the host (unless it is busy: a re-entrant event is dropped rather than panicking).
fn with_host<R>(f: impl FnOnce(&mut Host) -> R) -> Option<R> {
    HOST.with(|h| h.try_borrow_mut().ok().and_then(|mut h| h.as_mut().map(f)))
}

fn window() -> web_sys::Window {
    web_sys::window().expect("a window")
}

fn document() -> web_sys::Document {
    window().document().expect("a document")
}

fn main() {
    console_error_panic_hook::set_once();
    if let Err(e) = start() {
        web_sys::console::error_1(&e);
    }
}

fn start() -> Result<(), JsValue> {
    voxbox_core::vfs::set_memory_only(true);
    let options = WebGl2BackendOptions::new()
        .grid_id("grid")
        .font_atlas_config(FontAtlasConfig::dynamic(FONT, FONT_SIZE))
        .disable_auto_css_resize();
    let backend = WebGl2Backend::new_with_options(options).map_err(|e| JsValue::from_str(&e.to_string()))?;
    let (cw, ch) = backend.cell_size_css_px();
    let font = backend.cell_size_px();
    let term = Terminal::new(Grid(backend)).map_err(|e| JsValue::from_str(&e.to_string()))?;

    let mut app = App::new(String::new(), ColorMode::TrueColor, f64::from(ch / cw.max(1.0)).clamp(0.5, 4.0));
    app.panels.show_menu = true;
    app.files.browse_dir = Some(PathBuf::from("/"));
    // files come from the page: dropped, or through the browser's file chooser (`req.device`)
    app.host.device_files = true;
    app.host.snap_dir = PathBuf::from(SNAP_DIR);
    app.set_gfx(Some(Gfx::canvas((font.0.round() as u16, font.1.round() as u16))), None);

    let (tx, rx) = unbounded();
    let wake = Closure::<dyn FnMut()>::new(frame);
    let overlays = Overlays::new(&document())?;
    HOST.with(|h| {
        *h.borrow_mut() = Some(Host {
            app,
            term,
            tx,
            rx,
            settle: Settle::default(),
            overlays,
            pending: Vec::new(),
            next_fetch: 0,
            waits: Vec::new(),
            next_wait: 0,
            raf: false,
            timer: None,
            wake,
            url_shown: None,
            url_next: None,
        })
    });
    keys::listen()?;
    expose()?;
    request_frame();
    Ok(())
}

/// The functions `index.html` calls with dropped or picked files, and with what its worker read.
fn expose() -> Result<(), JsValue> {
    let w = window();
    let set = |name: &str, f: &JsValue| js_sys::Reflect::set(&w, &name.into(), f).map(drop);
    // whether a file is an image (or an image's data half), to be held by name until it is opened
    let lazy = Closure::<dyn FnMut(String) -> bool>::new(|path: String| held_lazily(Path::new(&path)));
    // a small file: its path (`/folder/sub/file.json`, or `/file.json`) and bytes
    let add = Closure::<dyn FnMut(String, js_sys::Uint8Array)>::new(|path: String, bytes: js_sys::Uint8Array| {
        voxbox_core::vfs::insert(PathBuf::from(path), bytes.to_vec());
    });
    // an image: its path and size; the page keeps the file until it is asked for it (`voxbox_fetch`)
    let add_lazy = Closure::<dyn FnMut(String, f64)>::new(|path: String, len: f64| {
        voxbox_core::vfs::insert_lazy(PathBuf::from(path), len as u64);
    });
    // everything dropped at once has been added: open the images in these paths (files, or folders searched)
    let open = Closure::<dyn FnMut(js_sys::Array)>::new(|roots: js_sys::Array| {
        let roots: Vec<String> = roots.iter().filter_map(|v| v.as_string()).collect();
        with_host(|h| h.app.on_device_files(&roots));
        request_frame();
    });
    // the worker's progress on fetch `id`: compressed bytes read
    let progress = Closure::<dyn FnMut(f64, f64)>::new(|id: f64, read: f64| {
        with_host(|h| h.fetch_progress(id as u64, read as u64));
    });
    // fetch `id` is here: the file's bytes, decompressed
    let fetched = Closure::<dyn FnMut(f64, js_sys::Uint8Array)>::new(|id: f64, bytes: js_sys::Uint8Array| {
        with_host(|h| h.fetched(id as u64, bytes));
        request_frame();
    });
    let failed = Closure::<dyn FnMut(f64, String)>::new(|id: f64, why: String| {
        with_host(|h| h.fetch_failed(id as u64, &why));
        request_frame();
    });
    // a file a remote listing names, by size (`vfs::insert_listed`), and a folder (listed: all its entries are known)
    let add_listed = Closure::<dyn FnMut(String, f64)>::new(|path: String, len: f64| {
        vfs::insert_listed(PathBuf::from(path), len as u64);
    });
    let add_dir = Closure::<dyn FnMut(String, bool)>::new(|path: String, listed: bool| {
        vfs::insert_dir(PathBuf::from(path), listed);
    });
    // the listings asked for under `token` (`voxbox_list`) are in; `error`: one of them failed
    let listed = Closure::<dyn FnMut(f64, Option<String>)>::new(|token: f64, error: Option<String>| {
        with_host(|h| h.listed(token as u64, error));
        request_frame();
    });
    // the page knows where it is: `query` (a link's), `base` (its address, for links), `start`: where the server's
    // file browser starts, and `freesurfer`: FreeSurfer's colour table on the server (each "" without a server)
    let start = Closure::<dyn FnMut(String, String, String, String)>::new(
        |query: String, base: String, start: String, freesurfer: String| {
            with_host(|h| h.start(&query, base, start, freesurfer));
            request_frame();
        },
    );
    // a listed folder's DICOM series, as the server read them: `[{number, description, files: [names]}]`
    let set_dir_series = Closure::<dyn FnMut(String, String)>::new(|dir: String, json: String| {
        voxbox_core::vol::dicom::set_dir_series_json(Path::new(&dir), &json);
    });
    // the server says which files `path`'s DICOM series is (newline-separated; empty: nobody could tell)
    let set_series = Closure::<dyn FnMut(String, String)>::new(|path: String, files: String| {
        let files = files.lines().filter(|l| !l.is_empty()).map(PathBuf::from).collect();
        voxbox_core::vol::dicom::set_series(Path::new(&path), files);
    });
    set("voxbox_add_listed", add_listed.as_ref())?;
    set("voxbox_add_dir", add_dir.as_ref())?;
    set("voxbox_listed", listed.as_ref())?;
    set("voxbox_set_series", set_series.as_ref())?;
    set("voxbox_set_dir_series", set_dir_series.as_ref())?;
    set_dir_series.forget();
    set("voxbox_start", start.as_ref())?;
    set_series.forget();
    add_listed.forget();
    add_dir.forget();
    listed.forget();
    start.forget();
    // the version (voxbox's, shared with this page): the worker's files have fixed names, so the page asks for them
    // by version to get this release's, not a cached older one
    set("voxbox_version", &voxbox_core::VERSION.into())?;
    set("voxbox_lazy", lazy.as_ref())?;
    set("voxbox_add", add.as_ref())?;
    set("voxbox_add_lazy", add_lazy.as_ref())?;
    set("voxbox_open", open.as_ref())?;
    set("voxbox_progress", progress.as_ref())?;
    set("voxbox_fetched", fetched.as_ref())?;
    set("voxbox_fetch_failed", failed.as_ref())?;
    lazy.forget();
    add.forget();
    add_lazy.forget();
    open.forget();
    progress.forget();
    fetched.forget();
    failed.forget();
    Ok(())
}

/// Images (and the `.img` halves of Analyze pairs, NRRD data files and the `.dat` files of MRtrix `.mih` headers)
/// are held by name until opened; other files are small.
fn held_lazily(p: &Path) -> bool {
    let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    voxbox_core::files::is_image(p) || [".img", ".img.gz", ".raw", ".raw.gz", ".dat"].iter().any(|e| name.ends_with(e))
}

/// Ask the page's worker for the file at `path` (it answers through `voxbox_progress` / `voxbox_fetched`).
fn fetch(id: u64, path: &Path) -> Result<(), String> {
    let f = js_sys::Reflect::get(&window(), &"voxbox_fetch".into())
        .ok()
        .and_then(|f| f.dyn_into::<js_sys::Function>().ok())
        .ok_or("the page can't read files")?;
    f.call2(&JsValue::NULL, &(id as f64).into(), &path.to_string_lossy().as_ref().into())
        .map(drop)
        .map_err(|e| e.as_string().unwrap_or_else(|| format!("{e:?}")))
}

/// Ask for a frame soon (the next animation frame), unless one is already coming.
pub fn request_frame() {
    with_host(|h| {
        if !h.raf {
            h.raf = true;
            if let Some(t) = h.timer.take() {
                window().clear_timeout_with_handle(t);
            }
            let _ = window().request_animation_frame(h.wake.as_ref().unchecked_ref());
        }
    });
}

/// One turn of the main loop.
fn frame() {
    let next = with_host(|h| {
        h.raf = false;
        h.timer = None;
        h.step()
    });
    if let Some(Some(wait)) = next {
        with_host(|h| {
            if !h.raf {
                let ms = wait.as_millis().min(i32::MAX as u128) as i32;
                h.timer = window()
                    .set_timeout_with_callback_and_timeout_and_arguments_0(h.wake.as_ref().unchecked_ref(), ms)
                    .ok();
            }
        });
    }
}

impl Host {
    /// Do what the terminal app's loop does after an event, draw, and say when to come back (None: on the next
    /// event).
    fn step(&mut self) -> Option<Duration> {
        self.copy_in();
        self.run_ready();
        self.drain();
        let now = Instant::now();
        self.app.tick(now);
        if self.app.req.quit {
            // a page can't quit itself
            self.app.req.quit = false;
            self.app.notify("close the tab to leave voxbox", false);
        }
        if let Some(q) = self.app.req.expand.take() {
            match remote_search(&q) {
                Some(dir) => self.list(vec![(dir, ANCESTORS, true)], Then::Expand(q)),
                None => {
                    let r = voxbox_core::files::expand(&q);
                    self.app.on_expanded(r);
                }
            }
        }
        self.start_loads();
        if let Some(path) = self.app.req.read.take() {
            self.read_for_app(path);
        }
        if let Some((dir, id)) = self.app.req.listing.take() {
            if unlisted(&dir) {
                self.list(vec![(dir.clone(), 0, false)], Then::Listing(dir, id));
            } else {
                load::start_listing(dir, id, self.tx.clone());
            }
        }
        self.drain();
        // a load can finish into another (one superseded while it ran)
        self.start_loads();

        if self.settle.settled(now) {
            self.resized();
        }
        if !self.settle.pending() {
            let (cw, ch) = self.term.backend().cell_size_css_px();
            match voxbox_core::ui::frame(&mut self.term, &mut self.app) {
                Ok(done) => self.overlays.update(&self.app, done.buffer, (cw, ch)),
                Err(e) => web_sys::console::error_1(&format!("draw: {e}").into()),
            }
        }
        self.downloads();
        let url_wait = self.sync_url(now);

        // a load with nothing to wait for runs on the next frame, once its "loading" frame is on screen; bytes being
        // copied in go on in the next frame
        let copying = self.pending.iter().any(|p| p.fetches.iter().any(|f| f.incoming.is_some()));
        if copying || self.pending.iter().any(Pending::ready) {
            return Some(Duration::from_millis(1));
        }
        let now = Instant::now();
        let loading = self.app.loading.is_some() || !self.app.stack.loads.is_empty();
        [
            loading.then_some(PROGRESS),
            self.settle.wait(now),
            self.app.jump_wait(now),
            self.app.flash_wait(now),
            self.app.play_wait(now),
            url_wait,
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn drain(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            self.app.on_msg(m);
        }
    }

    /// Loads the app asks for: shown as loading now; their files held lazily are asked of the worker.
    fn start_loads(&mut self) {
        if let Some((path, id)) = self.app.begin_load() {
            let l = waiting(&path);
            let read = l.read.clone();
            self.app.loading = Some(l);
            self.wait_for(false, path, id, read, None);
        }
        for (path, id) in self.app.begin_layer_loads() {
            let l = waiting(&path);
            let read = l.read.clone();
            // its `lut=`, or FreeSurfer's for a FreeSurfer label map (read with the image, as `build` will want it)
            let fs = self.app.host.freesurfer_lut.as_deref();
            let lut = self.app.stack.loads.iter().find(|l| l.id == id).and_then(|l| l.spec.table(fs));
            self.app.layer_started(id, l);
            self.wait_for(true, path, id, read, lut);
        }
    }

    /// Queue a load: once the remote folders it needs are listed, ask the worker for each of its files that isn't
    /// here yet: the image's own, its sidecars and gradient tables, and a labels layer's colour table.
    fn wait_for(&mut self, layer: bool, path: PathBuf, id: u64, read: Arc<AtomicU64>, lut: Option<PathBuf>) {
        let mut lists: Vec<(PathBuf, usize, bool)> = Vec::new();
        if needs_listing(&path) {
            lists.push((path.clone(), ANCESTORS, false));
        }
        if let Some(t) = lut.as_ref().filter(|t| needs_listing(t)) {
            lists.push((t.clone(), 0, false));
        }
        if !lists.is_empty() {
            return self.list(lists, Then::Load { layer, path, id, read, lut });
        }
        self.fetch_for(layer, path, id, read, lut);
    }

    /// Ask the worker for the files a load reads (the remote folders they are in are listed by now): the image's
    /// own, its sidecars and gradient tables, and a labels layer's colour table.
    fn fetch_for(&mut self, layer: bool, path: PathBuf, id: u64, read: Arc<AtomicU64>, lut: Option<PathBuf>) {
        // a remote DICOM file: ask the server which files its series is first, not fetch its whole folder
        let dicom_name =
            voxbox_core::vol::dicom::has_dicom_extension(&path) || voxbox_core::vol::dicom::maybe_dicom_name(&path);
        if dicom_name && vfs::is_remote(&path) && voxbox_core::vol::dicom::known_series(&path).is_none() {
            return self.series(path.clone(), Then::Load { layer, path, id, read, lut });
        }
        // a path that doesn't resolve fails as soon as it runs, with the parser's own message
        let mut needs: Vec<PathBuf> = voxbox_core::vol::files(&path);
        needs.extend(voxbox_core::vol::companions(&path));
        needs.extend(lut.filter(|t| vfs::is_file(t)));
        self.fetch_all(Pending { job: Job::load(layer), path, id, read, needs, fetches: Vec::new(), probed: false });
    }

    /// The picker chose a file it can't read yet (`App::want_read`): list its folder if it isn't, then read it.
    fn read_for_app(&mut self, path: PathBuf) {
        match path.parent().filter(|d| unlisted(d)) {
            Some(dir) => {
                let dir = dir.to_path_buf();
                self.list(vec![(dir, 0, false)], Then::Read(path));
            }
            None => self.fetch_read(path),
        }
    }

    /// Ask the worker for a file the picker chose (its folder listed by now); the app hears once it's here
    /// (`App::on_read`, from `run_ready`), or that it can't be.
    fn fetch_read(&mut self, path: PathBuf) {
        if !vfs::is_file(&path) {
            return self.app.on_read(&path, Err("no such file".into()));
        }
        let read = Arc::new(AtomicU64::new(0));
        self.fetch_all(Pending {
            job: Job::Read,
            path: path.clone(),
            id: 0,
            read,
            needs: vec![path],
            fetches: Vec::new(),
            probed: false,
        });
    }

    /// Ask the worker for each file a load needs that isn't here yet, and wait for them.
    fn fetch_all(&mut self, mut p: Pending) {
        for f in p.needs.iter().filter(|f| voxbox_core::vfs::is_lazy(f)) {
            self.next_fetch += 1;
            let len = voxbox_core::vfs::len(f).unwrap_or(0);
            p.fetches.push(Fetch { id: self.next_fetch, path: f.clone(), len, read: 0, incoming: None, done: false });
        }
        for i in 0..p.fetches.len() {
            if let Err(why) = fetch(p.fetches[i].id, &p.fetches[i].path) {
                return self.fail(p, &why);
            }
        }
        self.pending.push(p);
    }

    /// Run (parse) the loads whose files are all here and apply their results, then let go of the bytes no load
    /// still waiting needs.
    ///
    /// Nothing is let go of until all of them have run: two loads can share a file (an image opened and added as a
    /// layer). And each result is applied before that: here a load runs before `load::start` returns, but only sends
    /// its result, and a labels layer's colour table is read when that result is applied (`LayerSpec::build`).
    fn run_ready(&mut self) {
        let (ready, waiting): (Vec<Pending>, Vec<Pending>) =
            std::mem::take(&mut self.pending).into_iter().partition(Pending::ready);
        self.pending = waiting;
        // a file at a URL only its (now fetched) header names, which the page hasn't looked for: ask it, then go on
        let (unknown, ready): (Vec<Pending>, Vec<Pending>) = ready.into_iter().partition(|p| !p.unknown().is_empty());
        for mut p in unknown {
            let files = p.unknown();
            p.probed = true;
            self.probe(files, Then::Resume(Box::new(p)));
        }
        // a file only its (now fetched) header names, as a `.nhdr` names its data file: fetch that too, then run
        let (more, ready): (Vec<Pending>, Vec<Pending>) = ready.into_iter().partition(|p| !p.unfetched().is_empty());
        for mut p in more {
            p.needs.extend(p.unfetched());
            self.fetch_all(p);
        }
        for p in &ready {
            match p.job {
                Job::Image => drop(load::start(p.path.clone(), p.id, self.tx.clone())),
                Job::Layer => drop(load::start_layer(p.path.clone(), p.id, self.tx.clone())),
                Job::Read => self.app.on_read(&p.path, Ok(())),
            }
            self.drain();
        }
        for f in ready.iter().flat_map(|p| &p.fetches) {
            if !self.pending.iter().any(|q| q.needs.contains(&f.path)) {
                voxbox_core::vfs::unload(&f.path, f.len);
            }
        }
    }

    /// The fetch with this id, and its load.
    fn fetch_mut(&mut self, id: u64) -> Option<(&mut Pending, usize)> {
        self.pending.iter_mut().find_map(|p| p.fetches.iter().position(|f| f.id == id).map(|i| (p, i)))
    }

    fn fetch_progress(&mut self, id: u64, read: u64) {
        if let Some((p, i)) = self.fetch_mut(id) {
            p.fetches[i].read = read.min(p.fetches[i].len);
            let sum = p.fetches.iter().map(|f| f.read).sum();
            p.read.store(sum, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// The worker's bytes for a fetch: copied in over the next frames (`copy_in`).
    fn fetched(&mut self, id: u64, bytes: js_sys::Uint8Array) {
        let Some(k) = self.pending.iter().position(|p| p.fetches.iter().any(|f| f.id == id)) else { return };
        let mut to = Vec::new();
        if to.try_reserve_exact(bytes.length() as usize).is_err() {
            let p = self.pending.remove(k);
            return self.fail(p, &format!("not enough memory for {} MB", bytes.length() >> 20));
        }
        if let Some(f) = self.pending[k].fetches.iter_mut().find(|f| f.id == id) {
            f.incoming = Some(Incoming { from: bytes, to });
        }
    }

    /// Copy up to [`COPY_STEP`] bytes from the worker into memory; a file copied in full is held (`vfs::insert`)
    /// and its fetch done.
    fn copy_in(&mut self) {
        let mut budget = COPY_STEP;
        for p in &mut self.pending {
            for f in &mut p.fetches {
                let Some(inc) = &mut f.incoming else { continue };
                let (at, total) = (inc.to.len() as u32, inc.from.length());
                let n = (total - at).min(budget);
                inc.to.resize((at + n) as usize, 0);
                inc.from.subarray(at, at + n).copy_to(&mut inc.to[at as usize..]);
                budget -= n;
                if at + n == total {
                    let inc = f.incoming.take().expect("being copied");
                    voxbox_core::vfs::insert(f.path.clone(), inc.to);
                    f.done = true;
                    f.read = f.len;
                }
                if budget == 0 {
                    break;
                }
            }
            let sum = p.fetches.iter().map(|f| f.read).sum();
            p.read.store(sum, std::sync::atomic::Ordering::Relaxed);
            if budget == 0 {
                break;
            }
        }
    }

    fn fetch_failed(&mut self, id: u64, why: &str) {
        let Some(k) = self.pending.iter().position(|p| p.fetches.iter().any(|f| f.id == id)) else { return };
        let p = self.pending.remove(k);
        let file = p.fetches.iter().find(|f| f.id == id).map(|f| f.path.display().to_string()).unwrap_or_default();
        self.fail(p, &format!("{file}: {why}"));
    }

    /// A load that can't run: the app hears it failed, as from a load that ran.
    fn fail(&mut self, p: Pending, why: &str) {
        let m = match p.job {
            Job::Image => Msg::Failed(p.id, why.to_string()),
            Job::Layer => Msg::LayerFailed(p.id, why.to_string()),
            Job::Read => return self.app.on_read(&p.path, Err(why.to_string())),
        };
        let _ = self.tx.send(m);
    }

    /// The page's size settled: fit the grid to it, and redraw everything.
    fn resized(&mut self) {
        let b = self.term.backend_mut();
        if let Err(e) = b.resize_canvas() {
            web_sys::console::error_1(&format!("resize: {e}").into());
        }
        let (cw, ch) = b.cell_size_css_px();
        let font = b.cell_size_px();
        self.app.display.cell_aspect = f64::from(ch / cw.max(1.0)).clamp(0.5, 4.0);
        if let Some(g) = &self.app.display.gfx {
            g.set_font((font.0.round() as u16, font.1.round() as u16));
        }
        self.app.req.clear = true;
    }

    /// Keep the page's address in step with the view: its link (as `Y` copies it), once it has stayed the same for
    /// [`URL_DEBOUNCE`] (so moving the cursor, dragging or playing doesn't rewrite it every frame). Says when to come
    /// back to set it. A view that can't be linked to (a dropped file) leaves the bare address; with nothing shown
    /// yet (a link still loading), the address is left as it is, so a reload still opens it.
    fn sync_url(&mut self, now: Instant) -> Option<Duration> {
        let share = self.app.host.share.as_ref()?;
        let want = match Link::of_app(&self.app, |p| share.source(p)) {
            Ok(link) => link.encode(&share.base),
            Err(_) if self.app.vol.is_some() => share.base.clone(),
            Err(_) => return None,
        };
        if self.url_shown.as_ref() == Some(&want) {
            self.url_next = None;
            return None;
        }
        let since = match &self.url_next {
            Some((next, since)) if *next == want => *since,
            _ => {
                self.url_next = Some((want, now));
                now
            }
        };
        let left = URL_DEBOUNCE.saturating_sub(now.duration_since(since));
        if !left.is_zero() {
            return Some(left);
        }
        self.flush_url();
        None
    }

    /// Set the page's address to the link waiting for it now.
    fn flush_url(&mut self) {
        let Some((url, _)) = self.url_next.take() else { return };
        if let Err(e) = set_address(&url) {
            web_sys::console::error_1(&e);
        }
        self.url_shown = Some(url);
    }

    /// Snapshots the app saved: hand them to the user as downloads.
    fn downloads(&mut self) {
        for (path, data) in voxbox_core::vfs::take_written() {
            let name = path.file_name().map_or_else(|| "voxbox.png".into(), |n| n.to_string_lossy().into_owned());
            if let Err(e) = download(&name, &data) {
                web_sys::console::error_1(&e);
            }
        }
    }
}

/// Replace the page's address (a link on this page's own origin) without adding to its history, keeping the
/// history entry's state.
fn set_address(url: &str) -> Result<(), JsValue> {
    let history = window().history()?;
    history.replace_state_with_url(&history.state()?, "", Some(url))
}

/// The page's address now.
pub(crate) fn address() -> Option<String> {
    window().location().href().ok()
}

/// Progress for a load that hasn't started yet.
fn waiting(path: &Path) -> Loading {
    Loading { read: Arc::new(AtomicU64::new(0)), total: nifti::disk_size(path), started: Instant::now() }
}

fn download(name: &str, data: &[u8]) -> Result<(), JsValue> {
    let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(data));
    let opts = web_sys::BlobPropertyBag::new();
    opts.set_type("image/png");
    let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &opts)?;
    let url = web_sys::Url::create_object_url_with_blob(&blob)?;
    let a: web_sys::HtmlAnchorElement = document().create_element("a")?.dyn_into()?;
    a.set_href(&url);
    a.set_download(name);
    a.click();
    web_sys::Url::revoke_object_url(&url)
}

/// A key or mouse event from the page.
pub fn on_key(k: voxbox_core::input::KeyEvent) {
    let asked = with_host(|h| {
        h.app.tick(Instant::now());
        h.app.handle_key(k);
        (h.app.req.device.take(), h.app.req.clipboard.take())
    });
    asked_for(asked);
}

pub fn on_mouse(m: voxbox_core::input::MouseEvent) {
    let asked = with_host(|h| {
        h.app.tick(Instant::now());
        h.app.handle_mouse(m);
        (h.app.req.device.take(), h.app.req.clipboard.take())
    });
    asked_for(asked);
}

/// What a key or click asked the page for (the file chooser, the clipboard), while it is still being handled:
/// browsers only allow these for something the user just did.
fn asked_for(asked: Option<(Option<Device>, Option<String>)>) {
    let (device, clip) = asked.unwrap_or_default();
    choose(device);
    if let Some(text) = clip {
        let f = js_sys::Reflect::get(&window(), &"voxbox_copy".into())
            .ok()
            .and_then(|f| f.dyn_into::<js_sys::Function>().ok());
        if let Some(f) = f
            && let Err(e) = f.call1(&JsValue::NULL, &text.into())
        {
            web_sys::console::error_1(&e);
        }
    }
    request_frame();
}

/// The browser's file chooser, if the picker asked for it. Called while the key or click that asked is still being
/// handled: browsers only open a file chooser for something the user just did. What is chosen comes back through
/// `voxbox_add` / `voxbox_open`.
fn choose(d: Option<Device>) {
    let Some(d) = d else { return };
    let kind = match d {
        Device::Files => "files",
        Device::Folder => "folder",
    };
    let f = js_sys::Reflect::get(&window(), &"voxbox_choose".into())
        .ok()
        .and_then(|f| f.dyn_into::<js_sys::Function>().ok());
    if let Some(f) = f
        && let Err(e) = f.call1(&JsValue::NULL, &kind.into())
    {
        web_sys::console::error_1(&e);
    }
}

/// The page lost focus, as when the address bar is clicked: show this view's link there now, not after the wait.
pub fn on_blur() {
    with_host(Host::flush_url);
}

pub fn on_resize() {
    with_host(|h| h.settle.resized(Instant::now()));
    request_frame();
}

/// The grid's cell size in CSS pixels (to turn mouse positions into cells).
pub fn cell_css() -> Option<(f32, f32)> {
    with_host(|h| h.term.backend().cell_size_css_px())
}
