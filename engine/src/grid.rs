//! How many characters, and how large.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grid {
    pub columns: u32,
    pub rows: u32,
    /// Pixels of one cell. Whole, so that every character is drawn alike and sharp.
    pub cell_width: u32,
    pub cell_height: u32,
}

impl Grid {
    /// The grid for a picture of `picture` pixels, drawn about `width` pixels wide. `aspect` is the height of a cell
    /// by its width.
    pub fn new(picture: (u32, u32), columns: u32, aspect: f32, width: u32) -> Self {
        let columns = columns.max(1);
        let cell_width = (width / columns).max(1);
        let cell_height = ((cell_width as f32 * aspect).round() as u32).max(1);
        let height = (columns * cell_width) as f32 * picture.1 as f32 / picture.0.max(1) as f32;
        let rows = ((height / cell_height as f32).round() as u32).max(1);
        Self { columns, rows, cell_width, cell_height }
    }

    /// The size of the drawing in pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.columns * self.cell_width, self.rows * self.cell_height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_keeps_the_shape_of_the_picture_and_has_whole_cells() {
        let grid = Grid::new((1920, 1080), 160, 2.0, 1930);
        assert_eq!(grid, Grid { columns: 160, rows: 45, cell_width: 12, cell_height: 24 });
        assert_eq!(grid.size(), (1920, 1080));
        assert_eq!(Grid::new((4000, 1), 0, 2.0, 0).size(), (1, 2));
    }
}
