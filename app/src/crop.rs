//! The part of a picture that is kept.

/// The narrowest and lowest it gets, as a part of the picture.
const LEAST: f32 = 0.05;

/// Its edges on the picture, 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crop {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Default for Crop {
    fn default() -> Self {
        Self { left: 0.0, top: 0.0, right: 1.0, bottom: 1.0 }
    }
}

impl Crop {
    /// Left, top, width and height on a picture of this size.
    pub fn pixels(self, (width, height): (u32, u32)) -> (u32, u32, u32, u32) {
        // The length first, or a square would be a pixel wider in some places than in others.
        let edges = |from: f32, to: f32, size: u32| {
            let long = (((to - from) * size as f32).round() as u32).clamp(1, size.max(1));
            (((from * size as f32).round() as u32).min(size.max(1) - long), long)
        };
        let (left, width) = edges(self.left, self.right, width);
        let (top, height) = edges(self.top, self.bottom, height);
        (left, top, width, height)
    }

    /// On the picture turned a quarter clockwise.
    pub fn quarter(self) -> Self {
        Self { left: 1.0 - self.bottom, top: self.left, right: 1.0 - self.top, bottom: self.right }
    }

    /// On the picture with left and right swapped.
    pub fn flip(self) -> Self {
        Self { left: 1.0 - self.right, right: 1.0 - self.left, ..self }
    }

    /// Dragged by (`x`, `y`) at the edges `at`: -1 for the left or upper one, 1 for the other, 0 for neither, and at none
    /// of them the whole. With a `shape`, its width by its height as parts of the picture, only corners are dragged.
    pub fn dragged(self, at: (i32, i32), (x, y): (f32, f32), shape: Option<f32>) -> Self {
        let (width, height) = (self.right - self.left, self.bottom - self.top);
        if at == (0, 0) {
            // Not `clamp`: that panics where rounding made it a hair larger than the picture.
            let left = (self.left + x).min(1.0 - width).max(0.0);
            let top = (self.top + y).min(1.0 - height).max(0.0);
            return Self { left, top, right: left + width, bottom: top + height };
        }
        let room =
            (if at.0 < 0 { self.right } else { 1.0 - self.left }, if at.1 < 0 { self.bottom } else { 1.0 - self.top });
        let mut size = (width + at.0 as f32 * x, height + at.1 as f32 * y);
        if let Some(shape) = shape {
            // The side that was dragged further leads.
            let wide = if (size.0 - width).abs() > ((size.1 - height) * shape).abs() { size.0 } else { size.1 * shape };
            size.0 = wide.max(LEAST * shape.max(1.0)).min(room.0).min(room.1 * shape);
            size.1 = size.0 / shape;
        } else {
            size = (size.0.max(LEAST).min(room.0), size.1.max(LEAST).min(room.1));
        }
        let mut dragged = self;
        if at.0 < 0 {
            dragged.left = self.right - size.0
        } else {
            dragged.right = self.left + size.0
        }
        if at.1 < 0 {
            dragged.top = self.bottom - size.1
        } else {
            dragged.bottom = self.top + size.1
        }
        dragged
    }

    /// The largest of this shape, with its middle as near to this one's as it can be.
    pub fn shaped(self, shape: f32) -> Self {
        let (width, height) = (shape.min(1.0), (1.0 / shape).min(1.0));
        let left = ((self.left + self.right - width) / 2.0).clamp(0.0, 1.0 - width);
        let top = ((self.top + self.bottom - height) / 2.0).clamp(0.0, 1.0 - height);
        Self { left, top, right: left + width, bottom: top + height }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shape_holds_and_nothing_leaves_the_picture() {
        // A square on a picture of 200 by 100.
        let square = Crop::default().shaped(0.5);
        assert_eq!(square.pixels((200, 100)), (50, 0, 100, 100));
        let smaller = square.dragged((1, 1), (-0.25, 0.0), Some(0.5));
        assert_eq!(smaller.pixels((200, 100)), (50, 0, 50, 50));
        assert_eq!(smaller.dragged((0, 0), (9.0, 9.0), Some(0.5)).pixels((200, 100)), (150, 50, 50, 50));
        assert_eq!(smaller.dragged((1, 1), (9.0, 9.0), Some(0.5)).pixels((200, 100)), (50, 0, 100, 100));
        assert_eq!(smaller.dragged((-1, 0), (9.0, 0.0), None).pixels((200, 100)), (90, 0, 10, 50));
        let rounded = Crop { right: 1.0 + f32::EPSILON, ..Crop::default() };
        assert_eq!(rounded.dragged((0, 0), (0.1, 0.0), None).pixels((200, 100)), (0, 0, 200, 100));
    }
}
