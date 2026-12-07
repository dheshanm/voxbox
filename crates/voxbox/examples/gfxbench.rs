//! Time a full redraw with images (3 panes re-encoded, as when the crosshair moves) per protocol and cell size.
//!   FILE=img.nii.gz cargo run --release --example gfxbench
#![allow(deprecated)]
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::Instant;

use ratatui::{Terminal, backend::TestBackend};
use ratatui_image::FontSize;
use ratatui_image::picker::{Picker, ProtocolType};
use voxbox::term;
use voxbox_core::input::{KeyCode, KeyEvent, KeyModifiers};
use voxbox_core::{app::App, render::cmap::ColorMode, vol::Volume};

fn main() {
    let file = std::env::var("FILE").expect("FILE=");
    for (cols, rows, font) in [(160u16, 48u16, (8u16, 16u16)), (240, 60, (16, 32))] {
        for p in [ProtocolType::Iterm2, ProtocolType::Kitty, ProtocolType::Sixel] {
            let mut picker = Picker::from_fontsize(FontSize::new(font.0, font.1));
            picker.set_protocol_type(p);
            let mut app = App::new(file.clone(), ColorMode::TrueColor, 2.0);
            app.set_volume(Box::new(Volume::open(std::path::Path::new(&file), &Arc::new(AtomicU64::new(0))).unwrap()));
            app.set_gfx(Some(term::gfx(picker)), None);
            let mut term = Terminal::new(TestBackend::new(cols, rows)).unwrap();
            term.draw(|f| voxbox_core::ui::draw(f, &app)).unwrap();
            let n = 10;
            let mut time = |app: &mut App, key: KeyEvent| {
                let t0 = Instant::now();
                for _ in 0..n {
                    app.handle_key(key);
                    term.draw(|f| voxbox_core::ui::draw(f, app)).unwrap();
                }
                t0.elapsed().as_secs_f64() * 1000.0 / n as f64
            };
            let step = time(&mut app, KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
            // zoom view ×4: panning re-encodes the full-pane big view and the overview
            for k in ['z', '+', '+', '+', '+', '+', '+'] {
                app.handle_key(KeyEvent::new(KeyCode::Char(k), KeyModifiers::NONE));
            }
            let pan = time(&mut app, KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
            println!(
                "{cols}x{rows} cells @ {}x{} px  {:<7} step {step:6.1} ms   zoom-pan {pan:6.1} ms",
                font.0,
                font.1,
                format!("{p:?}")
            );
        }
    }
}
