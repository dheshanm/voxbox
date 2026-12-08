//! The page's keyboard, mouse and resize events, as the terminal app's events (`voxbox_core::input`).
//!
//! Keys are reported as crossterm reports them in a terminal: Shift is part of an uppercase letter (`Char('S')` with
//! `SHIFT`), Ctrl-letters are lowercase with `CONTROL`, Shift-Tab is `BackTab`. Keys held with Cmd (Meta) are left to
//! the browser. Mouse positions become cells of the grid; held buttons make drags, and the wheel scrolls a line per
//! notch (a touchpad's stream of small deltas is summed).

use std::cell::Cell;

use voxbox_core::input::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

/// Wheel movement (CSS pixels) per scroll step: about one notch of a mouse wheel, as a terminal reports it.
const WHEEL_STEP: f64 = 100.0;

thread_local! {
    /// The button held down, for drags.
    static HELD: Cell<Option<MouseButton>> = const { Cell::new(None) };
    /// The cell the mouse was last reported at (moves within a cell aren't reported again).
    static AT: Cell<Option<(u16, u16)>> = const { Cell::new(None) };
    /// Wheel movement not yet turned into steps.
    static WHEEL: Cell<f64> = const { Cell::new(0.0) };
}

fn listen_on<E: wasm_bindgen::convert::FromWasmAbi + 'static>(
    target: &web_sys::EventTarget,
    kind: &str,
    f: impl FnMut(E) + 'static,
) -> Result<(), JsValue> {
    let cb = Closure::<dyn FnMut(E)>::new(f);
    target.add_event_listener_with_callback(kind, cb.as_ref().unchecked_ref())?;
    cb.forget();
    Ok(())
}

pub fn listen() -> Result<(), JsValue> {
    let window = crate::window();
    let grid: web_sys::EventTarget =
        crate::document().get_element_by_id("grid").ok_or_else(|| JsValue::from_str("no #grid"))?.into();

    listen_on(&window, "keydown", |e: web_sys::KeyboardEvent| {
        if let Some(k) = key(&e) {
            e.prevent_default();
            crate::on_key(k);
        }
    })?;
    listen_on(&window, "resize", |_: web_sys::Event| crate::on_resize())?;
    // the page loses focus (as when the address bar is clicked): the address shows this view now, not in a moment
    listen_on(&window, "blur", |_: web_sys::Event| crate::on_blur())?;

    listen_on(&grid, "mousedown", |e: web_sys::MouseEvent| {
        let Some(b) = button(e.button()) else { return };
        e.prevent_default();
        HELD.set(Some(b));
        mouse(&e, MouseEventKind::Down(b));
    })?;
    // released anywhere (a drag can end outside the grid)
    listen_on(&window, "mouseup", |e: web_sys::MouseEvent| {
        let Some(b) = HELD.take() else { return };
        mouse(&e, MouseEventKind::Up(b));
    })?;
    listen_on(&window, "mousemove", |e: web_sys::MouseEvent| {
        let held = HELD.get();
        if held.is_none() && !over_grid(&e) {
            return;
        }
        let Some(at) = cell(&e) else { return };
        if AT.replace(Some(at)) == Some(at) {
            return;
        }
        mouse(&e, held.map_or(MouseEventKind::Moved, MouseEventKind::Drag));
    })?;
    listen_on(&grid, "wheel", |e: web_sys::WheelEvent| {
        e.prevent_default();
        // lines and pages as pixels
        let dy = match e.delta_mode() {
            0 => e.delta_y(),
            1 => e.delta_y() * 16.0,
            _ => e.delta_y() * 400.0,
        };
        let mut acc = WHEEL.get() + dy;
        // a notch of a mouse wheel is one step however small its delta
        if acc.abs() < WHEEL_STEP && e.delta_mode() != 0 {
            acc = WHEEL_STEP.copysign(acc);
        }
        while acc.abs() >= WHEEL_STEP {
            let kind = if acc < 0.0 { MouseEventKind::ScrollUp } else { MouseEventKind::ScrollDown };
            mouse(&e, kind);
            acc -= WHEEL_STEP.copysign(acc);
        }
        WHEEL.set(acc);
    })?;
    listen_on(&grid, "contextmenu", |e: web_sys::MouseEvent| e.prevent_default())?;
    Ok(())
}

fn button(b: i16) -> Option<MouseButton> {
    match b {
        0 => Some(MouseButton::Left),
        1 => Some(MouseButton::Middle),
        2 => Some(MouseButton::Right),
        _ => None,
    }
}

fn mods(e: &web_sys::MouseEvent) -> KeyModifiers {
    let mut m = KeyModifiers::NONE;
    if e.shift_key() {
        m |= KeyModifiers::SHIFT;
    }
    if e.ctrl_key() {
        m |= KeyModifiers::CONTROL;
    }
    if e.alt_key() {
        m |= KeyModifiers::ALT;
    }
    m
}

fn grid_rect() -> Option<web_sys::DomRect> {
    Some(crate::document().get_element_by_id("grid")?.get_bounding_client_rect())
}

fn over_grid(e: &web_sys::MouseEvent) -> bool {
    grid_rect().is_some_and(|r| {
        let (x, y) = (f64::from(e.client_x()), f64::from(e.client_y()));
        x >= r.left() && x < r.right() && y >= r.top() && y < r.bottom()
    })
}

/// The grid cell under the mouse (clamped to the grid, for drags that leave it).
fn cell(e: &web_sys::MouseEvent) -> Option<(u16, u16)> {
    let r = grid_rect()?;
    let (cw, ch) = crate::cell_css()?;
    let x = (f64::from(e.client_x()) - r.left()).max(0.0) / f64::from(cw.max(1.0));
    let y = (f64::from(e.client_y()) - r.top()).max(0.0) / f64::from(ch.max(1.0));
    let (cols, rows) = ((r.width() / f64::from(cw.max(1.0))) as u16, (r.height() / f64::from(ch.max(1.0))) as u16);
    Some(((x as u16).min(cols.saturating_sub(1)), (y as u16).min(rows.saturating_sub(1))))
}

fn mouse(e: &web_sys::MouseEvent, kind: MouseEventKind) {
    let Some((column, row)) = cell(e) else { return };
    AT.set(Some((column, row)));
    crate::on_mouse(MouseEvent { kind, column, row, modifiers: mods(e) });
}

/// A key as the app takes it; None for keys left to the browser (Cmd shortcuts, lone modifiers, dead keys).
fn key(e: &web_sys::KeyboardEvent) -> Option<KeyEvent> {
    if e.meta_key() || e.is_composing() {
        return None;
    }
    let name = e.key();
    let mut m = KeyModifiers::NONE;
    if e.ctrl_key() {
        m |= KeyModifiers::CONTROL;
    }
    if e.alt_key() {
        m |= KeyModifiers::ALT;
    }
    let mut chars = name.chars();
    let code = match (chars.next(), chars.next()) {
        (Some(c), None) => {
            // as a terminal reports them: Shift only shows on letters (`A`), Ctrl-letters are lowercase
            if c.is_uppercase() {
                m |= KeyModifiers::SHIFT;
            }
            let c = if e.ctrl_key() && c.is_ascii_alphabetic() { c.to_ascii_lowercase() } else { c };
            KeyCode::Char(c)
        }
        _ => {
            if e.shift_key() {
                m |= KeyModifiers::SHIFT;
            }
            match name.as_str() {
                "Enter" => KeyCode::Enter,
                "Escape" => KeyCode::Esc,
                "Backspace" => KeyCode::Backspace,
                "Delete" => KeyCode::Delete,
                "Insert" => KeyCode::Insert,
                "Tab" if e.shift_key() => KeyCode::BackTab,
                "Tab" => KeyCode::Tab,
                "Home" => KeyCode::Home,
                "End" => KeyCode::End,
                "PageUp" => KeyCode::PageUp,
                "PageDown" => KeyCode::PageDown,
                "ArrowLeft" => KeyCode::Left,
                "ArrowRight" => KeyCode::Right,
                "ArrowUp" => KeyCode::Up,
                "ArrowDown" => KeyCode::Down,
                f if f.starts_with('F') => KeyCode::F(f[1..].parse().ok()?),
                _ => return None,
            }
        }
    };
    Some(KeyEvent::new(code, m))
}
