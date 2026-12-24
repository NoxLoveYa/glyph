//! What is saved, and how large.

use engine::grid::Grid;
use serde::{Deserialize, Serialize};

use crate::worker::{MOST, largest};

/// Players show nothing larger than 4K, and not all of them that.
const MOST_VIDEO: u32 = 3840;
/// Pixels across for a character at least, at the middle size: of a GIF, and of the others.
const GIF_CELL: u32 = 6;
const CELL: u32 = 8;
/// The width of a small picture or video at most, unless its characters need more.
const SMALL: u32 = 1280;
/// The longest side of a GIF, and of a large one.
const GIF: u32 = 960;
const LARGE_GIF: u32 = 1920;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Format {
    #[default]
    Png,
    Html,
    Text,
    Mp4,
    Gif,
}

impl Format {
    pub const PICTURE: [Self; 3] = [Self::Png, Self::Html, Self::Text];
    /// The PNG is of the frame that is shown.
    pub const VIDEO: [Self; 3] = [Self::Mp4, Self::Gif, Self::Png];

    pub fn end(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Html => "html",
            Self::Text => "txt",
            Self::Mp4 => "mp4",
            Self::Gif => "gif",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Size {
    Small,
    /// As large as the picture, or larger where its characters would be too small to read.
    #[default]
    Medium,
    Large,
}

impl Size {
    pub const ALL: [Self; 3] = [Self::Small, Self::Medium, Self::Large];
}

/// What was chosen last. Each format has its own size: a large GIF is slow where a large PNG is not.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choices {
    pub picture: Format,
    pub video: Format,
    pub png: Size,
    pub mp4: Size,
    pub gif: Size,
    pub transparent: bool,
}

impl Default for Choices {
    fn default() -> Self {
        let size = Size::default();
        Self { picture: Format::Png, video: Format::Mp4, png: size, mp4: size, gif: size, transparent: false }
    }
}

/// What one file is saved with.
#[derive(Clone, Copy, Debug)]
pub struct Chosen {
    pub format: Format,
    pub size: Size,
    pub transparent: bool,
}

impl Choices {
    /// What a picture or a video is saved with now.
    pub fn chosen(mut self, video: bool) -> Chosen {
        let format = self.format(video);
        let size = self.size(format).copied().unwrap_or_default();
        Chosen { format, size, transparent: self.transparent }
    }

    pub fn format(&self, video: bool) -> Format {
        if video { self.video } else { self.picture }
    }

    /// The size of this format, if it has pixels.
    pub fn size(&mut self, format: Format) -> Option<&mut Size> {
        match format {
            Format::Png => Some(&mut self.png),
            Format::Mp4 => Some(&mut self.mp4),
            Format::Gif => Some(&mut self.gif),
            Format::Html | Format::Text => None,
        }
    }
}

/// The grid to draw a file with. Whatever the size, it has the same columns and rows.
pub fn grid(format: Format, size: Size, picture: (u32, u32), columns: u32, aspect: f32) -> Grid {
    // The sizes below go by the columns that are drawn, or a narrow picture would be saved larger than the dialog,
    // which has those of the drawing, says.
    let columns = Grid::columns_for(picture, columns, aspect);
    if format == Format::Gif {
        let medium = GIF.max(columns * GIF_CELL);
        let most = match size {
            Size::Small => medium / 2,
            Size::Medium => medium,
            Size::Large => medium.max(LARGE_GIF),
        };
        return largest(picture, columns, aspect, (most, most));
    }
    let most = if format == Format::Mp4 { MOST_VIDEO } else { MOST };
    let medium = picture.0.max(columns * CELL);
    let width = match size {
        Size::Small => (medium / 2).min(SMALL.max(columns * CELL / 2)),
        Size::Medium => medium,
        Size::Large => 2 * medium,
    };
    largest(picture, columns, aspect, (width.min(most), most))
}

/// The size of the file: an MP4 has only even sides.
pub fn pixels(format: Format, grid: Grid) -> (u32, u32) {
    let (width, height) = grid.size();
    if format == Format::Mp4 { (width.next_multiple_of(2), height.next_multiple_of(2)) } else { (width, height) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_narrow_picture_is_saved_as_the_dialog_says() {
        let picture = (54, 1920);
        // Square cells, as of a pixel font, and those of a usual one.
        for aspect in [1.0, 2.0] {
            let shown = Grid::new(picture, 400, aspect, 1000);
            for format in [Format::Png, Format::Mp4, Format::Gif] {
                for size in Size::ALL {
                    // The worker has the columns that were chosen, the dialog those that are drawn.
                    let saved = grid(format, size, picture, 400, aspect);
                    assert_eq!(saved, grid(format, size, picture, shown.columns, aspect), "{format:?} {size:?}");
                    assert_eq!((saved.columns, saved.rows), (shown.columns, shown.rows), "{format:?} {size:?}");
                    assert!(pixels(format, saved).1 <= MOST, "{format:?} {size:?}");
                }
            }
        }
    }

    #[test]
    fn a_size_changes_the_pixels_and_not_the_characters() {
        let sizes = |format, picture| Size::ALL.map(|size| grid(format, size, picture, 160, 2.2));
        for picture in [(1920, 1080), (900, 1600), (8000, 6000), (300, 200)] {
            for format in [Format::Png, Format::Mp4, Format::Gif] {
                let [small, medium, large] = sizes(format, picture);
                assert_eq!([small.rows, large.rows], [medium.rows; 2], "{format:?} of {picture:?}");
                assert!(small.cell_width < medium.cell_width && medium.cell_width <= large.cell_width);
            }
        }
        assert_eq!(sizes(Format::Png, (1920, 1080)).map(|grid| grid.size().0), [960, 1920, 3840]);
        assert_eq!(sizes(Format::Gif, (1920, 1080)).map(|grid| grid.size().0), [480, 960, 1920]);
    }
}
