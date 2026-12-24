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
    pub ink: Ink,
    /// Behind the characters, sRGB.
    pub ground: [u8; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Style {
    /// By how much ink a character has.
    Shading,
    /// By where in its cell a character has its ink.
    Shape,
    /// Shading, with lines along the edges of the picture.
    Edges,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Font {
    /// Bundled or installed, by its family name.
    Named(String),
    File(PathBuf),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ink {
    /// The colours of the picture.
    Picture,
    One([u8; 3]),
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
            ink: Ink::Picture,
            ground: [12, 11, 10],
        }
    }
}
