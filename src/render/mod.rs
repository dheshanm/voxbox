//! Turning volumes into terminal pixels.

pub mod cmap;
pub mod fit;
pub mod gfx;
pub mod glyphs;
pub mod halfblock;
pub mod jump;
pub mod layer;
pub mod lightbox;
pub mod raster;
pub mod resample;
pub mod slice;
pub mod view;

pub use slice::Plane;
