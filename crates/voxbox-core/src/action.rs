//! The viewer's global actions, shared by the keys and the menubar: a key and a menu item that do the same thing are
//! the same `Action`, carried out by `App::act`. The menus are a table of them (`MENUS`), each shown with its key so
//! that a click teaches the shortcut.

use crate::input::{KeyCode, KeyEvent};

/// Something the viewer can do from anywhere (not tied to a panel's focus).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    // File
    Open,
    AddLayer,
    NextFile,
    PrevFile,
    Snapshot,
    CopyLink,
    Quit,
    // View
    Zoom,
    Lightbox,
    ZoomIn,
    ZoomOut,
    ZoomFit,
    Centre,
    Crosshair,
    PlaneColors,
    HidePane,
    ShowAll,
    TimeSeries,
    LayerStrip,
    Graphics,
    Smooth,
    Radiological,
    // Display
    NextCmap,
    PrevCmap,
    MoreContrast,
    LessContrast,
    Brighter,
    Darker,
    WindowBox,
    ResetWindow,
    // Navigate
    GoTo,
    Jump,
    FocusAxial,
    FocusCoronal,
    FocusSagittal,
    NextSlice,
    PrevSlice,
    NextVolume,
    PrevVolume,
    Play,
    Forward,
    Backward,
    // Layer: the selected row of the layers panel (the base, or a layer over it). Their keys are the panel's
    // (`from_layers_key`); the menu does them from anywhere
    ToggleSelected,
    ToggleLayers,
    LayerSelectPrev,
    LayerSelectNext,
    OpacityUp,
    OpacityDown,
    LayerOutline,
    LayerLut,
    LayerFollow,
    LayerRaise,
    LayerLower,
    LayerPromote,
    LayerRemove,
    // Panels
    HeaderInfo,
    Sidecar,
    LayersPanel,
    // Help
    Keys,
    About,
    /// Open the menus (`M`; not a row of its own: the menus are open by then).
    Menus,
}

impl Action {
    /// The key that does it, as the menus show it (empty: no key). A key of the layers panel is shown with the way
    /// there, `L` then the key (`L e`), as the window box is `L Tab`.
    pub fn key(self) -> &'static str {
        use Action::*;
        match self {
            Open => "o",
            AddLayer => "a",
            NextFile => "n",
            PrevFile => "p",
            Snapshot => "S",
            CopyLink => "Y",
            Quit => "q",
            Zoom => "z",
            Lightbox => "m",
            ZoomIn => "+",
            ZoomOut => "-",
            ZoomFit => "0",
            Centre => "f",
            Crosshair => "#",
            PlaneColors => "P",
            HidePane => "x",
            ShowAll => "X",
            TimeSeries => "t",
            LayerStrip => "u",
            Graphics => "g",
            Smooth => "s",
            Radiological => "R",
            NextCmap => "c",
            PrevCmap => "C",
            MoreContrast => "w",
            LessContrast => "W",
            Brighter => "b",
            Darker => "B",
            WindowBox => "L Tab",
            ResetWindow => "r",
            GoTo => ":",
            Jump => "'",
            FocusAxial => "1",
            FocusCoronal => "2",
            FocusSagittal => "3",
            NextSlice => "↑",
            PrevSlice => "↓",
            NextVolume => "→",
            PrevVolume => "←",
            Play => "Space",
            Forward => ">",
            Backward => "<",
            HeaderInfo => "i",
            Sidecar => "J",
            LayersPanel => "L",
            ToggleSelected => "v",
            ToggleLayers => "V",
            LayerSelectPrev => "L ↑",
            LayerSelectNext => "L ↓",
            OpacityUp => "L +",
            OpacityDown => "L -",
            LayerOutline => "L e",
            LayerLut => "L T",
            LayerFollow => "L f",
            // rows are listed bottom of the stack first: ⇧↓ moves a row down the list, up the stack
            LayerRaise => "L ⇧↓",
            LayerLower => "L ⇧↑",
            LayerPromote => "L m",
            LayerRemove => "L d",
            Keys => "?",
            About => "",
            Menus => "M",
        }
    }

    /// The action a key does in the viewer (outside panels and prompts), whatever modifiers are held, as the keys
    /// have always behaved. Esc, Tab, PgUp/PgDn, Home/End, `[ ]` and `h j k l` are not actions: `App::handle_key`
    /// keeps them.
    pub fn from_key(k: KeyEvent) -> Option<Action> {
        use Action::*;
        Some(match k.code {
            KeyCode::Char(c) => match c {
                'q' => Quit,
                '?' => Keys,
                'M' => Menus,
                'o' => Open,
                'a' => AddLayer,
                ':' => GoTo,
                '\'' => Jump,
                'n' => NextFile,
                'p' => PrevFile,
                '1' => FocusAxial,
                '2' => FocusCoronal,
                '3' => FocusSagittal,
                'x' => HidePane,
                'X' => ShowAll,
                'z' => Zoom,
                'm' => Lightbox,
                '+' | '=' => ZoomIn,
                '-' => ZoomOut,
                '0' => ZoomFit,
                'f' => Centre,
                '#' => Crosshair,
                'P' => PlaneColors,
                'g' => Graphics,
                's' => Smooth,
                'S' => Snapshot,
                'Y' => CopyLink,
                'i' => HeaderInfo,
                'J' => Sidecar,
                'L' => LayersPanel,
                'v' => ToggleSelected,
                'V' => ToggleLayers,
                'c' => NextCmap,
                'C' => PrevCmap,
                'w' => MoreContrast,
                'W' => LessContrast,
                'b' => Brighter,
                'B' => Darker,
                'r' => ResetWindow,
                'R' => Radiological,
                't' => TimeSeries,
                'u' => LayerStrip,
                ' ' => Play,
                '>' => Forward,
                '<' => Backward,
                _ => return None,
            },
            KeyCode::Enter => Zoom,
            KeyCode::Up => NextSlice,
            KeyCode::Down => PrevSlice,
            KeyCode::Right => NextVolume,
            KeyCode::Left => PrevVolume,
            _ => return None,
        })
    }
}

/// The printable keys that do one thing in the viewer and another in the focused layers panel: `Space` plays / shows
/// the selected image, `+ = -` zoom / change its opacity, `f` centres / makes a 4D layer follow, `m` opens the
/// lightbox / makes the layer the base. Each panel action says in the footer what it did, and the footer's hints
/// change with the focus. A test keeps this list equal to what `from_key` and `from_layers_key` do, so a new key
/// with two meanings is a decision written down here, not an accident: prefer a key the viewer doesn't use.
pub const PANEL_OVERLOADS: &[char] = &[' ', '+', '-', '=', 'f', 'm'];

/// The action a key does in the focused layers panel (`App::layers_key`), on the selected row; None for keys the
/// panel leaves to the viewer (`Home` / `End` it keeps itself). Some of these keys mean something else outside the
/// panel (`f`, `m`, `+ -`, `Space`).
pub fn from_layers_key(k: KeyEvent) -> Option<Action> {
    use Action::*;
    let shift = k.modifiers.contains(crate::input::KeyModifiers::SHIFT);
    Some(match k.code {
        KeyCode::Up if shift => LayerLower,
        KeyCode::Down if shift => LayerRaise,
        KeyCode::Up => LayerSelectPrev,
        KeyCode::Down => LayerSelectNext,
        KeyCode::Delete => LayerRemove,
        KeyCode::Char(c) => match c {
            ' ' => ToggleSelected,
            '+' | '=' => OpacityUp,
            '-' => OpacityDown,
            'e' => LayerOutline,
            'T' => LayerLut,
            'f' => LayerFollow,
            'm' => LayerPromote,
            'd' => LayerRemove,
            'a' => AddLayer,
            _ => return None,
        },
        _ => return None,
    })
}

/// A row of a menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Act(&'static str, Action),
    Sep,
}

impl Item {
    pub fn action(self) -> Option<Action> {
        match self {
            Item::Act(_, a) => Some(a),
            Item::Sep => None,
        }
    }
}

use Action as A;
use Item::{Act, Sep};

/// The menubar: each menu's title and rows, left to right.
pub const MENUS: &[(&str, &[Item])] = &[
    (
        "File",
        &[
            Act("Open…", A::Open),
            Act("Add layer…", A::AddLayer),
            Sep,
            Act("Next file", A::NextFile),
            Act("Previous file", A::PrevFile),
            Sep,
            Act("Save slice as PNG", A::Snapshot),
            Act("Copy link to this view", A::CopyLink),
            Sep,
            Act("Quit", A::Quit),
        ],
    ),
    (
        "View",
        &[
            Act("Zoom active pane", A::Zoom),
            Act("Lightbox (many slices)", A::Lightbox),
            Act("Zoom in", A::ZoomIn),
            Act("Zoom out", A::ZoomOut),
            Act("Fit to view", A::ZoomFit),
            Act("Centre on cursor", A::Centre),
            Sep,
            Act("Crosshair", A::Crosshair),
            Act("Plane colours", A::PlaneColors),
            Act("Hide active pane", A::HidePane),
            Act("Show all panes", A::ShowAll),
            Act("Time series", A::TimeSeries),
            Act("Layer thumbnails", A::LayerStrip),
            Sep,
            Act("Terminal graphics", A::Graphics),
            Act("Smooth (bilinear)", A::Smooth),
            Act("Radiological", A::Radiological),
        ],
    ),
    (
        "Display",
        &[
            Act("Next colormap", A::NextCmap),
            Act("Previous colormap", A::PrevCmap),
            Sep,
            Act("More contrast", A::MoreContrast),
            Act("Less contrast", A::LessContrast),
            Act("Brighter", A::Brighter),
            Act("Darker", A::Darker),
            Sep,
            Act("Window / level…", A::WindowBox),
            Act("Reset window", A::ResetWindow),
        ],
    ),
    (
        "Layer",
        &[
            Act("Add layer…", A::AddLayer),
            Act("Select previous layer", A::LayerSelectPrev),
            Act("Select next layer", A::LayerSelectNext),
            Sep,
            Act("Show selected image", A::ToggleSelected),
            Act("Show layers", A::ToggleLayers),
            Act("More opacity", A::OpacityUp),
            Act("Less opacity", A::OpacityDown),
            Act("Outline (label maps)", A::LayerOutline),
            Act("Lookup table…", A::LayerLut),
            Act("Follow the base's volume", A::LayerFollow),
            Sep,
            Act("Move up the stack", A::LayerRaise),
            Act("Move down the stack", A::LayerLower),
            Act("Make it the base", A::LayerPromote),
            Act("Remove layer", A::LayerRemove),
            Sep,
            Act("Window / level…", A::WindowBox),
        ],
    ),
    (
        "Navigate",
        &[
            Act("Go to coordinate…", A::GoTo),
            Act("Jump to a point", A::Jump),
            Sep,
            Act("Focus axial", A::FocusAxial),
            Act("Focus coronal", A::FocusCoronal),
            Act("Focus sagittal", A::FocusSagittal),
            Sep,
            Act("Next slice", A::NextSlice),
            Act("Previous slice", A::PrevSlice),
            Act("Next volume", A::NextVolume),
            Act("Previous volume", A::PrevVolume),
            Act("Play volumes", A::Play),
            Act("Faster / forward", A::Forward),
            Act("Slower / backward", A::Backward),
        ],
    ),
    ("Panels", &[Act("Header info", A::HeaderInfo), Act("Sidecar JSON", A::Sidecar), Act("Layers", A::LayersPanel)]),
    ("Help", &[Act("Keyboard shortcuts", A::Keys), Act("About voxbox", A::About)]),
];

/// The open menu: which one, and the highlighted row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuOpen {
    pub top: usize,
    pub item: usize,
}
