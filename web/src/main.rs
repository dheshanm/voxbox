//! voxbox in the browser.
//!
//! The terminal app's UI (`voxbox::ui`) drawn by Ratzilla's WebGL2 backend, with full-resolution slices on canvases
//! laid over the text grid (`voxbox::render::gfx`'s canvas output). Files come from the page: `index.html` reads
//! what is dropped, or chosen in the browser's file chooser (the picker's "from this computer" rows, through
//! `voxbox_choose`), and hands each file to `voxbox_add`, then the paths to `voxbox_open`. They live in memory
//! (`voxbox::vfs`) and never leave the browser.
//!
//! This is the terminal app's main loop (`src/main.rs`) turned inside out: instead of waiting on channels, the page's
//! events (keys, mouse, resizes, files) and timers each run `frame`, which does what the loop body does and then
//! asks for the next wake-up.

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
use voxbox::app::{App, Device, Settle};
use voxbox::load::{self, Loading, Msg};
use voxbox::render::cmap::ColorMode;
use voxbox::render::gfx::Gfx;
use voxbox::vol::nifti;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use web_time::Instant;

use crate::overlay::Overlays;

/// The font of the text grid (CSS font families, size in CSS pixels).
const FONT: &[&str] = &["Menlo", "Consolas", "DejaVu Sans Mono", "monospace"];
const FONT_SIZE: f32 = 15.0;

/// Where in-memory snapshots go (they are downloaded straight away).
const SNAP_DIR: &str = "/snapshots";

/// Loading progress is redrawn this often.
const PROGRESS: Duration = Duration::from_millis(100);

/// A load whose "loading" frame has been drawn, to run on the next frame (the browser has no threads: a load blocks
/// the page while it runs, so the page shows that it is loading first).
enum Pending {
    Base(PathBuf, u64),
    Layer(PathBuf, u64),
}

struct Host {
    app: App,
    term: Terminal<WebGl2Backend>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    settle: Settle,
    overlays: Overlays,
    pending: Vec<Pending>,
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
    voxbox::vfs::set_memory_only(true);
    let options = WebGl2BackendOptions::new()
        .grid_id("grid")
        .font_atlas_config(FontAtlasConfig::dynamic(FONT, FONT_SIZE))
        .disable_auto_css_resize();
    let backend = WebGl2Backend::new_with_options(options).map_err(|e| JsValue::from_str(&e.to_string()))?;
    let (cw, ch) = backend.cell_size_css_px();
    let font = backend.cell_size_px();
    let term = Terminal::new(backend).map_err(|e| JsValue::from_str(&e.to_string()))?;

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

/// The functions `index.html` calls with dropped or picked files.
fn expose() -> Result<(), JsValue> {
    let w = window();
    // one file: its path (`/folder/sub/file.nii.gz`, or `/file.nii.gz`) and bytes
    let add = Closure::<dyn FnMut(String, js_sys::Uint8Array)>::new(|path: String, bytes: js_sys::Uint8Array| {
        voxbox::vfs::insert(PathBuf::from(path), bytes.to_vec());
    });
    // everything dropped at once has been added: open the images in these paths (files, or folders searched)
    let open = Closure::<dyn FnMut(js_sys::Array)>::new(|roots: js_sys::Array| {
        let roots: Vec<String> = roots.iter().filter_map(|v| v.as_string()).collect();
        with_host(|h| h.app.on_device_files(&roots));
        request_frame();
    });
    js_sys::Reflect::set(&w, &"voxbox_add".into(), add.as_ref())?;
    js_sys::Reflect::set(&w, &"voxbox_open".into(), open.as_ref())?;
    add.forget();
    open.forget();
    Ok(())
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
        // loads whose "loading" frame is on screen
        for p in std::mem::take(&mut self.pending) {
            match p {
                Pending::Base(path, id) => drop(load::start(path, id, self.tx.clone())),
                Pending::Layer(path, id) => drop(load::start_layer(path, id, self.tx.clone())),
            }
        }
        self.drain();
        let now = Instant::now();
        self.app.tick(now);
        if self.app.quit {
            // a page can't quit itself
            self.app.quit = false;
            self.app.notify("close the tab to leave voxbox", false);
        }
        if let Some(q) = self.app.expand.take() {
            let r = voxbox::files::expand(&q);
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
            match voxbox::ui::frame(&mut self.term, &mut self.app) {
                Ok(done) => self.overlays.update(&self.app, done.buffer, (cw, ch)),
                Err(e) => web_sys::console::error_1(&format!("draw: {e}").into()),
            }
        }
        self.downloads();

        if !self.pending.is_empty() {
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

    /// Loads the app asks for: shown as loading now, read on the next frame.
    fn start_loads(&mut self) {
        if let Some((path, id)) = self.app.begin_load() {
            self.app.loading = Some(waiting(&path));
            self.pending.push(Pending::Base(path, id));
        }
        for (path, id) in self.app.begin_layer_loads() {
            self.app.layer_started(id, waiting(&path));
            self.pending.push(Pending::Layer(path, id));
        }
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
        for (path, data) in voxbox::vfs::take_written() {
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
pub fn on_key(k: voxbox::input::KeyEvent) {
    let chooser = with_host(|h| {
        h.app.tick(Instant::now());
        h.app.handle_key(k);
        h.app.want_device.take()
    });
    choose(chooser.flatten());
    request_frame();
}

pub fn on_mouse(m: voxbox::input::MouseEvent) {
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
