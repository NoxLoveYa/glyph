//! The looks that come with Glyph, and one by chance.

use std::hash::{BuildHasher, Hasher, RandomState};

use engine::{
    look::{Font, Ink, Look, Style},
    palettes::PALETTES,
};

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
    let palette = |name: &str| {
        let palette = PALETTES.iter().find(|palette| palette.name == name).expect("one of the palettes");
        Look { ink: palette.ink(), ground: palette.ground, invert: palette.light, ..plain() }
    };
    vec![
        look("Full colour", plain()),
        look(
            "Night lights",
            Look { line_height: 0.8, exposure: 0.5, contrast: 0.25, ground: [6, 6, 16], glow: 0.8, ..plain() },
        ),
        look("Sunset dots", Look { columns: 130, style: Style::Dots, contrast: 0.1, ..palette("Sunset") }),
        look(
            "Videotape",
            Look {
                columns: 180,
                style: Style::Shading,
                font: font("IBM Plex Mono"),
                line_height: 0.7,
                exposure: 1.0,
                contrast: 0.1,
                ground: [22, 20, 32],
                glow: 0.2,
                scanlines: 0.3,
                grain: 0.45,
                shift: 0.8,
                ..plain()
            },
        ),
        look(
            "Night vision",
            Look {
                columns: 130,
                style: Style::Dots,
                exposure: 0.3,
                contrast: 0.1,
                ink: Ink::Scale(vec![[20, 120, 50], [190, 255, 170]]),
                ground: [2, 14, 6],
                glow: 0.5,
                scanlines: 0.5,
                grain: 0.6,
                ..plain()
            },
        ),
        look("Neon blocks", Look { columns: 110, style: Style::Blocks, exposure: 0.3, ..palette("Neon") }),
        look(
            "Old film",
            Look {
                columns: 200,
                style: Style::Shading,
                line_height: 0.7,
                exposure: 0.9,
                contrast: 0.15,
                ink: Ink::Scale(vec![[110, 103, 92], [250, 243, 226]]),
                ground: [20, 18, 16],
                glow: 0.2,
                grain: 0.8,
                ..plain()
            },
        ),
        look(
            "Amber terminal",
            Look {
                style: Style::Shading,
                font: font("VT323"),
                line_height: 0.8,
                contrast: 0.25,
                ink: Ink::Scale(vec![[160, 74, 4], [255, 190, 66]]),
                ground: [18, 9, 1],
                glow: 0.6,
                scanlines: 0.7,
                ..plain()
            },
        ),
        look(
            "Colour dots",
            Look { columns: 130, style: Style::Dots, exposure: 0.4, contrast: 0.15, ground: [0, 0, 0], ..plain() },
        ),
        look(
            "Handheld",
            Look { columns: 120, style: Style::Blocks, exposure: 0.5, dithering: 1.0, ..palette("Green handheld") },
        ),
        look("Two colours", Look { columns: 130, style: Style::Blocks, exposure: 0.8, ..palette("Two-colour print") }),
        look(
            "White dots",
            Look { columns: 130, style: Style::Dots, contrast: 0.1, ink: Ink::One([246, 243, 238]), ..plain() },
        ),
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
            "Newspaper",
            Look {
                columns: 180,
                style: Style::Shading,
                font: font("Press Start 2P"),
                line_height: 0.9,
                exposure: 0.4,
                contrast: 0.1,
                invert: true,
                ink: Ink::One([10, 9, 8]),
                ground: [243, 239, 229],
                ..plain()
            },
        ),
        look(
            "Pixel",
            Look {
                columns: 80,
                style: Style::Shading,
                font: font("Press Start 2P"),
                characters: SETS[1].into(),
                exposure: 0.7,
                // So few characters are clean areas; blended they are specks.
                dithering: 0.0,
                ground: [16, 14, 32],
                ..plain()
            },
        ),
        look(
            "Pink neon",
            Look {
                line_height: 0.8,
                exposure: 0.3,
                contrast: 0.25,
                ink: Ink::Scale(vec![[150, 24, 120], [255, 138, 205]]),
                ground: [20, 5, 30],
                glow: 0.7,
                ..plain()
            },
        ),
        look(
            "Blueprint",
            Look {
                columns: 200,
                style: Style::Edges,
                font: font("Space Mono"),
                characters: " .:|/-\\_+=#".into(),
                line_height: 0.7,
                exposure: 0.3,
                dithering: 0.0,
                ink: Ink::One([224, 236, 255]),
                ground: [18, 62, 140],
                ..plain()
            },
        ),
        look(
            "Green digits",
            Look {
                style: Style::Shading,
                characters: " .:0123456789".into(),
                line_height: 0.8,
                exposure: 0.4,
                dithering: 0.4,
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
/// Glow, scanlines, grain and shift that go together. The first two do little on a light ground.
const EFFECTS: [[f32; 4]; 7] = [
    [0.6, 0.0, 0.0, 0.0],
    [0.5, 0.6, 0.0, 0.0],
    [0.0, 0.6, 0.0, 0.0],
    [0.3, 0.0, 0.6, 0.0],
    [0.0, 0.0, 0.6, 0.0],
    [0.0, 0.0, 0.0, 0.4],
    [0.0, 0.0, 0.5, 0.3],
];
const FONTS: [&str; 5] = ["JetBrains Mono", "IBM Plex Mono", "Space Mono", "VT323", "Press Start 2P"];

/// Another look than `now`, by chance.
pub fn surprise(now: &Look) -> Look {
    let below = |n: usize| (RandomState::new().build_hasher().finish() % n as u64) as usize;
    loop {
        let style = [
            Style::Shape,
            Style::Shape,
            Style::Shading,
            Style::Edges,
            Style::Dots,
            Style::Dots,
            Style::Blocks,
            Style::Blocks,
        ][below(8)];
        let palette = &PALETTES[below(PALETTES.len())];
        // A few colours that don't mix need the full areas of blocks.
        let (ink, ground, light) = if below(2) == 0 && (palette.mixed || style == Style::Blocks) {
            (palette.ink(), palette.ground, palette.light)
        } else {
            let (ink, ground, light) = COLOURS[below(COLOURS.len())];
            (ink.map_or(Ink::Picture, Ink::One), ground, light)
        };
        let family = FONTS[below(FONTS.len())];
        let [glow, scanlines, grain, shift] = match (below(3), light) {
            (0, false) => EFFECTS[below(7)],
            (0, true) => EFFECTS[4 + below(3)],
            _ => [0.0; 4],
        };
        let look = Look {
            columns: match style {
                Style::Dots | Style::Blocks => [90, 110, 130][below(3)],
                _ if family == "Press Start 2P" => 64,
                _ => 0,
            },
            style,
            font: font(family),
            characters: [SETS[0], SETS[0], SETS[1], SETS[2], SETS[3], SETS[4]][below(6)].into(),
            contrast: [0.0, 0.1, 0.2][below(3)],
            // The dark colours of a palette are too dim for thin letters.
            exposure: if style.uses_font() && matches!(ink, Ink::Scale(_)) { 0.6 } else { 0.0 },
            invert: light,
            ink,
            ground,
            glow,
            scanlines,
            grain,
            shift,
            ..Look::default()
        };
        // A font alone is no other look where dots and blocks are drawn without one.
        if look.ground != now.ground || (style.uses_font() && look.font != now.font) {
            return look;
        }
    }
}
