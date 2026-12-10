//! Application state, keys and mouse. Drawing lives in `ui`; loading in `load`.
//!
//! [`App`] is the whole state of the viewer, and its methods are everything a key, a click or a finished load can do
//! to it. It draws nothing and does no I/O: the hosts (the terminal app in `crates/voxbox`, the browser in
//! `crates/voxbox-web`) feed it events (`handle_key`, `handle_mouse`, `on_msg`, `tick`), draw it (`ui::draw`), and on
//! each turn of their main loop carry out what it asks of them ([`Requests`], `App::req`: a file to load, a folder to
//! list, a file to read, text for the clipboard, a full redraw, quitting).
//!
//! Its state is in groups: the image shown (`vol`) and where the user is in it ([`Nav`]); the views ([`Layout`]) and
//! how they're drawn ([`Display`]); the layers ([`Stack`]) and the files ([`FileNav`], with the picker); what is open
//! over the view ([`Panels`], [`WinBox`], [`Modes`]); playback ([`Playback`]); the mouse ([`Pointer`]); and what the
//! host set up ([`Host`]).
//!
//! Its methods are split by what they act on: `files`, `picker`, `layers`, `panes`, `views`, `window` (display
//! windows and the window box), `goto` (go-to and jump), `play`, `keys` (keys and the actions shared with the
//! menubar), `menu`, `mouse`, and `hits` (screen regions from the last frame, for the mouse).

use std::cell::RefCell;
use std::path::{Component, Path, PathBuf};

use crate::input::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use crate::action::{Action, MENUS, MenuOpen};
use crate::load::{Loading, Msg};
use crate::render::Plane;
use crate::render::cmap::{ColorMode, Colormap, Window};
use crate::render::gfx::Gfx;
use crate::render::jump::JumpGrid;
use crate::render::layer::{Kind, Layer, LayerSpec, LayerT, Layers, Style};
use crate::render::view::{Frame, Region};
use crate::snapshot;
use crate::vol::Volume;

mod files;
mod goto;
mod hits;
mod keys;
mod layers;
mod menu;
mod mouse;
mod panes;
mod picker;
mod play;
mod views;
mod window;

pub use files::FileNav;
pub use goto::Modes;
pub use goto::{Goto, JUMP_TIMEOUT, Jump, parse_goto};
pub use hits::{GRAD_MIN_AREA, Hits, ImageGeom, Series, TS_MIN_AREA, TsHit, ViewHit};
pub use layers::LayerLoad;
pub use layers::Stack;
pub use mouse::DOUBLE_CLICK;
use mouse::Drag;
pub use mouse::Pointer;
pub use panes::Meta;
pub use picker::{Browser, Device, Picker, Purpose, Row, Tab};
pub use play::Playback;
pub use play::{PLAY_FPS, PLAY_FPS_RANGE, PLAY_RATES, Play, play_max};
pub use views::Layout;
pub use views::{Lightbox, View, Zoom};
pub use window::WinBox;
pub use window::{Track, WinEdit, WinField, WinHit};

/// A start-up cursor position (`--at`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum At {
    /// World position in mm (scanner/template space).
    Mm([f64; 3]),
    /// Voxel (slice) indices i, j, k as stored in the file, as the status bar's `vox` shows them.
    Vox([usize; 3]),
}

/// Where to start once the volume has loaded (command-line options); unset fields keep the defaults.
#[derive(Debug, Clone, Copy, Default)]
pub struct Startup {
    /// Cursor at this position, moved to the nearest voxel inside the volume.
    pub at: Option<At>,
    /// Volume index (0-based), clamped to the last volume.
    pub vol: Option<usize>,
    /// Display window instead of the automatic range.
    pub window: Option<(f32, f32)>,
}

pub struct App {
    /// File name as given on the command line (shown while loading).
    pub file: String,
    pub vol: Option<Box<Volume>>,
    pub loading: Option<Loading>,
    pub error: Option<String>,
    /// Applied by `set_volume`.
    pub start: Startup,
    /// Where the user is: the shared cursor, the volume, and the panes.
    pub nav: Nav,
    /// Which view is up: the zoom view and its zoom per plane, the lightbox, and the views to go back to.
    pub layout: Layout,
    /// How images are drawn: crosshair, plane colours, orientation convention, the base image's window and colour
    /// map, and terminal graphics.
    pub display: Display,
    /// The layers over the base image, the selected one, and those waiting to load or loading.
    pub stack: Stack,
    /// The files given and the one shown, loading the next one, and the file picker.
    pub files: FileNav,
    /// What is open over the view: help, About, the metadata panel, the time-series plot, the layer strip, the menus
    /// and the footer message.
    pub panels: Panels,
    /// The window box under the layers panel.
    pub winbox: WinBox,
    /// The go-to prompt and jump mode.
    pub modes: Modes,
    /// Playing through the volumes of a 4D image.
    pub playback: Playback,
    /// The mouse: where the last frame drew what, and what the pointer is doing.
    pub pointer: Pointer,
    /// Requests to the host, carried out on every turn of its main loop: the app itself does no I/O.
    pub req: Requests,
    /// What the host (the terminal app or the browser) set up: what it can do, and where things go.
    pub host: Host,
}

/// Where the user is: the shared cursor, the volume, and the panes.
pub struct Nav {
    /// Shared cursor in canonical (RAS+) voxel coordinates; every pane shows the slice through it.
    pub cursor: [usize; 3],
    /// Volume index along the 4th axis.
    pub t: usize,
    pub active: Plane,
    /// Visibility per plane (indexed by `Plane::index`).
    pub visible: [bool; 3],
}

/// How images are drawn: crosshair, plane colours, orientation convention, the base image's window and colour map,
/// and terminal graphics.
pub struct Display {
    pub crosshair: bool,
    /// Plane colours (`P`, on by default): each crosshair line, and each pane's number, in the colour of its plane
    /// (`cmap::PLANE_RGB`), so that a line in one pane is seen to be the slice another pane shows. Off: both lines in
    /// the colour map's crosshair colour.
    pub plane_colors: bool,
    pub radiological: bool,
    pub window: Window,
    pub cmap: Colormap,
    pub mode: ColorMode,
    pub cell_aspect: f64,
    /// Terminal graphics, when the terminal supports a protocol (see `render::gfx::detect`).
    pub gfx: Option<Gfx>,
    /// Draw with `gfx` (true) or half blocks (false); `g` toggles.
    pub use_gfx: bool,
    /// Why graphics are unavailable, if detection had something to say.
    pub gfx_note: Option<String>,
    /// Interpolate (bilinear) when enlarging. Off by default: voxels are shown as they are, crisp squares, which is
    /// what QC needs; `s` toggles, `--smooth` starts with it on.
    pub smooth: bool,
}

/// What is open over the view: help, About, the metadata panel, the time-series plot, the layer strip, the menus and
/// the footer message.
pub struct Panels {
    pub show_help: bool,
    /// How far the help box is scrolled (lines); clamped to `Hits::help_max` as it is drawn.
    pub help_scroll: usize,
    /// The About box (Help → About), until a key or click closes it.
    pub show_about: bool,
    /// Metadata panel (header or sidecar), if open.
    pub meta: Option<Meta>,
    /// Keys go to the metadata panel (scrolling) rather than the panes.
    pub meta_focus: bool,
    /// Scroll offset per panel tab (lines); clamped when drawn.
    pub meta_scroll: [usize; 3],
    /// Time-series plot under the image for 4D files (`t` toggles).
    pub show_ts: bool,
    /// The layer strip beside the panes: each image of the stack on its own, where there is room. Off until asked
    /// for (`u` toggles, `--strip` starts with it).
    pub show_strip: bool,
    /// A short message in the footer (a saved snapshot), until it expires.
    pub flash: Option<Flash>,
    /// The menubar row above the header (`--no-menu` turns it off; F10 still opens the menus, over the header).
    pub show_menu: bool,
    /// The open menu, if any.
    pub menu: Option<MenuOpen>,
}

/// Requests to the host, carried out on every turn of its main loop (each `Option` taken, each flag reset): the app
/// itself does no I/O.
pub struct Requests {
    pub quit: bool,
    /// Ask the main loop for a full terminal redraw (images must be re-sent after overlays or mode switches).
    pub clear: bool,
    /// A path, directory or glob typed in the picker, for the main loop to expand (`files::expand`), which then
    /// calls `on_expanded`.
    pub expand: Option<String>,
    /// A directory for the main loop to list (`load::start_listing`), and the listing's id; the result comes back
    /// as `Msg::Listed`.
    pub listing: Option<(PathBuf, u64)>,
    /// The host's file chooser, asked for by the picker; the files come back through `App::on_device_files`.
    pub device: Option<Device>,
    /// A file the picker chose that the host must read first (the browser's remote files are held by name until
    /// read, `vfs::is_lazy`; one in a folder not listed yet isn't held at all). The host lists its folder if need
    /// be, reads it, and answers through `App::on_read`.
    pub read: Option<PathBuf>,
    /// Text to put on the clipboard (a link), for the host to take while the key that asked is being handled.
    pub clipboard: Option<String>,
}

/// What the host (the terminal app or the browser) set up: what it can do, and where things go.
pub struct Host {
    /// Where `S` saves snapshots (the working directory).
    pub snap_dir: PathBuf,
    /// The host can ask the user for files from their computer (the browser, where voxbox only sees files it is
    /// given): the picker's browser then starts with rows for that, and the welcome screen says files can be dropped.
    pub device_files: bool,
    /// FreeSurfer's colour table, for FreeSurfer label maps given no `lut=` (`LayerSpec::table`): from
    /// `$FREESURFER_HOME` in the terminal, from the server (`voxbox-server --freesurfer-home`) in the browser.
    pub freesurfer_lut: Option<PathBuf>,
    /// Where links to this view go (`Y`, `crate::link`); None: links can't be made here.
    pub share: Option<crate::link::Share>,
}

/// A message shown in the footer for a few seconds.
#[derive(Debug, Clone, PartialEq)]
pub struct Flash {
    pub text: String,
    pub error: bool,
    pub until: web_time::Instant,
}

/// How long a footer message stays.
pub const FLASH_TIME: std::time::Duration = std::time::Duration::from_secs(4);

impl App {
    pub fn new(file: String, mode: ColorMode, cell_aspect: f64) -> Self {
        App {
            file,
            vol: None,
            loading: None,
            error: None,
            nav: Nav { cursor: [0; 3], t: 0, active: Plane::Axial, visible: [true; 3] },
            layout: Layout {
                zoom: None,
                zooms: [Zoom::default(); 3],
                lightbox: None,
                back: Vec::new(),
                lb_last: Lightbox::default(),
                lb_extent: RefCell::new(None),
            },
            display: Display {
                crosshair: true,
                plane_colors: true,
                radiological: false,
                window: Window { lo: 0.0, hi: 1.0 },
                cmap: Colormap::Gray,
                mode,
                cell_aspect,
                smooth: false,
                gfx: None,
                use_gfx: false,
                gfx_note: None,
            },
            panels: Panels {
                show_help: false,
                help_scroll: 0,
                show_about: false,
                meta: None,
                meta_focus: false,
                meta_scroll: [0; 3],
                show_ts: true,
                show_strip: false,
                show_menu: false,
                menu: None,
                flash: None,
            },
            req: Requests {
                listing: None,
                read: None,
                device: None,
                clipboard: None,
                expand: None,
                clear: false,
                quit: false,
            },
            winbox: WinBox { focus: false, edit: WinEdit::default(), hist: RefCell::new(None) },
            pointer: Pointer { hits: RefCell::new(Hits::default()), drag: None, hover: None, last_click: None },
            start: Startup::default(),
            files: FileNav {
                list: Vec::new(),
                idx: 0,
                want: None,
                load_id: 0,
                carry: None,
                picker: None,
                browse_dir: None,
                next_list_id: 0,
            },
            modes: Modes { goto: None, jump: None, jump_timeout: JUMP_TIMEOUT },
            stack: Stack {
                layers: Layers::default(),
                sel: 0,
                want: Vec::new(),
                loads: Vec::new(),
                next_id: 0,
                error: None,
            },
            host: Host {
                device_files: false,
                share: None,
                snap_dir: PathBuf::from("."),
                freesurfer_lut: crate::render::layer::freesurfer_table(),
            },
            playback: Playback { run: None, fps: PLAY_FPS },
        }
    }

    /// Show a loaded volume: cursor at the centre, first volume, automatic window, unless `start` says otherwise.
    /// After a switch from another file, the cursor keeps its world position and the volume index is kept.
    pub fn set_volume(&mut self, v: Box<Volume>) {
        let st = self.start;
        let (at, vol) = match self.files.carry {
            Some((mm, t)) => (Some(At::Mm(mm)), Some(t)),
            None => (st.at, st.vol),
        };
        self.nav.cursor = match at {
            Some(At::Vox(ijk)) => Some(v.canon.from_voxel(ijk)),
            Some(At::Mm(mm)) => v.canon.from_world(mm).map(|c| v.canon.nearest(c)),
            None => None,
        }
        .unwrap_or_else(|| v.canon.dims.map(|d| d / 2));
        self.nav.t = vol.unwrap_or(0).min(v.nt.saturating_sub(1));
        self.display.window = match st.window {
            Some((lo, hi)) => Window { lo, hi },
            None => Window { lo: v.range.0, hi: v.range.1 },
        };
        self.vol = Some(v);
        self.loading = None;
        self.error = None;
        self.modes.jump = None;
    }

    /// A load finished. Results of superseded loads, or of a load the user has already moved past (another file is
    /// waiting in `want`), are dropped.
    pub fn on_msg(&mut self, m: Msg) {
        // layers first: their ids are separate, and they must not touch the base file's load state
        let id = match m {
            Msg::LayerLoaded(id, v) => return self.on_layer(id, Ok(v)),
            Msg::LayerFailed(id, e) => return self.on_layer(id, Err(e)),
            // listings neither: they belong to the picker
            Msg::Listed(id, dir, r) => return self.on_listed(id, dir, r),
            Msg::Loaded(id, _) | Msg::Failed(id, _) => id,
        };
        if id != self.files.load_id {
            return;
        }
        self.loading = None;
        if self.files.want.is_some() {
            return;
        }
        match m {
            Msg::Loaded(_, v) => self.set_volume(v),
            Msg::Failed(_, e) => self.error = Some(e),
            Msg::LayerLoaded(..) | Msg::LayerFailed(..) | Msg::Listed(..) => {}
        }
    }

    /// End jump mode if its time is up (the cursor stays where the last pick put it).
    pub fn tick(&mut self, now: web_time::Instant) {
        if self.modes.jump.as_ref().is_some_and(|j| j.deadline.is_some_and(|d| now >= d)) {
            self.end_jump();
        }
        if self.panels.flash.as_ref().is_some_and(|f| now >= f.until) {
            self.panels.flash = None;
        }
        if self.playback.run.is_some() && !self.can_play() {
            self.playback.run = None;
        }
        if let Some(p) = self.playback.run
            && now >= p.next
        {
            self.advance_volume(if self.playback.fps < 0.0 { -1 } else { 1 });
            // one volume per tick however late it is: a slow frame doesn't bring a burst of catch-up steps
            let next = (p.next + self.play_interval()).max(now);
            self.playback.run = Some(Play { next });
        }
    }

    /// Show `text` in the footer for a moment (in the error colour when `error`).
    pub fn notify(&mut self, text: impl Into<String>, error: bool) {
        self.panels.flash = Some(Flash { text: text.into(), error, until: web_time::Instant::now() + FLASH_TIME });
    }

    /// How long until the footer message goes, if one is showing.
    pub fn flash_wait(&self, now: web_time::Instant) -> Option<std::time::Duration> {
        self.panels.flash.as_ref().map(|f| f.until.saturating_duration_since(now))
    }

    /// Attach terminal graphics (used by default once attached).
    pub fn set_gfx(&mut self, g: Option<Gfx>, note: Option<String>) {
        self.display.use_gfx = g.is_some();
        self.display.gfx = g;
        self.display.gfx_note = note;
    }

    /// The graphics renderer, if it is in use right now.
    pub fn graphics(&self) -> Option<&Gfx> {
        self.display.gfx.as_ref().filter(|_| self.display.use_gfx)
    }
}

/// How long the terminal size must stay unchanged before voxbox draws again after a resize.
pub const RESIZE_QUIET: std::time::Duration = std::time::Duration::from_millis(150);

/// Debounces terminal resizes.
///
/// While a window is being dragged the size changes many times a second, and a frame laid out for one size can
/// reach the terminal after it has already shrunk. An image that then runs past the bottom makes the terminal scroll,
/// which moves everything ratatui has drawn without ratatui knowing, and the damage would stay on screen. So voxbox
/// doesn't draw while resizes keep coming, and does one full (clear + redraw) frame once the size has been stable
/// for [`RESIZE_QUIET`].
#[derive(Debug, Default)]
pub struct Settle {
    deadline: Option<web_time::Instant>,
}

impl Settle {
    /// A resize happened at `now`.
    pub fn resized(&mut self, now: web_time::Instant) {
        self.deadline = Some(now + RESIZE_QUIET);
    }

    /// Still settling: don't draw yet.
    pub fn pending(&self) -> bool {
        self.deadline.is_some()
    }

    /// How long until the settled redraw is due (None: nothing pending).
    pub fn wait(&self, now: web_time::Instant) -> Option<std::time::Duration> {
        self.deadline.map(|d| d.saturating_duration_since(now))
    }

    /// True exactly once, when the quiet period has passed: time for a full redraw.
    pub fn settled(&mut self, now: web_time::Instant) -> bool {
        if self.deadline.is_some_and(|d| now >= d) {
            self.deadline = None;
            true
        } else {
            false
        }
    }
}

/// `p` made absolute (against the working directory) with `.` and `..` resolved by name, as a shell's `cd` does.
pub fn absolute(p: &Path) -> PathBuf {
    normalize(&std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf()))
}

fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(c);
                }
            }
            c => out.push(c),
        }
    }
    out
}
