//! Full-resolution slices: one `<canvas>` per image slot, laid over the cells the app drew it into.
//!
//! After each frame the canvas output (`Gfx::take_placed`) says which images are on screen and where. A slot's
//! canvas is sized to the image (device pixels, so it is sharp on HiDPI) and stretched over its cells in CSS pixels;
//! its pixels are copied only when the image changed (`Placed::version`). Slots not drawn in a frame are hidden. Images
//! stack in the order they were drawn: a picture in a dialog (the About box's mark) is over the slices under it.
//!
//! In a terminal, text drawn over an image's cells (a dialog) shows instead of the image there. Canvases sit above the
//! text grid, so the cells something was drawn over (`Placed::covered`) are cut out of the canvas (`clip-path`).

use std::collections::HashMap;

use image::RgbImage;
use ratzilla::ratatui::buffer::Buffer;
use ratzilla::ratatui::layout::Rect;
use voxbox_core::app::App;
use voxbox_core::render::gfx::{LOGO_SLOT, Placed};
use wasm_bindgen::{Clamped, JsCast, JsValue};
use web_sys::{CanvasRenderingContext2d, Document, HtmlCanvasElement, HtmlElement, ImageData};

struct Slot {
    canvas: HtmlCanvasElement,
    ctx: CanvasRenderingContext2d,
    version: u64,
    shown: bool,
}

pub struct Overlays {
    root: HtmlElement,
    doc: Document,
    slots: HashMap<usize, Slot>,
}

impl Overlays {
    pub fn new(doc: &Document) -> Result<Self, JsValue> {
        let root = doc.get_element_by_id("overlays").ok_or_else(|| JsValue::from_str("no #overlays"))?;
        Ok(Overlays { root: root.dyn_into()?, doc: doc.clone(), slots: HashMap::new() })
    }

    /// Show the images the last frame placed (`buf`: that frame), and hide the rest. `cell`: a cell's size in CSS pixels.
    pub fn update(&mut self, app: &App, buf: &Buffer, cell: (f32, f32)) {
        let placed = app.display.gfx.as_ref().map(|g| g.take_placed()).unwrap_or_default();
        // only what is in use now (the toggle `g` keeps the output but stops using it)
        let placed = if app.graphics().is_some() { placed } else { Vec::new() };
        let (cw, ch) = cell;
        let mut seen = Vec::with_capacity(placed.len());
        for (z, p) in placed.iter().enumerate() {
            seen.push(p.slot);
            if let Err(e) = self.show(p, z, &p.covered(buf), cw, ch) {
                web_sys::console::error_1(&e);
            }
        }
        for (i, s) in &mut self.slots {
            if s.shown && !seen.contains(i) {
                s.shown = false;
                let _ = s.canvas.style().set_property("display", "none");
            }
        }
    }

    /// Show one image; `z`: its place in drawing order (later ones on top, whichever canvas was made first).
    fn show(&mut self, p: &Placed, z: usize, covered: &[Rect], cw: f32, ch: f32) -> Result<(), JsValue> {
        if !self.slots.contains_key(&p.slot) {
            let canvas: HtmlCanvasElement = self.doc.create_element("canvas")?.dyn_into()?;
            self.root.append_child(&canvas)?;
            // the mark is pixel art: its blocks stay sharp however the page scales it
            if p.slot == LOGO_SLOT {
                canvas.style().set_property("image-rendering", "pixelated")?;
            }
            let ctx: CanvasRenderingContext2d =
                canvas.get_context("2d")?.ok_or_else(|| JsValue::from_str("no 2d context"))?.dyn_into()?;
            self.slots.insert(p.slot, Slot { canvas, ctx, version: 0, shown: false });
        }
        let s = self.slots.get_mut(&p.slot).expect("just made");
        let st = s.canvas.style();
        st.set_property("left", &format!("{}px", f32::from(p.rect.x) * cw))?;
        st.set_property("top", &format!("{}px", f32::from(p.rect.y) * ch))?;
        st.set_property("width", &format!("{}px", f32::from(p.rect.width) * cw))?;
        st.set_property("height", &format!("{}px", f32::from(p.rect.height) * ch))?;
        st.set_property("clip-path", &clip(covered, cw, ch))?;
        st.set_property("z-index", &z.to_string())?;
        if !s.shown {
            st.set_property("display", "block")?;
            s.shown = true;
        }
        if s.version != p.version {
            s.version = p.version;
            let img: &RgbImage = &p.image;
            let (w, h) = img.dimensions();
            if s.canvas.width() != w || s.canvas.height() != h {
                s.canvas.set_width(w);
                s.canvas.set_height(h);
            }
            let mut rgba = Vec::with_capacity(w as usize * h as usize * 4);
            for px in img.pixels() {
                rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
            let data = ImageData::new_with_u8_clamped_array_and_sh(Clamped(&rgba), w, h)?;
            s.ctx.put_image_data(&data, 0.0, 0.0)?;
        }
        Ok(())
    }
}

/// A `clip-path` leaving out the covered cells (rectangles relative to the canvas, in cells): the whole canvas, with
/// each covered rectangle a hole (even-odd: the holes don't overlap).
fn clip(covered: &[Rect], cw: f32, ch: f32) -> String {
    if covered.is_empty() {
        return "none".into();
    }
    // the outer rectangle reaches past the canvas, so holes at its edges are holes all the same
    let mut d = String::from("M-1,-1 H100000 V100000 H-1 Z");
    for r in covered {
        let (x0, y0) = (f32::from(r.x) * cw, f32::from(r.y) * ch);
        let (x1, y1) = (f32::from(r.right()) * cw, f32::from(r.bottom()) * ch);
        d.push_str(&format!(" M{x0},{y0} H{x1} V{y1} H{x0} Z"));
    }
    format!("path(evenodd, \"{d}\")")
}
