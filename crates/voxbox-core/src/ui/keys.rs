//! Key hints the mouse can click: each key of a hint (`↑↓`, `n p o`, `Ctrl-O`, `Esc`) is drawn as before and also
//! recorded as a button that sends that key (`Hits::keys`), so a click does exactly what the keypress does.

use crate::input::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::Span;

/// A clickable spot and the key it sends.
pub type KeyHit = (Rect, KeyEvent);

/// A hint's key text split into the pieces it is drawn as, each with the key a click on it sends (None: spaces
/// and words that are not keys, like `drag`). The pieces put back together are the text itself.
///
/// `"↑↓"` → ↑ Up, ↓ Down; `"n p o"` → n, p, o; `"⇧←→"` → ⇧← and → (both with Shift); `"Ctrl-O"`, `"Space"`, `"Tab"`,
/// `"Esc"`, `"Enter"`, `"PgUp"`, `"F10"`, …
pub fn parse(text: &str) -> Vec<(String, Option<KeyEvent>)> {
    let mut out = Vec::new();
    for (i, word) in text.split(' ').enumerate() {
        if i > 0 {
            out.push((" ".to_string(), None));
        }
        if word.is_empty() {
            continue;
        }
        if let Some(k) = named(word) {
            out.push((word.to_string(), Some(k)));
            continue;
        }
        // single characters, and runs of arrows (`↑↓`, `⇧←→`): one button per arrow
        let (shift, rest) = match word.strip_prefix('⇧') {
            Some(r) if !r.is_empty() => (true, r),
            _ => (false, word),
        };
        let chars: Vec<char> = rest.chars().collect();
        let arrows = chars.iter().all(|c| arrow(*c).is_some());
        if arrows && (chars.len() > 1 || shift) {
            let mods = if shift { KeyModifiers::SHIFT } else { KeyModifiers::NONE };
            for (j, c) in chars.iter().enumerate() {
                let glyph = if j == 0 && shift { format!("⇧{c}") } else { c.to_string() };
                out.push((glyph, arrow(*c).map(|code| KeyEvent::new(code, mods))));
            }
        } else if let [c] = chars[..] {
            let code = arrow(c).unwrap_or(KeyCode::Char(c));
            out.push((word.to_string(), Some(KeyEvent::new(code, KeyModifiers::NONE))));
        } else {
            out.push((word.to_string(), None));
        }
    }
    out
}

fn arrow(c: char) -> Option<KeyCode> {
    Some(match c {
        '↑' => KeyCode::Up,
        '↓' => KeyCode::Down,
        '←' => KeyCode::Left,
        '→' => KeyCode::Right,
        _ => return None,
    })
}

/// Keys written as words.
fn named(word: &str) -> Option<KeyEvent> {
    let code = match word {
        "Tab" => KeyCode::Tab,
        "Esc" => KeyCode::Esc,
        "Enter" => KeyCode::Enter,
        "Backspace" => KeyCode::Backspace,
        "Space" => KeyCode::Char(' '),
        "PgUp" => KeyCode::PageUp,
        "PgDn" => KeyCode::PageDown,
        "Home" => KeyCode::Home,
        "End" => KeyCode::End,
        f if f.len() > 1 && f.starts_with('F') && f[1..].parse::<u8>().is_ok_and(|n| (1..=12).contains(&n)) => {
            KeyCode::F(f[1..].parse().unwrap_or_default())
        }
        _ => {
            let c = word.strip_prefix("Ctrl-")?;
            let mut cs = c.chars();
            let (Some(c), None) = (cs.next(), cs.next()) else { return None };
            return Some(KeyEvent::new(KeyCode::Char(c.to_ascii_lowercase()), KeyModifiers::CONTROL));
        }
    };
    Some(KeyEvent::new(code, KeyModifiers::NONE))
}

/// The hint's key when it has exactly one (its description is then clickable too).
pub fn single(text: &str) -> Option<KeyEvent> {
    let mut keys = parse(text).into_iter().filter_map(|(_, k)| k);
    match (keys.next(), keys.next()) {
        (Some(k), None) => Some(k),
        _ => None,
    }
}

/// Spans for a hint's key text at (`x`, `y`), recording a button for each key in it; `x` moves past the text.
pub fn keys(text: &str, style: Style, x: &mut u16, y: u16, hits: &mut Vec<KeyHit>) -> Vec<Span<'static>> {
    parse(text).into_iter().map(|(glyph, k)| label(glyph, style, k, x, y, hits)).collect()
}

/// One span at (`x`, `y`), a button for `key` if given; `x` moves past it.
pub fn label(
    text: String,
    style: Style,
    key: Option<KeyEvent>,
    x: &mut u16,
    y: u16,
    hits: &mut Vec<KeyHit>,
) -> Span<'static> {
    let span = Span::styled(text, style);
    let w = span.width() as u16;
    if let Some(k) = key
        && w > 0
    {
        hits.push((Rect::new(*x, y, w, 1), k));
    }
    *x = x.saturating_add(w);
    span
}
