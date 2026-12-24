//! The cells of the styles that have no font: most fonts lack these characters, or draw them with gaps.

use super::{Atlas, area};
use crate::Error;

/// As in most terminals, so that the pasted text has the proportions of the picture. It makes the dots' grid square.
pub(super) const ASPECT: f32 = 2.0;

/// The dots of a braille character by their bits: column and row.
const DOTS: [(u32, u32); 8] = [(0, 0), (0, 1), (0, 2), (1, 0), (1, 1), (1, 2), (0, 3), (1, 3)];
/// Of the distance between two dots.
const RADIUS: f32 = 0.42;
/// By bits: upper left, upper right, lower left, lower right. The greys come after them, a quarter of the ink each.
const BLOCKS: &str = " ▘▝▀▖▌▞▛▗▚▐▜▄▙▟█░▒▓";

/// All of braille, in the order of Unicode. The empty one is no space, which may be narrower where the text is pasted.
pub(super) fn dots(cell: (u32, u32)) -> Result<Atlas, Error> {
    let covers = |part: usize, x: f32, y: f32| {
        // In dots, from the middle of this one.
        let (column, row) = DOTS[part];
        let (x, y) = (x * 2.0 - column as f32 - 0.5, y * 4.0 - row as f32 - 0.5);
        x * x + y * y < RADIUS * RADIUS
    };
    atlas(cell, ('\u{2800}'..='\u{28ff}').collect(), DOTS.len(), (64 / cell.0).clamp(4, 8), covers)
}

pub(super) fn blocks(cell: (u32, u32)) -> Result<Atlas, Error> {
    let area = area(cell, BLOCKS.chars().count())?;
    let mut blocks = Atlas { cell, characters: Vec::new(), ink: Vec::new(), shape: Vec::new(), pixels: Vec::new() };
    for (place, character) in BLOCKS.chars().enumerate() {
        // Even greys and no pattern of dots, which would shimmer in small cells.
        let part = |part: usize| if place < 16 { f32::from(place >> part & 1 == 1) } else { (place - 15) as f32 / 4.0 };
        let parts = [part(0), part(1), part(2), part(3)];
        // A pixel belongs to one quarter, so there is no soft line between two that are lit.
        blocks.pixels.extend((0..area as u32).map(|i| {
            let (right, low) = (i % cell.0 * 2 >= cell.0, i / cell.0 * 2 >= cell.1);
            (parts[usize::from(right) + 2 * usize::from(low)] * 255.0).round() as u8
        }));
        blocks.characters.push(character);
        blocks.ink.push(parts.iter().sum::<f32>() / 4.0);
        blocks.shape.push([parts[0], parts[1], parts[2], parts[3], 0.0, 0.0]);
    }
    Ok(blocks)
}

/// Characters made of `parts`, lit by the bits of their place. `covers` says whether a part has a point of a cell of
/// 1 x 1, and is asked at `samples` x `samples` points of each pixel.
fn atlas(
    cell: (u32, u32),
    characters: Vec<char>,
    parts: usize,
    samples: u32,
    covers: impl Fn(usize, f32, f32) -> bool,
) -> Result<Atlas, Error> {
    let area = area(cell, characters.len())?;
    let at = |pixel: u32, sample: u32, size: u32| (pixel as f32 + (sample as f32 + 0.5) / samples as f32) / size as f32;
    let cover = |part, i: u32| {
        let points = (0..samples * samples)
            .map(|k| (at(i % cell.0, k % samples, cell.0), at(i / cell.0, k / samples, cell.1)))
            .filter(|&(x, y)| covers(part, x, y));
        (points.count() as u32 * 255 / (samples * samples)) as u8
    };
    let masks: Vec<Vec<u8>> = (0..parts).map(|part| (0..area as u32).map(|i| cover(part, i)).collect()).collect();
    let lit = |place: usize| (0..parts).filter(move |part| place >> part & 1 == 1);
    let mut pixels = vec![0u8; area * characters.len()];
    for (place, pixels) in pixels.chunks_exact_mut(area).enumerate() {
        for part in lit(place) {
            pixels.iter_mut().zip(&masks[part]).for_each(|(to, cover)| *to = to.saturating_add(*cover));
        }
    }
    Ok(Atlas {
        cell,
        ink: (0..characters.len()).map(|place| lit(place).count() as f32 / parts as f32).collect(),
        shape: vec![[0.0; 6]; characters.len()],
        characters,
        pixels,
    })
}
