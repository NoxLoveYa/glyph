//! How many characters, and how large.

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
    /// by its width.
    pub fn new(picture: (u32, u32), columns: u32, aspect: f32, width: u32) -> Self {
        let columns = columns.max(1);
        let aspect = if aspect.is_finite() && aspect > 0.0 { aspect.clamp(0.01, 100.0) } else { 1.0 };
        let cell_width = (width / columns).max(1);
        let cell_height = ((cell_width as f32 * aspect).round() as u32).max(1);
        let rows = columns as f32 * picture.1 as f32 / picture.0.max(1) as f32 / aspect;
        let rows = (rows.round() as u32).max(1);
        Self { columns, rows, cell_width, cell_height, aspect }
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
        assert_eq!(grid, Grid { columns: 160, rows: 45, cell_width: 12, cell_height: 24, aspect: 2.0 });
        assert_eq!(grid.size(), (1920, 1080));
        assert_eq!(Grid::new((4000, 1), 0, 2.0, 0).size(), (1, 2));
        assert_eq!(Grid::new((400, 300), 80, 2.2, 80 * 7).rows, Grid::new((400, 300), 80, 2.2, 80 * 24).rows);
    }
}
