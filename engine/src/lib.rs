//! Turns pictures into characters: reading, fonts, drawing, saving. No window. `docs/DESIGN.md` has the contract.

pub mod font;
pub mod grid;
pub mod look;
pub mod media;
pub mod render;

/// Pixels in sRGB with straight alpha, row by row without padding.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}
