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
//! This is the terminal app's main loop (`src/main.rs`) turned inside out: instead of waiting on channels, the page's
//! events (keys, mouse, resizes, files) and timers each run `frame`, which does what the loop body does and then
//! asks for the next wake-up.

mod grid;
mod keys;
mod overlay;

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
use voxbox_core::load::{self, Loading, Msg};
use voxbox_core::render::cmap::ColorMode;
use voxbox_core::render::gfx::Gfx;
use voxbox_core::vol::nifti;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use web_time::Instant;

use crate::grid::Grid;
use crate::overlay::Overlays;

/// The font of the text grid (CSS font families, size in CSS pixels).
const FONT: &[&str] = &["Menlo", "Consolas", "DejaVu Sans Mono", "monospace"];
const FONT_SIZE: f32 = 15.0;

/// Where in-memory snapshots go (they are downloaded straight away).
const SNAP_DIR: &str = "/snapshots";

/// Loading progress is redrawn this often.
const PROGRESS: Duration = Duration::from_millis(100);

/// The bytes the worker sends are copied into this program's memory this much per frame, so a large image doesn't
/// stop the page for the whole copy.
const COPY_STEP: u32 = 32 << 20;

/// A load waiting for its files: shown as loading at once, and run (parsed on this thread, which blocks the page
/// briefly) once every file it needs is here. Files held lazily are read by the page's worker first (`Fetch`).
struct Pending {
    /// A layer (`load::start_layer`) or the base image (`load::start`).
    layer: bool,
    path: PathBuf,
    id: u64,
    /// The progress the loading gauge shows (`Loading::read`): compressed bytes read of all its files.
    read: Arc<AtomicU64>,
    /// Every file the load reads (an image, or a `.hdr` and its `.img`): kept until no pending load needs them.
    needs: Vec<PathBuf>,
    /// The files it asked the worker for.
    fetches: Vec<Fetch>,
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
    /// A frame is already asked for (animation frame or timer).
    raf: bool,
    timer: Option<i32>,
    /// What wakes `frame`, made once.
    wake: Closure<dyn FnMut()>,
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
    app.show_menu = true;
    app.browse_dir = Some(PathBuf::from("/"));
    // files come from the page: dropped, or through the browser's file chooser (`want_device`)
    app.device_files = true;
    app.snap_dir = PathBuf::from(SNAP_DIR);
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
            raf: false,
            timer: None,
            wake,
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

/// Images (and the `.img` halves of Analyze pairs) are held by name until opened; other files are small.
fn held_lazily(p: &Path) -> bool {
    let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    voxbox_core::files::is_image(p) || name.ends_with(".img") || name.ends_with(".img.gz")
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
        if self.app.quit {
            // a page can't quit itself
            self.app.quit = false;
            self.app.notify("close the tab to leave voxbox", false);
        }
        if let Some(q) = self.app.expand.take() {
            let r = voxbox_core::files::expand(&q);
            self.app.on_expanded(r);
        }
        self.start_loads();
        if let Some((dir, id)) = self.app.want_listing.take() {
            load::start_listing(dir, id, self.tx.clone());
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

        // a load with nothing to wait for runs on the next frame, once its "loading" frame is on screen; bytes being
        // copied in go on in the next frame
        let copying = self.pending.iter().any(|p| p.fetches.iter().any(|f| f.incoming.is_some()));
        if copying || self.pending.iter().any(Pending::ready) {
            return Some(Duration::from_millis(1));
        }
        let now = Instant::now();
        let loading = self.app.loading.is_some() || !self.app.layer_loads.is_empty();
        [
            loading.then_some(PROGRESS),
            self.settle.wait(now),
            self.app.jump_wait(now),
            self.app.flash_wait(now),
            self.app.play_wait(now),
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
            self.wait_for(false, path, id, read);
        }
        for (path, id) in self.app.begin_layer_loads() {
            let l = waiting(&path);
            let read = l.read.clone();
            self.app.layer_started(id, l);
            self.wait_for(true, path, id, read);
        }
    }

    /// Queue a load, asking the worker for each of its files that isn't here yet.
    fn wait_for(&mut self, layer: bool, path: PathBuf, id: u64, read: Arc<AtomicU64>) {
        // a path that doesn't resolve fails as soon as it runs, with the parser's own message
        let needs: Vec<PathBuf> =
            nifti::resolve(&path).map(|(h, img)| [Some(h), img].into_iter().flatten().collect()).unwrap_or_default();
        let mut p = Pending { layer, path, id, read, needs, fetches: Vec::new() };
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

    /// Run (parse) the loads whose files are all here, then let go of the bytes no other load still needs.
    fn run_ready(&mut self) {
        let (ready, waiting): (Vec<Pending>, Vec<Pending>) =
            std::mem::take(&mut self.pending).into_iter().partition(Pending::ready);
        self.pending = waiting;
        for p in ready {
            if p.layer {
                drop(load::start_layer(p.path, p.id, self.tx.clone()));
            } else {
                drop(load::start(p.path, p.id, self.tx.clone()));
            }
            for f in &p.fetches {
                if !self.pending.iter().any(|q| q.needs.contains(&f.path)) {
                    voxbox_core::vfs::unload(&f.path, f.len);
                }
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
        let m = if p.layer { Msg::LayerFailed(p.id, why.to_string()) } else { Msg::Failed(p.id, why.to_string()) };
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
        self.app.cell_aspect = f64::from(ch / cw.max(1.0)).clamp(0.5, 4.0);
        if let Some(g) = &self.app.gfx {
            g.set_font((font.0.round() as u16, font.1.round() as u16));
        }
        self.app.clear = true;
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
    let chooser = with_host(|h| {
        h.app.tick(Instant::now());
        h.app.handle_key(k);
        h.app.want_device.take()
    });
    choose(chooser.flatten());
    request_frame();
}

pub fn on_mouse(m: voxbox_core::input::MouseEvent) {
    let chooser = with_host(|h| {
        h.app.tick(Instant::now());
        h.app.handle_mouse(m);
        h.app.want_device.take()
    });
    choose(chooser.flatten());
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

pub fn on_resize() {
    with_host(|h| h.settle.resized(Instant::now()));
    request_frame();
}

/// The grid's cell size in CSS pixels (to turn mouse positions into cells).
pub fn cell_css() -> Option<(f32, f32)> {
    with_host(|h| h.term.backend().cell_size_css_px())
}
