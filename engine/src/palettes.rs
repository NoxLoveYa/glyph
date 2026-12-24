//! Lists of colours to choose from. A look keeps the colours themselves, so these may change.

use crate::look::Ink;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub name: &'static str,
    /// At most `MOST_COLOURS`; from dark to light if they are mixed.
    pub colours: &'static [[u8; 3]],
    /// For `Ink::Scale`; the others are for `Ink::Nearest`.
    pub mixed: bool,
    /// The colour behind the characters that goes with them.
    pub ground: [u8; 3],
    /// The ground is light, so it wants `Look::invert`.
    pub light: bool,
}

impl Palette {
    pub fn ink(&self) -> Ink {
        let colours = self.colours.to_vec();
        if self.mixed { Ink::Scale(colours) } else { Ink::Nearest(colours) }
    }
}

const fn scale(name: &'static str, colours: &'static [[u8; 3]], ground: [u8; 3]) -> Palette {
    Palette { name, colours, mixed: true, ground, light: false }
}

const fn nearest(name: &'static str, colours: &'static [[u8; 3]], ground: [u8; 3]) -> Palette {
    Palette { name, colours, mixed: false, ground, light: false }
}

pub const PALETTES: [Palette; 10] = [
    scale("Sunset", &[[74, 32, 110], [168, 44, 112], [232, 84, 84], [252, 154, 80], [255, 226, 158]], [20, 10, 34]),
    scale("Ice", &[[28, 62, 122], [48, 122, 184], [108, 190, 224], [190, 232, 244], [255, 255, 255]], [6, 14, 30]),
    scale("Heat", &[[96, 8, 8], [186, 24, 10], [244, 92, 14], [255, 184, 44], [255, 248, 210]], [12, 3, 2]),
    scale("Forest", &[[34, 66, 44], [66, 112, 58], [134, 164, 74], [208, 200, 112], [248, 240, 204]], [10, 20, 13]),
    scale("Neon", &[[72, 28, 168], [150, 44, 226], [240, 60, 180], [120, 190, 250], [150, 255, 236]], [10, 6, 24]),
    nearest("Green handheld", &[[22, 60, 36], [50, 110, 58], [124, 172, 62], [204, 224, 112]], [13, 38, 24]),
    // With a grey and a skin tone: the pure eight of old machines would make those of red and cyan specks.
    nearest(
        "Home computer, 8 colours",
        &[
            [0, 0, 0],
            [44, 58, 120],
            [150, 60, 52],
            [108, 106, 116],
            [92, 140, 78],
            [122, 178, 204],
            [226, 160, 104],
            [246, 238, 214],
        ],
        [0, 0, 0],
    ),
    nearest(
        "Home computer, 16 colours",
        &[
            [0, 0, 0],
            [70, 70, 70],
            [112, 112, 112],
            [160, 160, 160],
            [255, 255, 255],
            [134, 62, 50],
            [190, 118, 104],
            [92, 66, 20],
            [148, 98, 44],
            [212, 220, 120],
            [82, 156, 70],
            [158, 226, 142],
            [114, 192, 200],
            [58, 48, 150],
            [118, 108, 212],
            [146, 72, 156],
        ],
        [16, 14, 32],
    ),
    nearest("CGA", &[[0, 0, 0], [85, 255, 255], [255, 85, 255], [255, 255, 255]], [0, 0, 0]),
    Palette {
        name: "Two-colour print",
        colours: &[[28, 62, 142], [240, 84, 70]],
        mixed: false,
        ground: [244, 236, 220],
        light: true,
    },
];
