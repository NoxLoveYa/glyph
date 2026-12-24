//! Everything a person can change about how the picture looks.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    /// Characters across; the rows follow from the picture and the font.
    pub columns: u32,
    pub style: Style,
    pub font: Font,
    /// The characters to draw with, in any order and with doubles: the atlas sorts them.
    pub characters: String,
    /// Height of a line, as a part of the font's own.
    pub line_height: f32,
    /// Stops: 0 leaves the picture as it is.
    pub exposure: f32,
    /// -1 to 1, 0 leaves the picture as it is.
    pub contrast: f32,
    /// 1 leaves the picture as it is; above it the middle gets lighter.
    pub gamma: f32,
    /// Dark parts get the full characters.
    pub invert: bool,
    /// 0 to 1: how much neighbouring cells differ to blend one character, dot or colour into the next. At 0 each has
    /// the nearest, which makes steps.
    pub dithering: f32,
    pub ink: Ink,
    /// Behind the characters, sRGB.
    pub ground: [u8; 3],
    // The effects, laid over the finished drawing: 0 to 1, and 0 leaves it as it is.
    /// Bright characters shed light around them.
    pub glow: f32,
    /// Fine level lines, as on a tube screen.
    pub scanlines: f32,
    pub grain: f32,
    /// Red and blue drawn apart, the more the nearer to the edges.
    pub shift: f32,
}

impl Look {
    pub fn has_effects(&self) -> bool {
        [self.glow, self.scanlines, self.grain, self.shift].iter().any(|effect| *effect > 0.0)
    }

    pub fn without_effects(&self) -> Self {
        Self { glow: 0.0, scanlines: 0.0, grain: 0.0, shift: 0.0, ..self.clone() }
    }
}

/// The most colours of a palette; those after them are left out.
pub const MOST_COLOURS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Style {
    /// By how much ink a character has.
    Shading,
    /// By where in its cell a character has its ink.
    Shape,
    /// Shading, with lines along the edges of the picture.
    Edges,
    /// Braille: 2 x 4 dots a cell, each on or off.
    Dots,
    /// Quarters of a cell, each on or off, and three greys for where the picture is flat.
    Blocks,
}

impl Style {
    /// Whether `font`, `line_height` and `characters` change anything. Dots and blocks are drawn without a font.
    pub fn uses_font(self) -> bool {
        !matches!(self, Self::Dots | Self::Blocks)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Font {
    /// Bundled or installed, by its family name.
    Named(String),
    File(PathBuf),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ink {
    /// The colours of the picture.
    Picture,
    One([u8; 3]),
    /// From dark to light: how bright the picture is picks the place, with everything between two colours. As `Picture`
    /// without any colours.
    Scale(Vec<[u8; 3]>),
    /// Only these: each cell has the one nearest to the picture's. As `Picture` without any colours.
    Nearest(Vec<[u8; 3]>),
}

impl Default for Look {
    fn default() -> Self {
        Self {
            columns: 160,
            style: Style::Shape,
            font: Font::Named("JetBrains Mono".into()),
            characters: (' '..='~').collect(),
            line_height: 1.0,
            exposure: 0.0,
            contrast: 0.0,
            gamma: 1.0,
            invert: false,
            dithering: 0.8,
            ink: Ink::Picture,
            ground: [12, 11, 10],
            glow: 0.0,
            scanlines: 0.0,
            grain: 0.0,
            shift: 0.0,
        }
    }
}
