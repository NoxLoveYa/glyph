//! The looks that come with Glyph, and one by chance.

use std::hash::{BuildHasher, Hasher, RandomState};

use engine::look::{Font, Ink, Look, Style};

use crate::store::Named;

/// The sets of characters to choose from; after them comes the user's own.
pub const SETS: [&str; 5] = [
    " !\"#$%&'()*+,-./0123456789:;<=>?@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\\]^_`abcdefghijklmnopqrstuvwxyz{|}~",
    " .:-=+*#%@",
    " .-+#",
    " 0123456789",
    " 01",
];

fn font(name: &str) -> Font {
    Font::Named(name.into())
}

pub fn built_in() -> Vec<Named> {
    let plain = || Look { columns: 0, ..Look::default() };
    let look = |name: &str, look| Named { id: 0, name: name.into(), look };
    vec![
        look("Full colour", plain()),
        look(
            "Dense photo",
            Look {
                columns: 240,
                style: Style::Shading,
                font: font("IBM Plex Mono"),
                line_height: 0.8,
                exposure: 0.6,
                ground: [0, 0, 0],
                ..plain()
            },
        ),
        look(
            "Amber terminal",
            Look { font: font("VT323"), contrast: 0.15, ink: Ink::One([255, 176, 32]), ground: [22, 12, 2], ..plain() },
        ),
        look(
            "Newspaper",
            Look {
                font: font("IBM Plex Mono"),
                contrast: 0.2,
                invert: true,
                ink: Ink::One([28, 26, 24]),
                ground: [243, 239, 229],
                ..plain()
            },
        ),
        look(
            "Pixel",
            Look {
                columns: 64,
                style: Style::Shading,
                font: font("Press Start 2P"),
                characters: SETS[1].into(),
                exposure: 0.5,
                contrast: 0.1,
                ground: [16, 14, 32],
                ..plain()
            },
        ),
        look(
            "Line art",
            Look {
                columns: 160,
                style: Style::Edges,
                characters: " |/-\\_".into(),
                exposure: 3.0,
                invert: true,
                ink: Ink::One([40, 38, 44]),
                ground: [250, 249, 246],
                ..plain()
            },
        ),
        look(
            "Blueprint",
            Look {
                style: Style::Edges,
                font: font("Space Mono"),
                characters: " .:|/-\\_+".into(),
                ink: Ink::One([214, 230, 255]),
                ground: [18, 62, 140],
                ..plain()
            },
        ),
        look(
            "Green digits",
            Look {
                style: Style::Shading,
                characters: SETS[4].into(),
                contrast: 0.25,
                ink: Ink::One([72, 240, 120]),
                ground: [2, 14, 6],
                ..plain()
            },
        ),
    ]
}

/// Parts that go together whatever is drawn. The last value says that the ground is light.
const COLOURS: [(Option<[u8; 3]>, [u8; 3], bool); 14] = [
    (None, [12, 11, 10], false),
    (None, [0, 0, 0], false),
    (None, [16, 14, 32], false),
    (None, [8, 24, 28], false),
    (Some([255, 176, 32]), [22, 12, 2], false),
    (Some([72, 240, 120]), [2, 14, 6], false),
    (Some([214, 230, 255]), [18, 62, 140], false),
    (Some([255, 158, 181]), [44, 14, 40], false),
    (Some([255, 221, 148]), [92, 26, 30], false),
    (Some([190, 240, 228]), [10, 60, 62], false),
    (Some([28, 26, 24]), [243, 239, 229], true),
    (Some([74, 44, 28]), [240, 224, 196], true),
    (Some([24, 48, 120]), [240, 240, 236], true),
    (Some([128, 24, 44]), [250, 232, 226], true),
];
const FONTS: [&str; 5] = ["JetBrains Mono", "IBM Plex Mono", "Space Mono", "VT323", "Press Start 2P"];

/// Another look than `now`, by chance.
pub fn surprise(now: &Look) -> Look {
    let below = |n: usize| (RandomState::new().build_hasher().finish() % n as u64) as usize;
    loop {
        let (ink, ground, light) = COLOURS[below(COLOURS.len())];
        let family = FONTS[below(FONTS.len())];
        let look = Look {
            columns: if family == "Press Start 2P" { 64 } else { 0 },
            style: [Style::Shape, Style::Shape, Style::Shading, Style::Edges][below(4)],
            font: font(family),
            characters: [SETS[0], SETS[0], SETS[1], SETS[2], SETS[3], SETS[4]][below(6)].into(),
            contrast: [0.0, 0.1, 0.2][below(3)],
            invert: light,
            ink: ink.map_or(Ink::Picture, Ink::One),
            ground,
            ..Look::default()
        };
        if (look.ground, &look.font) != (now.ground, &now.font) {
            return look;
        }
    }
}
