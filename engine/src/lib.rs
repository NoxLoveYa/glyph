//! Turns pictures into characters: reading, fonts, drawing, saving. No window. `docs/DESIGN.md` has the contract.

mod error;
pub mod font;
pub mod grid;
pub mod look;
pub mod media;
pub mod palettes;
pub mod render;

pub use error::Error;

/// Pixels in sRGB with straight alpha, row by row without padding.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}
