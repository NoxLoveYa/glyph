//! The one thread that has the fonts and the GPU's side of a drawing. The window sends it commands and never waits.

use std::{
    borrow::Cow,
    path::PathBuf,
    sync::{
        Arc, Mutex, PoisonError, Weak,
        mpsc::{Receiver, Sender, TryRecvError, channel},
    },
};

use engine::{
    Error, Frame,
    font::Fonts,
    grid::Grid,
    look::{Font, Look, Style},
    media::{Saved, write_png, write_whole},
    render::Renderer,
};
use slint::wgpu_30::wgpu;

use crate::{
    export::{self, Format, Size},
    play::Slot,
    save::{self, Job, Order, Progress, Tools},
    settings::Turn,
};

/// The longest side of a picture and of an exported drawing.
pub const MOST: u32 = 8192;
/// Pixels across from which a picture reads as characters, and the columns that are plenty.
const READABLE_CELL: u32 = 4;
const READABLE_COLUMNS: u32 = 200;
/// Whole pixels leave this much of the stage empty before a drawing is made too large and shown smaller.
const MOST_EMPTY: f32 = 0.1;
const FEWEST_COLUMNS: u32 = 40;
/// A drawing on the clipboard: pixels across for a character at least, and the longest side, as it lies there without
/// compression.
const COPIED_CELL: u32 = 12;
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
    Open(Opened),
    /// The next frame of what was opened last.
    Frame(Arc<Slot>),
    View(View),
    CopyText,
    CopyPicture,
    Export(Export),
    /// Draws the picture in these looks on cards of this size, when there is nothing else to do.
    Cards(Vec<Look>, (u32, u32)),
    /// Draws the cards of the frame that is there now.
    CardsNow,
    Save(Order, Arc<Job>),
    /// The frames come with their seconds.
    Record(Receiver<(f64, Arc<Frame>)>, Arc<Job>),
}

/// A file to make of the drawing.
pub struct Export {
    pub path: PathBuf,
    pub format: Format,
    pub size: Size,
    pub transparent: bool,
}

enum Made {
    Picture(Frame),
    Text(String),
}

pub struct Opened {
    /// Counts what was opened so far.
    pub id: u64,
    /// The first one, and its second.
    pub frame: Arc<Frame>,
    pub seconds: f64,
    /// A video is read smaller than it is.
    pub size: (u32, u32),
    pub turn: Turn,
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
    /// Both, to be compared.
    pub compare: bool,
    pub turn: Turn,
    /// Counts the views sent so far, to tell what comes of an old one.
    pub number: u64,
}

pub struct Shown {
    pub texture: wgpu::Texture,
    /// To compare with, if that is wanted: of the same frame and as large.
    pub original: Option<wgpu::Texture>,
    pub grid: Grid,
    /// Below 1 where the texture is larger than the stage.
    pub scale: f32,
    /// What fits, whether or not it is what is shown.
    pub fitting_cell: u32,
    pub font: Font,
    pub stage: (u32, u32),
    pub turn: Turn,
    /// Which of the things opened so far it is, and the second in it.
    pub id: u64,
    pub seconds: f64,
    /// Which view it was drawn for.
    pub view: u64,
}

/// A drawing that could not be made, and of what.
pub struct Failed {
    pub error: Error,
    pub id: u64,
    pub view: u64,
    pub font: Font,
}

/// Has room for one drawing: a newer one takes the place of one the window has not come to yet.
pub type Showing = Arc<Mutex<Option<Shown>>>;

pub enum Event {
    Fonts(Vec<String>),
    Shown(Showing),
    NotShown(Failed),
    Progress(Progress),
    /// A video or a recording came to its end, one way or another.
    Saved(PathBuf, Result<Saved, Error>),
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
        fonts: Arc::new(fonts),
        gpu: None,
        opened: None,
        next: false,
        turn: Turn::default(),
        recording: Weak::new(),
        view: None,
        aspect: Aspect::default(),
        looks: Vec::new(),
        card: (0, 0),
        undrawn: Vec::new(),
    };
    let showing = Showing::default();
    loop {
        let first = match commands.try_recv() {
            Ok(first) => first,
            Err(TryRecvError::Disconnected) => return,
            Err(TryRecvError::Empty) => {
                if worker.next_card(&tell) {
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
                    let (drawer, cards) = (Drawer::new(&device, &queue), Renderer::new(&device, &queue));
                    worker.gpu = Some(Gpu { device, queue, drawer, cards });
                    worker.set_picture();
                    worker.set_cards();
                    stale = true;
                }
                Command::Open(opened) => {
                    worker.turn = opened.turn;
                    worker.opened = Some(opened);
                    worker.next = false;
                    worker.set_picture();
                    worker.set_cards();
                    stale = true;
                }
                Command::Frame(slot) => {
                    if let Some(opened) = worker.opened.as_mut().filter(|opened| opened.id == slot.id)
                        && let Some(moment) = slot.take()
                    {
                        (opened.frame, opened.seconds) = (moment.frame, moment.seconds);
                        worker.next = !moment.fresh;
                        worker.set_picture();
                        stale = true;
                        // Or frames that come quicker than they are turned would keep it from ever drawing.
                        break;
                    }
                }
                Command::View(view) => {
                    if view.turn != worker.turn {
                        worker.turn = view.turn;
                        worker.set_picture();
                        worker.set_cards();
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
                Command::CardsNow => worker.set_cards(),
                Command::Save(order, job) => {
                    if let Some(tools) = worker.tools(&job) {
                        let tell = tell.clone();
                        std::thread::spawn(move || {
                            let to = Mutex::new(tell.clone());
                            let progress =
                                |progress| to.lock().unwrap_or_else(PoisonError::into_inner)(Event::Progress(progress));
                            let saved = save::save(&tools, &order, &job, &progress);
                            tell(Event::Saved(job.path.clone(), saved));
                        });
                    }
                }
                Command::Record(frames, job) => {
                    if let Some(tools) = worker.tools(&job) {
                        worker.recording = Arc::downgrade(&job);
                        let tell = tell.clone();
                        // Copied on this thread, before another look can be followed.
                        let asked = job.view();
                        std::thread::spawn(move || {
                            let saved = save::record(&tools, &frames, &job, asked, &|now| tell(Event::Progress(now)));
                            tell(Event::Saved(job.path.clone(), saved));
                        });
                    }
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
                // One that can't start is told as well, or the window would stay busy with it.
                Command::Export(export) => match worker.export(&export).unwrap_or_else(|| Err(nothing_drawn())) {
                    Ok(made) => {
                        let tell = tell.clone();
                        std::thread::spawn(move || {
                            let written = match made {
                                Made::Picture(frame) => write_png(&export.path, &frame),
                                Made::Text(text) => write_whole(&export.path, text.as_bytes()).map_err(|e| Error {
                                    message: "Glyph couldn't save the file. Check the free space on your disk.",
                                    detail: e.to_string(),
                                }),
                            };
                            tell(Event::Exported(export.path, written));
                        });
                    }
                    Err(e) => tell(Event::Exported(export.path, Err(e))),
                },
            }
        }
        if stale {
            match worker.show() {
                Some(Ok(shown)) => {
                    if let Some(job) = worker.recording.upgrade()
                        && let Some(view) = &worker.view
                    {
                        job.follow(&view.look);
                    }
                    // Told only when nothing was waiting, or drawings would pile up while the window is busy.
                    if showing.lock().unwrap_or_else(PoisonError::into_inner).replace(shown).is_none() {
                        tell(Event::Shown(showing.clone()));
                    }
                }
                Some(Err(e)) => tell(Event::NotShown(e)),
                None => {}
            }
            // Or they would wait as long as a video plays on a slow graphics card.
            worker.next_card(&tell);
        }
    }
}

fn nothing_drawn() -> Error {
    Error { message: "Glyph couldn't save this, as nothing is drawn yet. Try again.", detail: "no view".into() }
}

/// The style only if it has an atlas of its own; font, characters, line height and the size of a cell.
type AtlasOf = (Option<Style>, Font, String, f32, (u32, u32));

/// A renderer and what its atlas is of.
pub struct Drawer {
    pub renderer: Renderer,
    atlas: Option<AtlasOf>,
}

impl Drawer {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        Self { renderer: Renderer::new(device, queue), atlas: None }
    }

    /// `next` for the frame after the last one drawn.
    pub fn draw(&mut self, fonts: &Fonts, look: &Look, grid: Grid, next: bool) -> Result<wgpu::Texture, Error> {
        let cell = (grid.cell_width, grid.cell_height);
        let drawn = (!look.style.uses_font()).then_some(look.style);
        let wanted = (drawn, look.font.clone(), look.characters.clone(), look.line_height, cell);
        if self.atlas.as_ref() != Some(&wanted) {
            self.renderer.set_atlas(&fonts.atlas(look, cell)?);
            self.atlas = Some(wanted);
        }
        Ok(if next { self.renderer.draw_next(look, grid) } else { self.renderer.draw(look, grid) })
    }
}

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    drawer: Drawer,
    /// Has a small copy of the picture and atlases of its own, so that the cards take nothing from the drawing.
    cards: Renderer,
}

struct Worker {
    fonts: Arc<Fonts>,
    gpu: Option<Gpu>,
    /// As it was read, and how it is turned on the GPU.
    opened: Option<Opened>,
    turn: Turn,
    /// It follows the one drawn last.
    next: bool,
    view: Option<View>,
    recording: Weak<Job>,
    aspect: Aspect,
    looks: Vec<Look>,
    /// The size of a card in pixels.
    card: (u32, u32),
    undrawn: Vec<Look>,
}

impl Worker {
    /// Gives the picture to the GPU as it is turned now.
    fn set_picture(&mut self) {
        let (Some(opened), Some(gpu)) = (&self.opened, &mut self.gpu) else { return };
        gpu.drawer.renderer.set_picture(&turned(&opened.frame, self.turn));
    }

    /// The same for the cards, all of which are to be drawn again.
    fn set_cards(&mut self) {
        let (Some(opened), Some(gpu)) = (&self.opened, &mut self.gpu) else { return };
        gpu.cards.set_picture(&turned(&smaller(&opened.frame, MOST_ON_CARDS), self.turn));
        self.undrawn = self.looks.iter().rev().cloned().collect();
    }

    /// Draws one card, if one is to be drawn: only one, so that the drawing never waits for more.
    fn next_card(&mut self, tell: &impl Fn(Event)) -> bool {
        let Some(look) = self.undrawn.pop() else { return false };
        if let Some(card) = self.draw_card(&look) {
            tell(Event::Card(look, card));
        }
        true
    }

    /// What a job draws with, which is told how.
    fn tools(&self, job: &Job) -> Option<Tools> {
        self.tell_view(job);
        let gpu = self.gpu.as_ref()?;
        Some(Tools { device: gpu.device.clone(), queue: gpu.queue.clone(), fonts: self.fonts.clone() })
    }

    fn tell_view(&self, job: &Job) {
        if let Some(view) = &self.view {
            *job.view.lock().unwrap_or_else(PoisonError::into_inner) = (view.look.clone(), view.turn);
        }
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
        let aspect = self.fonts.aspect(&look).or_else(|_| {
            look.font = Look::default().font;
            self.fonts.aspect(&look)
        });
        let grid = Grid::new(picture, columns.max(1), aspect.ok()?, width);
        gpu.cards.set_atlas(&self.fonts.atlas(&look, (grid.cell_width, grid.cell_height)).ok()?);
        let mut drawn = gpu.cards.draw(&look, grid);
        if look.has_effects() {
            drawn = gpu.cards.shown((drawn.width() / CARD_TIMES, drawn.height() / CARD_TIMES));
        }
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        Some(drawn)
    }

    fn show(&mut self) -> Option<Result<Shown, Failed>> {
        let picture = self.size()?;
        let id = self.opened.as_ref()?.id;
        let view = self.view.as_mut()?;
        let choose = std::mem::take(&mut view.choose_columns);
        let mut view = view.clone();
        let (number, font) = (view.number, view.look.font.clone());
        let failed = move |error| Failed { error, id, view: number, font };
        let aspect = match self.aspect.of(&self.fonts, &view.look) {
            Ok(aspect) => aspect,
            Err(e) => return Some(Err(failed(e))),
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
        let part = |room: u32, size: u32| room as f32 / size as f32;
        let mut size = grid.size();
        let mut scale = match view.cell {
            Some(_) => 1.0,
            None => part(view.stage.0, size.0).min(part(view.stage.1, size.1)).min(1.0),
        };
        let drawer = &mut self.gpu.as_mut()?.drawer;
        let drawn = if view.original {
            Ok(drawer.renderer.original(look, size))
        } else {
            drawer.draw(&self.fonts, look, grid, self.next).map(|drawn| {
                if scale == 1.0 || !look.has_effects() {
                    return drawn;
                }
                size = ((size.0 as f32 * scale).round() as u32, (size.1 as f32 * scale).round() as u32);
                scale = 1.0;
                drawer.renderer.shown(size)
            })
        };
        let original = view.compare.then(|| drawer.renderer.original(look, size));
        // Waiting for the GPU here is what keeps a fast drag from piling up drawings.
        let _ = self.gpu.as_ref()?.device.poll(wgpu::PollType::wait_indefinitely());
        let seconds = self.opened.as_ref()?.seconds;
        Some(drawn.map_err(failed).map(|texture| Shown {
            texture,
            original,
            grid,
            scale,
            fitting_cell: fitting.cell_width,
            font: look.font.clone(),
            stage: view.stage,
            turn: view.turn,
            id,
            seconds,
            view: number,
        }))
    }

    fn copy_text(&mut self) -> Option<Result<(), Error>> {
        // The text is of the characters, also while the original is shown, which it stays.
        let original = std::mem::replace(&mut self.view.as_mut()?.original, false);
        let drawn = self.show();
        if let Some(view) = &mut self.view {
            view.original = original;
        }
        Some(drawn?.map_err(|failed| failed.error).and_then(|_| {
            let text = self.gpu.as_ref().map(|gpu| gpu.drawer.renderer.text()).unwrap_or_default();
            let copied = arboard::Clipboard::new().and_then(|mut clipboard| clipboard.set_text(text));
            copied.map_err(|e| Error { message: "Glyph couldn't copy the text. Try again.", detail: e.to_string() })
        }))
    }

    fn copy_picture(&mut self) -> Option<Result<(), Error>> {
        let grid = |picture: (u32, u32), columns, aspect| {
            let width = picture.0.max(columns * COPIED_CELL).min(MOST_COPIED);
            largest(picture, columns, aspect, (width, MOST_COPIED))
        };
        Some(self.draw(grid)?.and_then(|(drawn, ..)| {
            let Frame { width, height, rgba } = drawn.read();
            let picture = arboard::ImageData { width: width as usize, height: height as usize, bytes: rgba.into() };
            let copied = arboard::Clipboard::new().and_then(|mut clipboard| clipboard.set_image(picture));
            copied.map_err(|e| Error { message: "Glyph couldn't copy the picture. Try again.", detail: e.to_string() })
        }))
    }

    fn export(&mut self, Export { format, size, transparent, .. }: &Export) -> Option<Result<Made, Error>> {
        let drawn = self.draw(|picture, columns, aspect| export::grid(*format, *size, picture, columns, aspect))?;
        Some(drawn.map(|(drawn, look, grid)| match format {
            Format::Html => Made::Text(drawn.html(&look, grid)),
            Format::Text => Made::Text(drawn.text()),
            _ if *transparent => Made::Picture(drawn.read_transparent()),
            _ => Made::Picture(drawn.read()),
        }))
    }

    /// Draws what is shown on a grid made for the size of the picture, the columns and the aspect of a cell.
    fn draw(
        &mut self,
        grid: impl FnOnce((u32, u32), u32, f32) -> Grid,
    ) -> Option<Result<(&Renderer, Look, Grid), Error>> {
        let look = self.view.clone()?.look;
        let picture = self.size()?;
        let aspect = match self.aspect.of(&self.fonts, &look) {
            Ok(aspect) => aspect,
            Err(e) => return Some(Err(e)),
        };
        let drawer = &mut self.gpu.as_mut()?.drawer;
        let grid = grid(picture, look.columns, aspect);
        Some(drawer.draw(&self.fonts, &look, grid, false).map(|_| (&drawer.renderer, look, grid)))
    }

    fn size(&self) -> Option<(u32, u32)> {
        self.opened.as_ref().map(|opened| self.turn.size(opened.size))
    }
}

/// The height of a cell by its width, kept with what it is of: finding it out reads the font file.
#[derive(Default)]
pub struct Aspect(Option<(Font, f32, f32)>);

impl Aspect {
    pub fn of(&mut self, fonts: &Fonts, look: &Look) -> Result<f32, Error> {
        if let Some((font, line_height, aspect)) = &self.0
            && look.style.uses_font()
            && (font, *line_height) == (&look.font, look.line_height)
        {
            return Ok(*aspect);
        }
        let aspect = fonts.aspect(look)?;
        if look.style.uses_font() {
            self.0 = Some((look.font.clone(), look.line_height, aspect));
        }
        Ok(aspect)
    }
}

pub fn turned(frame: &Frame, turn: Turn) -> Cow<'_, Frame> {
    if turn == Turn::default() {
        return Cow::Borrowed(frame);
    }
    let [left, top, wide, high] = <[u32; 4]>::from(turn.crop.pixels((frame.width, frame.height))).map(|v| v as usize);
    let from = (wide, high);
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
            rgba.extend_from_slice(&pixels[(top + y) * frame.width as usize + left + x]);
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
pub fn largest(picture: (u32, u32), columns: u32, aspect: f32, room: (u32, u32)) -> Grid {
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
    use crate::crop::Crop;

    #[test]
    fn a_picture_turns_and_shrinks() {
        let frame =
            |width, height, values: &[u8]| Frame { width, height, rgba: values.iter().flat_map(|v| [*v; 4]).collect() };
        let picture = frame(3, 2, &[1, 2, 3, 4, 5, 6]);
        let turn = |quarters, flipped| turned(&picture, Turn { quarters, flipped, ..Turn::default() }).into_owned();
        assert_eq!(turn(1, false), frame(2, 3, &[4, 1, 5, 2, 6, 3]));
        assert_eq!(turn(2, false), frame(3, 2, &[6, 5, 4, 3, 2, 1]));
        assert_eq!(turn(3, false), frame(2, 3, &[3, 6, 2, 5, 1, 4]));
        assert_eq!(turn(1, true), frame(2, 3, &[1, 4, 2, 5, 3, 6]));
        // 2 3 over 5 6.
        let crop = Crop { left: 1.0 / 3.0, ..Crop::default() };
        let cut = |quarters, flipped| Turn { crop, quarters, flipped };
        assert_eq!(*turned(&picture, cut(0, false)), frame(2, 2, &[2, 3, 5, 6]));
        assert_eq!(*turned(&picture, cut(1, true)), frame(2, 2, &[2, 5, 3, 6]));
        assert_eq!(cut(1, true).size((300, 100)), (100, 200), "of a video that is read smaller");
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
