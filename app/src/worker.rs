//! The one thread that has the fonts and the GPU's side of a drawing. The window sends it commands and never waits.

use std::{
    path::PathBuf,
    sync::mpsc::{Receiver, Sender, channel},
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

/// The longest side of a picture and of an exported drawing.
pub const MOST: u32 = 8192;
/// Pixels across from which a picture reads as characters, and the columns that are plenty.
const READABLE_CELL: u32 = 4;
const READABLE_COLUMNS: u32 = 160;
const FEWEST_COLUMNS: u32 = 40;
/// Pixels across for a character in an exported drawing, at least.
const EXPORTED_CELL: u32 = 12;

pub enum Command {
    Gpu(wgpu::Device, wgpu::Queue),
    Picture(Frame),
    View(View),
    Copy,
    Export(PathBuf),
}

#[derive(Clone)]
pub struct View {
    pub look: Look,
    /// Pixels of the screen.
    pub stage: (u32, u32),
    /// Pixels across for a character, or as many as fit.
    pub cell: Option<u32>,
    /// Not more columns than can be read, and at most `READABLE_COLUMNS`.
    pub choose_columns: bool,
    pub original: bool,
}

pub struct Shown {
    pub texture: wgpu::Texture,
    pub grid: Grid,
    /// Below 1 where not even characters one pixel wide fit.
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
    Copied(Result<(), Error>),
    Exported(PathBuf, Result<(), Error>),
}

pub fn start(tell: impl Fn(Event) + Clone + Send + 'static) -> Sender<Command> {
    let (sender, commands) = channel();
    std::thread::spawn(move || run(&commands, tell));
    sender
}

fn run(commands: &Receiver<Command>, tell: impl Fn(Event) + Clone + Send + 'static) {
    let fonts = Fonts::load();
    tell(Event::Fonts(fonts.names()));
    let mut worker = Worker { fonts, gpu: None, picture: None, view: None, atlas: None, aspect: None };
    while let Ok(first) = commands.recv() {
        // Of several views that came in the meantime only the last is drawn.
        let mut stale = false;
        for command in std::iter::once(first).chain(commands.try_iter()) {
            match command {
                Command::Gpu(device, queue) => {
                    let mut renderer = Renderer::new(&device, &queue);
                    if let Some(picture) = &worker.picture {
                        renderer.set_picture(picture);
                    }
                    worker.gpu = Some((device, renderer));
                    worker.atlas = None;
                    stale = true;
                }
                Command::Picture(frame) => {
                    if let Some((_, renderer)) = &mut worker.gpu {
                        renderer.set_picture(&frame);
                    }
                    worker.picture = Some(frame);
                    stale = true;
                }
                Command::View(view) => {
                    worker.view = Some(view);
                    stale = true;
                }
                Command::Copy => {
                    if let Some(copied) = worker.copy() {
                        tell(Event::Copied(copied));
                    }
                }
                Command::Export(path) => match worker.export() {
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

struct Worker {
    fonts: Fonts,
    gpu: Option<(wgpu::Device, Renderer)>,
    picture: Option<Frame>,
    view: Option<View>,
    /// What the renderer's atlas is of.
    atlas: Option<(Font, String, f32, (u32, u32))>,
    /// The last height of a cell by its width, and what it is of.
    aspect: Option<(Font, f32, f32)>,
}

impl Worker {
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
            None => fitting,
        };
        let drawn = if view.original {
            self.gpu.as_ref().map(|(_, renderer)| Ok(renderer.original(look, grid.size())))?
        } else {
            self.draw(look, grid)?
        };
        // Waiting for the GPU here is what keeps a fast drag from piling up drawings.
        let _ = self.gpu.as_ref()?.0.poll(wgpu::PollType::wait_indefinitely());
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

    fn copy(&mut self) -> Option<Result<(), Error>> {
        self.view.as_mut()?.original = false;
        Some(self.show()?.and_then(|_| {
            let text = self.gpu.as_ref().map(|(_, renderer)| renderer.text()).unwrap_or_default();
            let copied = arboard::Clipboard::new().and_then(|mut clipboard| clipboard.set_text(text));
            copied.map_err(|e| Error { message: "Glyph couldn't copy the text. Try again.", detail: e.to_string() })
        }))
    }

    fn export(&mut self) -> Option<Result<Frame, Error>> {
        let look = self.view.clone()?.look;
        let picture = self.size()?;
        let width = picture.0.max(look.columns * EXPORTED_CELL).min(MOST);
        let aspect = match self.aspect(&look) {
            Ok(aspect) => aspect,
            Err(e) => return Some(Err(e)),
        };
        let drawn = self.draw(&look, largest(picture, look.columns, aspect, (width, MOST)))?;
        let (_, renderer) = self.gpu.as_ref()?;
        Some(drawn.map(|_| renderer.read()))
    }

    fn size(&self) -> Option<(u32, u32)> {
        self.picture.as_ref().map(|picture| (picture.width, picture.height))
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
        let (_, renderer) = self.gpu.as_mut()?;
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

/// As many columns as still have readable cells when the whole picture is on the stage.
fn readable_columns(picture: (u32, u32), aspect: f32, stage: (u32, u32)) -> u32 {
    let readable = |columns: &u32| largest(picture, *columns, aspect, stage).cell_width >= READABLE_CELL;
    (FEWEST_COLUMNS..=READABLE_COLUMNS).rev().find(readable).unwrap_or(FEWEST_COLUMNS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_largest_grid_lies_within_the_room() {
        let wide = largest((1920, 1080), 160, 2.0, (1930, 2000));
        assert_eq!(wide.size(), (1920, 1080));
        let tall = largest((1000, 2000), 100, 2.0, (1930, 1000));
        assert_eq!(tall.size(), (500, 1000));
        assert_eq!(largest((1, 5000), 40, 2.0, (100, 100)).cell_width, 1);
        assert_eq!(readable_columns((1000, 1000), 2.0, (2000, 400)), 100);
        assert_eq!(readable_columns((1000, 1000), 2.0, (2000, 2000)), 160);
        assert_eq!(readable_columns((1, 5000), 2.0, (100, 100)), 40);
    }
}
