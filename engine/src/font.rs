//! Fonts and their characters as an atlas.

use std::fs::File;
use std::io::Read;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use swash::scale::ScaleContext;
use swash::zeno::{Mask, Origin};
use swash::{FontRef, NormalizedCoord};

use crate::Error;
use crate::look::{Font, Look, Style};

mod drawn;

const BUNDLED: [(&str, &[u8]); 5] = [
    ("JetBrains Mono", include_bytes!("../fonts/JetBrainsMono.ttf")),
    ("IBM Plex Mono", include_bytes!("../fonts/IBMPlexMono-Regular.ttf")),
    ("Space Mono", include_bytes!("../fonts/SpaceMono-Regular.ttf")),
    ("VT323", include_bytes!("../fonts/VT323-Regular.ttf")),
    ("Press Start 2P", include_bytes!("../fonts/PressStart2P-Regular.ttf")),
];
/// Variable fonts default to any weight, often a thin one.
const REGULAR: (&str, f32) = ("wght", 400.0);
const MOST_CHARACTERS: usize = 256;
const MOST_FONT_BYTES: u64 = 256 << 20;
const MOST_ATLAS_BYTES: u64 = 256 << 20;
/// Pixels across of the cell the characters are measured in.
const MEASURED_WIDTH: u32 = 32;

const BAD_FONT: &str = "Glyph can't read this font. Choose another one.";
const NO_FONT: &str = "Glyph can't find this font. Choose another one.";
const NO_CHARACTERS: &str = "This font has none of these characters. Add other characters or choose another font.";
const TOO_LARGE: &str = "These characters are too large to draw. Use more columns or a smaller picture.";

/// The characters of one font at one cell size. Which they are, their order, ink and shape are the same at every size.
#[derive(Clone, Debug, PartialEq)]
pub struct Atlas {
    pub cell: (u32, u32),
    /// Least ink first; a space is always there; at most 256. Of dots and blocks, the place says which parts are lit.
    pub characters: Vec<char>,
    /// 0..=1 for each, 1 is the fullest of them.
    pub ink: Vec<f32>,
    /// Ink in 2 columns x 3 rows, row by row, 1 is the fullest region. Of blocks, the ink of the
    /// four quarters; nothing for dots.
    pub shape: Vec<[f32; 6]>,
    /// Coverage, one cell under the other: cell.0 x cell.1 * len.
    pub pixels: Vec<u8>,
}

/// The fonts there are: bundled and installed.
pub struct Fonts {
    installed: fontdb::Database,
    names: Vec<String>,
}

impl Fonts {
    /// Reads every installed font, so it takes a moment.
    pub fn load() -> Self {
        let mut installed = fontdb::Database::new();
        installed.load_system_fonts();
        let mut fonts = Self { installed, names: Vec::new() };
        let mut families: Vec<&str> =
            fonts.installed.faces().filter_map(|face| Some(face.families.first()?.0.as_str())).collect();
        families.sort_by_cached_key(|name| (name.to_lowercase(), name.to_string()));
        families.dedup();
        families.retain(|name| BUNDLED.iter().all(|(bundled, _)| bundled != name) && fonts.has_letters(name));
        let bundled = BUNDLED.iter().map(|(name, _)| *name);
        fonts.names = bundled.chain(families).map(str::to_string).collect();
        fonts
    }

    /// Bundled first, then the installed ones that have the Latin letters.
    pub fn names(&self) -> Vec<String> {
        self.names.clone()
    }

    /// The height of a cell by its width.
    pub fn aspect(&self, look: &Look) -> Result<f32, Error> {
        if !look.style.uses_font() {
            return Ok(drawn::ASPECT);
        }
        self.with_font(&look.font, |face| Ok(Measures::of(face)?.aspect(look.line_height)))
    }

    /// Draws those of the look's characters that its font has, each in a cell of `cell` pixels; or what its style has
    /// in their place.
    pub fn atlas(&self, look: &Look, cell: (u32, u32)) -> Result<Atlas, Error> {
        let cell = (cell.0.max(1), cell.1.max(1));
        match look.style {
            Style::Dots => drawn::dots(cell),
            Style::Blocks => drawn::blocks(cell),
            _ => self.with_font(&look.font, |face| draw(face, look, cell)),
        }
    }

    /// The most regular face of an installed family.
    fn regular(&self, family: &str) -> Option<fontdb::ID> {
        let families = [fontdb::Family::Name(family)];
        self.installed.query(&fontdb::Query { families: &families, ..Default::default() })
    }

    fn has_letters(&self, family: &str) -> bool {
        let check = |data: &[u8], index| {
            let has = || {
                let face = FontRef::from_index(data, index as usize)?;
                let charmap = face.charmap();
                Some(!is_symbol_font(face) && ('A'..='Z').chain('a'..='z').all(|c| charmap.map(c) != 0))
            };
            catch_unwind(has).ok().flatten().unwrap_or(false)
        };
        self.regular(family).and_then(|id| self.installed.with_face_data(id, check)).unwrap_or(false)
    }

    fn with_font<T>(&self, font: &Font, read: impl FnOnce(FontRef) -> Result<T, Error>) -> Result<T, Error> {
        // A broken font file can make the parser panic: that is an error like any other.
        let parse = |data: &[u8], index: u32| {
            catch_unwind(AssertUnwindSafe(|| {
                let face = FontRef::from_index(data, index as usize);
                read(face.ok_or_else(|| Error::new(BAD_FONT, "not a font"))?)
            }))
            .unwrap_or_else(|_| Err(Error::new(BAD_FONT, "the font parser panicked")))
        };
        match font {
            Font::File(path) => parse(&read_file(path)?, 0),
            Font::Named(name) => match BUNDLED.iter().find(|(bundled, _)| bundled == name) {
                Some((_, data)) => parse(data, 0),
                None => {
                    let id = self.regular(name).ok_or_else(|| Error::new(NO_FONT, name))?;
                    let read = self.installed.with_face_data(id, parse);
                    read.unwrap_or_else(|| Err(Error::new(BAD_FONT, name)))
                }
            },
        }
    }
}

/// Wingdings and the like answer to the letters' codes with pictures; their character map says so.
fn is_symbol_font(face: FontRef) -> bool {
    let Some([_, _, high, low, records @ ..]) = face.table(swash::tag_from_bytes(b"cmap")) else { return false };
    let count = usize::from(u16::from_be_bytes([*high, *low]));
    records.as_chunks::<8>().0.iter().take(count).any(|record| record.starts_with(&[0, 3, 0, 0]))
}

fn read_file(path: &Path) -> Result<Vec<u8>, Error> {
    let bad = |detail: std::io::Error| Error::new(BAD_FONT, detail);
    let file = File::open(path).map_err(bad)?;
    let mut data = Vec::new();
    if file.metadata().map_err(bad)?.is_file() {
        file.take(MOST_FONT_BYTES + 1).read_to_end(&mut data).map_err(bad)?;
    }
    if data.len() as u64 > MOST_FONT_BYTES {
        return Err(Error::new(BAD_FONT, "the file is larger than 256 MB"));
    }
    Ok(data)
}

/// In the font's own units.
struct Measures {
    coords: Vec<NormalizedCoord>,
    units_per_em: f32,
    advance: f32,
    ascent: f32,
    descent: f32,
}

impl Measures {
    fn of(face: FontRef) -> Result<Self, Error> {
        let coords: Vec<_> = face.variations().normalized_coords([REGULAR]).collect();
        let metrics = face.metrics(&coords);
        let m = face.charmap().map('M');
        let advance = if m != 0 { face.glyph_metrics(&coords).advance_width(m) } else { metrics.average_width };
        let (ascent, descent) = (metrics.ascent, metrics.descent);
        let units_per_em = f32::from(metrics.units_per_em);
        // Numbers no real font has would ask for absurdly large glyphs.
        if advance > 0.0 && units_per_em > 0.0 && (0.1..=10.0).contains(&((ascent + descent) / advance)) {
            Ok(Self { coords, units_per_em, advance, ascent, descent })
        } else {
            let detail = format!("advance {advance}, ascent {ascent}, descent {descent}, em {units_per_em}");
            Err(Error::new(BAD_FONT, detail))
        }
    }

    /// The height of a cell by its width.
    fn aspect(&self, line_height: f32) -> f32 {
        let line_height = if line_height > 0.0 { line_height.min(10.0) } else { 1.0 };
        (self.ascent + self.descent) / self.advance * line_height
    }
}

/// The pixels of one cell, if an atlas of `count` of them is not too large.
fn area(cell: (u32, u32), count: usize) -> Result<usize, Error> {
    let area = u64::from(cell.0).saturating_mul(u64::from(cell.1));
    if area.saturating_mul(count as u64) > MOST_ATLAS_BYTES {
        return Err(Error::new(TOO_LARGE, format!("cells of {}x{}", cell.0, cell.1)));
    }
    Ok(area as usize)
}

fn draw(face: FontRef, look: &Look, cell: (u32, u32)) -> Result<Atlas, Error> {
    let measures = Measures::of(face)?;
    let charmap = face.charmap();
    let mut wanted: Vec<char> =
        look.characters.chars().filter(|&c| !c.is_control() && charmap.map(c) != 0).chain([' ']).collect();
    wanted.sort_unstable();
    wanted.dedup();

    let area = area(cell, wanted.len().min(MOST_CHARACTERS))?;

    let mut context = ScaleContext::new();
    // Measured in a cell of its own, or the size drawn at would choose the characters.
    let height = (MEASURED_WIDTH as f32 * measures.aspect(look.line_height)).round() as u32;
    let measured = (MEASURED_WIDTH, height.max(1));
    let mut buffer = vec![0; (measured.0 * measured.1) as usize];
    let mut measure = rasterizer(&mut context, face, &measures, measured);
    let mut drawn: Vec<(u64, char, [f32; 6])> = wanted
        .into_iter()
        .filter_map(|c| {
            if !measure(c, &mut buffer) {
                return None;
            }
            let total = buffer.iter().map(|&v| u64::from(v)).sum();
            Some((total, c, regions(&buffer, measured.0 as usize)))
        })
        .collect();
    drop(measure);
    if drawn.len() < 2 {
        return Err(Error::new(NO_CHARACTERS, format!("{:?}", look.characters)));
    }
    drawn.sort_by_key(|&(total, c, _)| (total, c != ' ', c));
    if drawn.len() > MOST_CHARACTERS {
        drawn = spread(&drawn);
    }

    let fullest = drawn.last().map_or(0, |d| d.0).max(1) as f32;
    let densest = drawn.iter().flat_map(|d| d.2).fold(f32::MIN_POSITIVE, f32::max);
    let mut draw_into = rasterizer(&mut context, face, &measures, cell);
    let mut buffer = vec![0; area];
    let mut pixels = Vec::with_capacity(buffer.len() * drawn.len());
    for &(_, c, _) in &drawn {
        draw_into(c, &mut buffer);
        pixels.extend_from_slice(&buffer);
    }
    Ok(Atlas {
        cell,
        characters: drawn.iter().map(|d| d.1).collect(),
        ink: drawn.iter().map(|d| d.0 as f32 / fullest).collect(),
        shape: drawn.iter().map(|d| d.2.map(|v| v / densest)).collect(),
        pixels,
    })
}

/// Draws a character into a cell of `cell` pixels. False when there is nothing to draw with: a blank glyph is as good
/// as a missing one.
fn rasterizer<'a>(
    context: &'a mut ScaleContext,
    face: FontRef<'a>,
    measures: &'a Measures,
    cell: (u32, u32),
) -> impl FnMut(char, &mut [u8]) -> bool + 'a {
    // The advance of M fills the cell's width; ascent and descent sit in the middle of its height.
    let size = cell.0 as f32 * measures.units_per_em / measures.advance;
    let scale = size / measures.units_per_em;
    let (width, height) = (cell.0 as f32, cell.1 as f32);
    let baseline = ((height + (measures.ascent - measures.descent) * scale) / 2.0).round();
    let advances = face.glyph_metrics(&measures.coords);
    let charmap = face.charmap();
    let mut scaler = context.builder(face).size(size).variations([REGULAR]).build();
    move |c, pixels| {
        pixels.fill(0);
        let glyph = charmap.map(c);
        let outline = scaler.scale_outline(glyph).filter(|outline| !outline.points().is_empty());
        if let (false, Some(outline)) = (c == ' ', &outline) {
            let left = (width - advances.advance_width(glyph) * scale) / 2.0;
            let mut mask = Mask::new(outline.path());
            mask.origin(Origin::BottomLeft).size(cell.0, cell.1).offset((left, height - baseline));
            mask.render_into(pixels, None);
        }
        c == ' ' || outline.is_some()
    }
}

/// The mean coverage of each sixth of a cell.
fn regions(pixels: &[u8], width: usize) -> [f32; 6] {
    let height = pixels.len() / width;
    let (mut total, mut count) = ([0u64; 6], [0u64; 6]);
    for (y, row) in pixels.chunks(width).enumerate() {
        for (x, &value) in row.iter().enumerate() {
            let region = y * 3 / height * 2 + x * 2 / width;
            total[region] += u64::from(value);
            count[region] += 1;
        }
    }
    std::array::from_fn(|i| total[i] as f32 / count[i].max(1) as f32)
}

/// 256 of many, sorted by ink: the nearest to evenly spaced amounts of ink, the emptiest and the fullest among them.
fn spread<T: Copy>(sorted: &[(u64, char, T)]) -> Vec<(u64, char, T)> {
    let (low, high) = (sorted[0].0 as f64, sorted[sorted.len() - 1].0 as f64);
    let mut next = 0;
    (0..MOST_CHARACTERS)
        .map(|k| {
            let target = low + (high - low) * k as f64 / (MOST_CHARACTERS - 1) as f64;
            // The last one that still leaves enough for the targets after this.
            let last = sorted.len() - (MOST_CHARACTERS - k);
            let away = |i: usize| (sorted[i].0 as f64 - target).abs();
            let mut i = next;
            while i < last && away(i + 1) <= away(i) {
                i += 1;
            }
            next = i + 1;
            sorted[i]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str) -> Font {
        Font::Named(name.into())
    }

    /// Without the installed fonts: only the slow listing needs them.
    fn bundled() -> Fonts {
        Fonts { installed: fontdb::Database::new(), names: Vec::new() }
    }

    fn jetbrains(characters: &str) -> Result<Atlas, Error> {
        bundled().atlas(&asked(named("JetBrains Mono"), characters), (12, 26))
    }

    fn asked(font: Font, characters: &str) -> Look {
        Look { font, characters: characters.into(), ..Look::default() }
    }

    #[test]
    fn bundled_names_come_first_and_the_rest_from_a_to_z() {
        fn shared<T: Send + Sync>() {}
        shared::<Fonts>();
        let fonts = Fonts::load();
        let names = fonts.names();
        assert_eq!(names[..5], BUNDLED.map(|b| b.0));
        assert!(names[5..].is_sorted_by_key(|n| n.to_lowercase()));
        assert_eq!(names.iter().collect::<std::collections::HashSet<_>>().len(), names.len());
        // Windows has Consolas and Wingdings.
        assert!(!names.iter().any(|n| n == "Wingdings" || n == "Symbol"));
        assert!(fonts.atlas(&asked(named("Consolas"), "#"), (12, 26)).is_ok());
    }

    #[test]
    fn a_cell_is_as_tall_as_the_font_says() {
        let aspect =
            |name, line_height| bundled().aspect(&Look { font: named(name), line_height, ..Look::default() }).unwrap();
        assert_eq!((aspect("JetBrains Mono", 1.0), aspect("Press Start 2P", 1.5)), (2.2, 1.5));
    }

    #[test]
    fn an_atlas_goes_from_the_space_to_the_fullest() {
        let atlas = jetbrains(" .:#@").unwrap();
        assert_eq!(atlas.characters[..3], [' ', '.', ':']);
        assert_eq!((atlas.ink[0], atlas.ink[4]), (0.0, 1.0));
        assert!(atlas.ink.is_sorted());
        assert_eq!(atlas.pixels.len(), 12 * 26 * 5);
        assert_eq!(atlas.shape.iter().flatten().copied().fold(0.0, f32::max), 1.0);
    }

    #[test]
    fn the_shape_says_where_the_ink_is() {
        let atlas = jetbrains("'_").unwrap();
        let rows = |c| {
            let shape = atlas.shape[atlas.characters.iter().position(|&have| have == c).unwrap()];
            [shape[0] + shape[1], shape[2] + shape[3], shape[4] + shape[5]]
        };
        let (quote, line) = (rows('\''), rows('_'));
        assert!(quote[0] > quote[1] && quote[2] == 0.0, "{quote:?}");
        assert!(line[2] > 0.0 && line[0] == 0.0 && line[1] == 0.0, "{line:?}");
    }

    #[test]
    fn missing_doubled_and_control_characters_are_left_out() {
        assert_eq!(jetbrains("aa\n\u{a0}\u{4e00}").unwrap().characters, [' ', 'a']);
        assert_eq!(jetbrains(" \t\u{4e00}").unwrap_err().message, NO_CHARACTERS);
        let huge = bundled().atlas(&asked(named("VT323"), "a"), (100_000, 100_000));
        assert_eq!(huge.unwrap_err().message, TOO_LARGE);
    }

    #[test]
    fn many_characters_become_256_across_the_ink() {
        let many: String = ('!'..='\u{2600}').collect();
        let all = jetbrains(&many).unwrap();
        assert_eq!((all.characters.len(), all.characters[0], all.ink[255]), (256, ' ', 1.0));
        assert!(all.ink.is_sorted());
        let few: Vec<(u64, char, ())> = (0..1000).map(|i| (i * i, 'a', ())).collect();
        let kept = spread(&few);
        assert_eq!((kept.len(), kept[0].0, kept[255].0), (256, 0, 999 * 999));
        assert!(kept.windows(2).all(|w| w[0].0 < w[1].0), "no character twice");
    }

    #[test]
    fn a_broken_font_file_is_an_error() {
        let path = std::env::temp_dir().join(format!("glyph-test-{}.ttf", std::process::id()));
        let load = |bytes: &[u8]| {
            std::fs::write(&path, bytes).unwrap();
            bundled().atlas(&asked(Font::File(path.clone()), "a"), (12, 26))
        };
        assert_eq!(load(b"not a font").unwrap_err().message, BAD_FONT);
        // A real font, cut short.
        assert!(load(&BUNDLED[1].1[..2000]).is_err());
        // A real font whose every advance is zero.
        let mut font = BUNDLED[1].1.to_vec();
        let tables = usize::from(u16::from_be_bytes([font[4], font[5]]));
        let entry = font[12..12 + 16 * tables].chunks(16).find(|e| &e[..4] == b"hmtx").unwrap();
        let number = |at: usize| u32::from_be_bytes(entry[at..at + 4].try_into().unwrap()) as usize;
        let (start, length) = (number(8), number(12));
        font[start..start + length].fill(0);
        assert_eq!(load(&font).unwrap_err().message, BAD_FONT);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(bundled().aspect(&asked(named("No such font"), "a")).unwrap_err().message, NO_FONT);
    }
}
