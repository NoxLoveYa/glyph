//! What is set now, and the way back and forth between what was set before.

use std::time::{Duration, Instant};

use engine::look::Look;
use serde::{Deserialize, Serialize};

/// Changes of the same control within this time are one step: letters typed, an arrow key held down.
const ONE_GO: Duration = Duration::from_secs(1);
const MOST_STEPS: usize = 500;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// With 0 columns there are as many as can be read on the stage.
    pub look: Look,
    /// Belongs to the picture, not to a look.
    #[serde(skip)]
    pub turn: Turn,
}

impl Default for Settings {
    fn default() -> Self {
        Self { look: Look { columns: 0, ..Look::default() }, turn: Turn::default() }
    }
}

/// How the picture is turned: quarters clockwise, then left and right swapped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Turn {
    pub quarters: u8,
    pub flipped: bool,
}

impl Turn {
    /// By a quarter of what is seen now, clockwise or back.
    pub fn quarter(self, clockwise: bool) -> Self {
        Self { quarters: (self.quarters + if clockwise != self.flipped { 1 } else { 3 }) % 4, ..self }
    }

    /// What a picture of this size becomes.
    pub fn size(self, (width, height): (u32, u32)) -> (u32, u32) {
        if self.quarters.is_multiple_of(2) { (width, height) } else { (height, width) }
    }
}

#[derive(Default)]
pub struct History {
    now: Settings,
    past: Vec<Settings>,
    future: Vec<Settings>,
    /// The control of the last step and its time.
    last: Option<(String, Instant)>,
}

impl History {
    pub fn new(now: Settings) -> Self {
        Self { now, ..Self::default() }
    }

    pub fn now(&self) -> &Settings {
        &self.now
    }

    /// `control` is what was changed, or "" for what is always a step of its own.
    pub fn step(&mut self, next: Settings, control: &str, at: Instant) {
        if next == self.now {
            return;
        }
        let same = |(last, then): &(String, Instant)| last == control && at.duration_since(*then) < ONE_GO;
        let before = std::mem::replace(&mut self.now, next);
        if control.is_empty() || !self.last.as_ref().is_some_and(same) {
            self.past.push(before);
            if self.past.len() > MOST_STEPS {
                self.past.remove(0);
            }
        }
        self.future.clear();
        self.last = Some((control.into(), at));
    }

    /// The next step is one of its own, whatever it changes.
    pub fn cut(&mut self) {
        self.last = None;
    }

    /// Corrects what is set now without a step.
    pub fn amend(&mut self, correct: impl FnOnce(&mut Settings)) {
        correct(&mut self.now);
    }

    pub fn undo(&mut self) -> Option<&Settings> {
        let before = self.past.pop()?;
        self.future.push(std::mem::replace(&mut self.now, before));
        self.last = None;
        Some(&self.now)
    }

    pub fn redo(&mut self) -> Option<&Settings> {
        let after = self.future.pop()?;
        self.past.push(std::mem::replace(&mut self.now, after));
        self.last = None;
        Some(&self.now)
    }

    pub fn can(&self) -> (bool, bool) {
        (!self.past.is_empty(), !self.future.is_empty())
    }

    /// Another picture is there: how the last one was turned is nobody's business any more, only how this one is.
    pub fn forget_turns(&mut self, turn: Turn) {
        for settings in self.past.iter_mut().chain(&mut self.future).chain([&mut self.now]) {
            settings.turn = turn;
        }
        self.past.dedup();
        self.past.pop_if(|last| *last == self.now);
        self.future.dedup();
        self.future.pop_if(|next| *next == self.now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(contrast: f32) -> Settings {
        let mut settings = Settings::default();
        settings.look.contrast = contrast;
        settings
    }

    #[test]
    fn a_drag_is_one_step_and_a_look_is_another() {
        let start = Instant::now();
        let later = |ms| start + Duration::from_millis(ms);
        let mut history = History::default();
        // The end of a drag, then two keys on the same slider at once, then a look.
        history.step(with(0.5), "Contrast", start);
        history.step(with(0.6), "Contrast", later(200));
        history.step(with(0.7), "Contrast", later(400));
        let look = Settings { look: crate::looks::built_in()[2].look.clone(), ..Settings::default() };
        history.step(look.clone(), "", later(500));
        assert_eq!(history.undo(), Some(&with(0.7)), "the settings before the look");
        assert_eq!(history.undo(), Some(&with(0.0)), "the whole drag");
        assert_eq!(history.undo(), None);
        assert_eq!(history.can(), (false, true));
        assert_eq!((history.redo().cloned(), history.redo().cloned()), (Some(with(0.7)), Some(look)));
        history.undo();
        history.step(with(0.1), "Contrast", later(600));
        assert_eq!(history.can(), (true, false), "a new step ends what could be redone");
    }

    #[test]
    fn a_quarter_turns_what_is_seen() {
        let flipped = Turn { quarters: 0, flipped: true };
        assert_eq!(flipped.quarter(true).quarters, 3);
        assert_eq!(flipped.quarter(true).quarter(false), flipped);
    }
}
