//! How many characters, and how large.

use crate::render::PER_CELL;

/// The longest side every device takes in a texture: the samples of all cells lie in one.
const TEXTURE: u32 = 8192;
/// And of a drawing with the smallest cells there are: what a video can have.
const SMALLEST_DRAWING: u32 = 3840;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub columns: u32,
    pub rows: u32,
    /// Pixels of one cell. Whole, so that every character is drawn alike and sharp.
    pub cell_width: u32,
    pub cell_height: u32,
    /// The height of a cell by its width, before rounding to pixels: what is chosen depends on this alone.
    pub aspect: f32,
}

impl Grid {
    /// The grid for a picture of `picture` pixels, drawn about `width` pixels wide. `aspect` is the height of a cell
    /// by its width. It has fewer columns than asked for where so many can't be drawn: see `columns_for`.
    pub fn new(picture: (u32, u32), columns: u32, aspect: f32, width: u32) -> Self {
        let aspect = usable(aspect);
        let columns = Self::columns_for(picture, columns, aspect);
        let cell_width = (width / columns).max(1);
        let cell_height = ((cell_width as f32 * aspect).round() as u32).max(1);
        // One column of an extremely narrow picture can still be too many rows: it is drawn squeezed.
        let rows = (columns as f32 * tall(picture, aspect)).round() as u32;
        Self { columns, rows: rows.clamp(1, most_rows(aspect)), cell_width, cell_height, aspect }
    }

    /// As many of these columns as can be drawn of this picture. A very narrow one has so many rows for them that
    /// their samples, or even the smallest cells, would not fit; the size of a cell changes nothing about that.
    pub fn columns_for(picture: (u32, u32), columns: u32, aspect: f32) -> u32 {
        let aspect = usable(aspect);
        let fitting = (most_rows(aspect) as f32 / tall(picture, aspect)) as u32;
        columns.min(fitting).clamp(1, TEXTURE / PER_CELL.0)
    }

    /// The size of the drawing in pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.columns * self.cell_width, self.rows * self.cell_height)
    }
}

fn usable(aspect: f32) -> f32 {
    if aspect.is_finite() && aspect > 0.0 { aspect.clamp(0.01, 100.0) } else { 1.0 }
}

/// Rows for each column.
fn tall(picture: (u32, u32), aspect: f32) -> f32 {
    picture.1 as f32 / picture.0.max(1) as f32 / aspect
}

fn most_rows(aspect: f32) -> u32 {
    (TEXTURE / PER_CELL.1).min(SMALLEST_DRAWING / (aspect.round() as u32).max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_keeps_the_shape_of_the_picture_and_has_whole_cells() {
        let grid = Grid::new((1920, 1080), 160, 2.0, 1930);
        assert_eq!(grid, Grid { columns: 160, rows: 45, cell_width: 12, cell_height: 24, aspect: 2.0 });
        assert_eq!(grid.size(), (1920, 1080));
        assert_eq!(Grid::new((4000, 1), 0, 2.0, 0).size(), (1, 2));
        assert_eq!(Grid::new((400, 300), 80, 2.2, 80 * 7).rows, Grid::new((400, 300), 80, 2.2, 80 * 24).rows);
    }

    #[test]
    fn a_very_narrow_picture_gets_the_columns_that_can_be_drawn() {
        // A phone's photo cropped to a twentieth of its width.
        let narrow = |aspect, width| Grid::new((54, 1920), 400, aspect, width);
        let grid = narrow(2.0, 8192);
        assert_eq!((grid.columns, grid.rows), (76, 1351));
        for width in [1, 400, 8192] {
            assert_eq!((narrow(2.0, width).columns, narrow(2.0, width).rows), (76, 1351), "whatever the size");
        }
        // Cells three pixels high at least: fewer rows, so that a video can still have them.
        assert_eq!(narrow(3.1, 1).size(), (111, 1273 * 3));
        // Even one column is too many: fewer rows, so that it is still drawn.
        assert_eq!(Grid::new((1, 8192), 400, 2.0, 1).size(), (1, 2730));
    }
}
