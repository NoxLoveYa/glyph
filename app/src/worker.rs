//! The one thread that has the fonts and the GPU's side of a drawing. The window sends it commands and never waits.

use std::{
    borrow::Cow,
    path::PathBuf,
    sync::mpsc::{Receiver, Sender, TryRecvError, channel},
};

use engine::{
    Error, Frame,
    font::Fonts,
    grid::Grid,
    look::{Font, Look},
    media::write_png,
    render::Renderer,
};
use slint::wgpu_30::wgpu;

use crate::settings::Turn;

/// The longest side of a picture and of an exported drawing.
pub const MOST: u32 = 8192;
/// Pixels across from which a picture reads as characters, and the columns that are plenty.
const READABLE_CELL: u32 = 4;
const READABLE_COLUMNS: u32 = 200;
/// Whole pixels leave this much of the stage empty before a drawing is made too large and shown smaller.
const MOST_EMPTY: f32 = 0.1;
const FEWEST_COLUMNS: u32 = 40;
/// Pixels across for a character in an exported drawing, at least.
const EXPORTED_CELL: u32 = 12;
/// The longest side of a drawing on the clipboard, where it lies without compression.
const MOST_COPIED: u32 = 4096;
/// A look is drawn larger than its card, where characters are too small to have a form of their own.
const CARD_TIMES: u32 = 2;
/// Pixels across for a character in that drawing, and at least.
const CARD_CELL: u32 = 4;
const LEAST_CARD_CELL: u32 = 3;
/// The longest side of the picture the cards are drawn from.
const MOST_ON_CARDS: u32 = 640;

pub enum Command {
    Gpu(wgpu::Device, wgpu::Queue),
    Picture(Frame),
    View(View),
    CopyText,
    CopyPicture,
    Export(PathBuf),
    /// Draws the picture in these looks on cards of this size, when there is nothing else to do.
    Cards(Vec<Look>, (u32, u32)),
}

#[derive(Clone)]
pub struct View {
    pub look: Look,
    /// Pixels of the screen.
    pub stage: (u32, u32),
    /// Pixels across for a character, or as many as fit.
    pub cell: Option<u32>,
    /// As many columns as can be read and fill the stage, at most `READABLE_COLUMNS`.
    pub choose_columns: bool,
    pub original: bool,
    pub turn: Turn,
}

pub struct Shown {
    pub texture: wgpu::Texture,
    pub grid: Grid,
    /// Below 1 where the drawing is larger than the stage.
    pub scale: f32,
    /// What fits, whether or not it is what is shown.
    pub fitting_cell: u32,
    pub font: Font,
    pub stage: (u32, u32),
}

pub enum Event {
    Fonts(Vec<String>),
    Shown(Shown),
    NotShown(Error),
    /// What was copied: "text" or "picture".
    Copied(&'static str, Result<(), Error>),
    Exported(PathBuf, Result<(), Error>),
    Card(Look, wgpu::Texture),
}

pub fn start(tell: impl Fn(Event) + Clone + Send + 'static) -> Sender<Command> {
    let (sender, commands) = channel();
    std::thread::spawn(move || run(&commands, tell));
    sender
}

fn run(commands: &Receiver<Command>, tell: impl Fn(Event) + Clone + Send + 'static) {
    let fonts = Fonts::load();
    tell(Event::Fonts(fonts.names()));
    let mut worker = Worker {
        fonts,
        gpu: None,
        picture: None,
        turn: Turn::default(),
        view: None,
        atlas: None,
        aspect: None,
        looks: Vec::new(),
        card: (0, 0),
        undrawn: Vec::new(),
    };
    loop {
        let first = match commands.try_recv() {
            Ok(first) => first,
            Err(TryRecvError::Disconnected) => return,
            Err(TryRecvError::Empty) => {
                // One card at a time, so that the drawing never waits for more than one.
                if let Some(look) = worker.undrawn.pop() {
                    if let Some(card) = worker.draw_card(&look) {
                        tell(Event::Card(look, card));
                    }
                    continue;
                }
                match commands.recv() {
                    Ok(first) => first,
                    Err(_) => return,
                }
            }
        };
        // Of several views that came in the meantime only the last is drawn.
        let mut stale = false;
        for command in std::iter::once(first).chain(commands.try_iter()) {
            match command {
                Command::Gpu(device, queue) => {
                    let (renderer, cards) = (Renderer::new(&device, &queue), Renderer::new(&device, &queue));
                    worker.gpu = Some(Gpu { device, renderer, cards });
                    worker.atlas = None;
                    worker.set_picture();
                    stale = true;
                }
                Command::Picture(frame) => {
                    worker.picture = Some(frame);
                    worker.turn = Turn::default();
                    worker.set_picture();
                    stale = true;
                }
                Command::View(view) => {
                    if view.turn != worker.turn {
                        worker.turn = view.turn;
                        worker.set_picture();
                    }
                    worker.view = Some(view);
                    stale = true;
                }
                Command::Cards(looks, size) => {
                    // The next to draw is the last.
                    worker.undrawn = looks
                        .iter()
                        .rev()
                        .filter(|l| worker.card != size || !worker.looks.contains(l) || worker.undrawn.contains(l))
                        .cloned()
                        .collect();
                    worker.looks = looks;
                    worker.card = size;
                }
                Command::CopyText => {
                    if let Some(copied) = worker.copy_text() {
                        tell(Event::Copied("text", copied));
                    }
                }
                Command::CopyPicture => {
                    if let Some(copied) = worker.copy_picture() {
                        tell(Event::Copied("picture", copied));
                    }
                }
                Command::Export(path) => match worker.export(MOST) {
                    Some(Ok(frame)) => {
                        let tell = tell.clone();
                        std::thread::spawn(move || {
                            let written = write_png(&path, &frame);
                            tell(Event::Exported(path, written));
                        });
                    }
                    Some(Err(e)) => tell(Event::Exported(path, Err(e))),
                    None => {}
                },
            }
        }
        if stale {
            match worker.show() {
                Some(Ok(shown)) => tell(Event::Shown(shown)),
                Some(Err(e)) => tell(Event::NotShown(e)),
                None => {}
            }
        }
    }
}

struct Gpu {
    device: wgpu::Device,
    renderer: Renderer,
    /// Has a small copy of the picture and atlases of its own, so that the cards take nothing from the drawing.
    cards: Renderer,
}

struct Worker {
    fonts: Fonts,
    gpu: Option<Gpu>,
    /// As it was read, and how it is turned on the GPU.
    picture: Option<Frame>,
    turn: Turn,
    view: Option<View>,
    /// What the renderer's atlas is of.
    atlas: Option<(Font, String, f32, (u32, u32))>,
    /// The last height of a cell by its width, and what it is of.
    aspect: Option<(Font, f32, f32)>,
    looks: Vec<Look>,
    /// The size of a card in pixels.
    card: (u32, u32),
    undrawn: Vec<Look>,
}

impl Worker {
    /// Gives the picture to the GPU as it is turned now. All cards are to be drawn again.
    fn set_picture(&mut self) {
        let (Some(picture), Some(gpu)) = (&self.picture, &mut self.gpu) else { return };
        let picture = turned(picture, self.turn);
        gpu.renderer.set_picture(&picture);
        gpu.cards.set_picture(&smaller(&picture, MOST_ON_CARDS));
        self.undrawn = self.looks.iter().rev().cloned().collect();
    }

    fn draw_card(&mut self, look: &Look) -> Option<wgpu::Texture> {
        let picture = self.size()?;
        let (width, height) = self.card;
        let gpu = self.gpu.as_mut()?;
        // It covers the card, which cuts off the rest.
        let covering = (u64::from(height) * u64::from(picture.0) / u64::from(picture.1.max(1))) as u32;
        let width = width.max(covering).min(4 * width) * CARD_TIMES;
        let columns = if look.columns == 0 { width / CARD_CELL } else { look.columns.min(width / LEAST_CARD_CELL) };
        let mut look = look.clone();
        let aspect = self.fonts.aspect(&look.font, look.line_height).or_else(|_| {
            look.font = Look::default().font;
            self.fonts.aspect(&look.font, look.line_height)
        });
        let grid = Grid::new(picture, columns.max(1), aspect.ok()?, width);
        gpu.cards.set_atlas(&self.fonts.atlas(&look, (grid.cell_width, grid.cell_height)).ok()?);
        let drawn = gpu.cards.draw(&look, grid);
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        Some(drawn)
    }

    fn show(&mut self) -> Option<Result<Shown, Error>> {
        let picture = self.size()?;
        let view = self.view.as_mut()?;
        let choose = std::mem::take(&mut view.choose_columns);
        let mut view = view.clone();
        let aspect = match self.aspect(&view.look) {
            Ok(aspect) => aspect,
            Err(e) => return Some(Err(e)),
        };
        if choose {
            view.look.columns = readable_columns(picture, aspect, view.stage);
            self.view = Some(view.clone());
        }
        let look = &view.look;
        let fitting = largest(picture, look.columns, aspect, view.stage);
        let grid = match view.cell {
            Some(cell) => largest(picture, look.columns, aspect, ((cell * look.columns).min(MOST), MOST)),
            None => filling(picture, fitting, aspect, view.stage),
        };
        let drawn = if view.original {
            Ok(self.gpu.as_ref()?.renderer.original(look, grid.size()))
        } else {
            self.draw(look, grid)?
        };
        // Waiting for the GPU here is what keeps a fast drag from piling up drawings.
        let _ = self.gpu.as_ref()?.device.poll(wgpu::PollType::wait_indefinitely());
        let part = |room: u32, size: u32| room as f32 / size as f32;
        let (width, height) = grid.size();
        Some(drawn.map(|texture| Shown {
            texture,
            grid,
            scale: match view.cell {
                Some(_) => 1.0,
                None => part(view.stage.0, width).min(part(view.stage.1, height)).min(1.0),
            },
            fitting_cell: fitting.cell_width,
            font: look.font.clone(),
            stage: view.stage,
        }))
    }

    fn copy_text(&mut self) -> Option<Result<(), Error>> {
        self.view.as_mut()?.original = false;
        Some(self.show()?.and_then(|_| {
            let text = self.gpu.as_ref().map(|gpu| gpu.renderer.text()).unwrap_or_default();
            let copied = arboard::Clipboard::new().and_then(|mut clipboard| clipboard.set_text(text));
            copied.map_err(|e| Error { message: "Glyph couldn't copy the text. Try again.", detail: e.to_string() })
        }))
    }

    fn copy_picture(&mut self) -> Option<Result<(), Error>> {
        Some(self.export(MOST_COPIED)?.and_then(|Frame { width, height, rgba }| {
            let picture = arboard::ImageData { width: width as usize, height: height as usize, bytes: rgba.into() };
            let copied = arboard::Clipboard::new().and_then(|mut clipboard| clipboard.set_image(picture));
            copied.map_err(|e| Error { message: "Glyph couldn't copy the picture. Try again.", detail: e.to_string() })
        }))
    }

    /// The drawing with its longest side at most `most`.
    fn export(&mut self, most: u32) -> Option<Result<Frame, Error>> {
        let look = self.view.clone()?.look;
        let picture = self.size()?;
        let width = picture.0.max(look.columns * EXPORTED_CELL).min(most);
        let aspect = match self.aspect(&look) {
            Ok(aspect) => aspect,
            Err(e) => return Some(Err(e)),
        };
        let drawn = self.draw(&look, largest(picture, look.columns, aspect, (width, most)))?;
        let renderer = &self.gpu.as_ref()?.renderer;
        Some(drawn.map(|_| renderer.read()))
    }

    fn size(&self) -> Option<(u32, u32)> {
        let upright = self.picture.as_ref().map(|picture| (picture.width, picture.height));
        upright
            .map(|(width, height)| if self.turn.quarters.is_multiple_of(2) { (width, height) } else { (height, width) })
    }

    fn aspect(&mut self, look: &Look) -> Result<f32, Error> {
        if let Some((font, line_height, aspect)) = &self.aspect
            && (font, *line_height) == (&look.font, look.line_height)
        {
            return Ok(*aspect);
        }
        let aspect = self.fonts.aspect(&look.font, look.line_height)?;
        self.aspect = Some((look.font.clone(), look.line_height, aspect));
        Ok(aspect)
    }

    fn draw(&mut self, look: &Look, grid: Grid) -> Option<Result<wgpu::Texture, Error>> {
        let renderer = &mut self.gpu.as_mut()?.renderer;
        let cell = (grid.cell_width, grid.cell_height);
        let wanted = (look.font.clone(), look.characters.clone(), look.line_height, cell);
        if self.atlas.as_ref() != Some(&wanted) {
            match self.fonts.atlas(look, cell) {
                Ok(atlas) => renderer.set_atlas(&atlas),
                Err(e) => return Some(Err(e)),
            }
            self.atlas = Some(wanted);
        }
        Some(Ok(renderer.draw(look, grid)))
    }
}

fn turned(frame: &Frame, turn: Turn) -> Cow<'_, Frame> {
    if turn == Turn::default() {
        return Cow::Borrowed(frame);
    }
    let from = (frame.width as usize, frame.height as usize);
    let (width, height) = if turn.quarters.is_multiple_of(2) { from } else { (from.1, from.0) };
    let pixels = frame.rgba.as_chunks::<4>().0;
    let mut rgba = Vec::with_capacity(frame.rgba.len());
    for y in 0..height {
        for x in 0..width {
            let x = if turn.flipped { width - 1 - x } else { x };
            let (x, y) = match turn.quarters {
                0 => (x, y),
                1 => (y, from.1 - 1 - x),
                2 => (from.0 - 1 - x, from.1 - 1 - y),
                _ => (from.0 - 1 - y, x),
            };
            rgba.extend_from_slice(&pixels[y * from.0 + x]);
        }
    }
    Cow::Owned(Frame { width: width as u32, height: height as u32, rgba })
}

/// Whole blocks of pixels become their mean, so that the longest side is at most `most`.
pub fn smaller(frame: &Frame, most: u32) -> Cow<'_, Frame> {
    let by = frame.width.max(frame.height).div_ceil(most);
    if by <= 1 {
        return Cow::Borrowed(frame);
    }
    let (width, height) = ((frame.width / by).max(1), (frame.height / by).max(1));
    let pixels = frame.rgba.as_chunks::<4>().0;
    let mean = |i: u32| {
        let (left, top) = (i % width * by, i / width * by);
        let (right, bottom) = ((left + by).min(frame.width), (top + by).min(frame.height));
        let mut sum = [0u32; 4];
        for y in top..bottom {
            let row = (y * frame.width) as usize;
            for pixel in &pixels[row + left as usize..row + right as usize] {
                sum.iter_mut().zip(pixel).for_each(|(sum, v)| *sum += u32::from(*v));
            }
        }
        sum.map(|v| (v / ((right - left) * (bottom - top))) as u8)
    };
    Cow::Owned(Frame { width, height, rgba: (0..width * height).flat_map(mean).collect() })
}

/// The grid with the largest cells that lies within `room`, as far as whole pixels go.
fn largest(picture: (u32, u32), columns: u32, aspect: f32, room: (u32, u32)) -> Grid {
    let mut width = room.0;
    loop {
        let grid = Grid::new(picture, columns, aspect, width);
        if grid.cell_width == 1 || grid.size().1 <= room.1 {
            return grid;
        }
        width = (grid.cell_width - 1) * grid.columns;
    }
}

/// Cells a pixel wider than those that fit if these leave too much of the stage empty.
fn filling(picture: (u32, u32), fitting: Grid, aspect: f32, stage: (u32, u32)) -> Grid {
    let filled = |size: (u32, u32)| (size.0 as f32 / stage.0 as f32).max(size.1 as f32 / stage.1 as f32);
    if filled(fitting.size()) >= 1.0 - MOST_EMPTY {
        return fitting;
    }
    Grid::new(picture, fitting.columns, aspect, (fitting.cell_width + 1) * fitting.columns)
}

/// As many columns as fill the stage with the smallest cells that can be read, or with larger ones if those are plenty.
fn readable_columns(picture: (u32, u32), aspect: f32, stage: (u32, u32)) -> u32 {
    let fits = |columns: u32, cell: u32| Grid::new(picture, columns, aspect, columns * cell).size().1 <= stage.1;
    let columns = |cell: u32| (1..=stage.0 / cell).rev().find(|columns| fits(*columns, cell)).unwrap_or(1);
    (READABLE_CELL..).map(columns).find(|columns| *columns <= READABLE_COLUMNS).unwrap_or(1).max(FEWEST_COLUMNS)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_turns_and_shrinks() {
        let frame =
            |width, height, values: &[u8]| Frame { width, height, rgba: values.iter().flat_map(|v| [*v; 4]).collect() };
        let picture = frame(3, 2, &[1, 2, 3, 4, 5, 6]);
        let turn = |quarters, flipped| turned(&picture, Turn { quarters, flipped }).into_owned();
        assert_eq!(turn(1, false), frame(2, 3, &[4, 1, 5, 2, 6, 3]));
        assert_eq!(turn(2, false), frame(3, 2, &[6, 5, 4, 3, 2, 1]));
        assert_eq!(turn(3, false), frame(2, 3, &[3, 6, 2, 5, 1, 4]));
        assert_eq!(turn(1, true), frame(2, 3, &[1, 4, 2, 5, 3, 6]));
        assert_eq!(*smaller(&frame(4, 2, &[0, 4, 8, 8, 0, 4, 8, 8]), 2), frame(2, 1, &[2, 8]));
        assert_eq!(*smaller(&frame(5, 1, &[1, 3, 5, 7, 9]), 2), frame(1, 1, &[3]));
    }

    #[test]
    fn the_largest_grid_lies_within_the_room() {
        let wide = largest((1920, 1080), 160, 2.0, (1930, 2000));
        assert_eq!(wide.size(), (1920, 1080));
        let tall = largest((1000, 2000), 100, 2.0, (1930, 1000));
        assert_eq!(tall.size(), (500, 1000));
        assert_eq!(largest((1, 5000), 40, 2.0, (100, 100)).cell_width, 1);
        assert_eq!(readable_columns((1000, 1000), 2.0, (2000, 400)), 100);
        // Cells of 10 pixels are the first with at most 200 columns.
        assert_eq!(readable_columns((1000, 1000), 2.0, (2000, 2000)), 200);
        assert_eq!(readable_columns((1000, 500), 2.0, (1206, 2000)), 172);
        assert_eq!(readable_columns((1, 5000), 2.0, (100, 100)), 40);
    }
}
