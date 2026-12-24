//! The frame over the whole picture that says which part of it is kept.

use super::*;
use crate::crop::Crop;

/// Width by height, as they are listed after "Free" and "Original".
const SHAPES: [f32; 4] = [1.0, 16.0 / 9.0, 9.0 / 16.0, 4.0 / 5.0];

impl App {
    pub fn start_crop(&self) {
        self.with(|studio| {
            // A recording keeps its size.
            if !studio.get_open() || studio.get_recording() || studio.get_cropping() {
                return;
            }
            self.set_full(false);
            studio.set_crop_shape(0);
            studio.set_crop_ready(false);
            studio.set_cropping(true);
            let turn = self.state().turn;
            self.set_crop(studio, turn.seen(turn.crop));
        });
        self.edited();
    }

    pub fn end_crop(&self, apply: bool) {
        self.with(|studio| {
            studio.set_cropping(false);
            let mut state = self.state();
            let turn = state.turn;
            // The way there and back is not exact to the last digit, and no change is no step to undo.
            if apply && state.crop != turn.seen(turn.crop) {
                state.turn.crop = turn.unseen(state.crop);
                state.choose_columns = true;
            }
        });
        self.edited();
        self.settled("");
    }

    pub fn grab_crop(&self) {
        let mut state = self.state();
        state.crop_held = state.crop;
    }

    /// Since it was grabbed: `Crop::dragged`.
    pub fn drag_crop(&self, at: (i32, i32), by: (f32, f32)) {
        self.with(|studio| {
            let shape = self.shape(studio);
            let crop = self.state().crop_held.dragged(at, by, shape);
            self.set_crop(studio, crop);
        });
    }

    pub fn shape_crop(&self, i: i32) {
        self.with(|studio| {
            studio.set_crop_shape(i);
            if let Some(shape) = self.shape(studio) {
                let crop = self.state().crop.shaped(shape);
                self.set_crop(studio, crop);
            }
        });
    }

    pub fn reset_crop(&self) {
        self.with(|studio| {
            studio.set_crop_shape(0);
            self.set_crop(studio, Crop::default());
        });
    }

    /// The chosen shape as `Crop` wants it.
    fn shape(&self, studio: &Studio) -> Option<f32> {
        let state = self.state();
        let (width, height) = state.turn.whole().size(state.size);
        match studio.get_crop_shape() {
            0 => None,
            1 => Some(1.0),
            i => Some(SHAPES[i as usize - 2] * height as f32 / width as f32),
        }
    }

    fn set_crop(&self, studio: &Studio, crop: Crop) {
        let mut state = self.state();
        state.crop = crop;
        studio.set_crop_left(crop.left);
        studio.set_crop_top(crop.top);
        studio.set_crop_right(crop.right);
        studio.set_crop_bottom(crop.bottom);
        let (width, height) = Turn { crop: state.turn.unseen(crop), ..state.turn }.size(state.size);
        studio.set_crop_size(format!("{width} by {height} pixels").into());
    }
}
