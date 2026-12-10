//! Keys with two meanings: the layers panel's keys against the viewer's (`action::PANEL_OVERLOADS`).

use voxbox_core::action::{Action, PANEL_OVERLOADS, from_layers_key};
use voxbox_core::input::{KeyCode, KeyEvent, KeyModifiers};

/// Whether `k` does one action in the viewer and another in the focused layers panel.
fn overloaded(k: KeyEvent) -> bool {
    matches!((Action::from_key(k), from_layers_key(k)), (Some(v), Some(p)) if v != p)
}

/// The printable keys that mean two things are exactly the ones `PANEL_OVERLOADS` lists: a new one fails here until
/// it is added there, deliberately.
#[test]
fn panel_overloads_are_the_listed_keys() {
    let found: Vec<char> =
        (' '..='~').filter(|&c| overloaded(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE))).collect();
    let mut listed = PANEL_OVERLOADS.to_vec();
    listed.sort_unstable();
    assert_eq!(found, listed, "keys with one meaning in the viewer and another in the layers panel");
}

/// Of the other keys, only ↑ ↓ (with or without Shift) change meaning in the panel: they move through its rows, as
/// they do in every list with the focus.
#[test]
fn only_the_vertical_arrows_change_meaning_besides() {
    let codes = [
        KeyCode::Up,
        KeyCode::Down,
        KeyCode::Left,
        KeyCode::Right,
        KeyCode::Enter,
        KeyCode::Tab,
        KeyCode::BackTab,
        KeyCode::Backspace,
        KeyCode::Delete,
        KeyCode::Home,
        KeyCode::End,
        KeyCode::PageUp,
        KeyCode::PageDown,
        KeyCode::Esc,
    ];
    let mut found = Vec::new();
    for code in codes {
        for mods in [KeyModifiers::NONE, KeyModifiers::SHIFT] {
            if overloaded(KeyEvent::new(code, mods)) {
                found.push((code, mods == KeyModifiers::SHIFT));
            }
        }
    }
    assert_eq!(
        found,
        [(KeyCode::Up, false), (KeyCode::Up, true), (KeyCode::Down, false), (KeyCode::Down, true)],
        "non-printable keys with two meanings"
    );
}
