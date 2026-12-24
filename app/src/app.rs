//! Between the window and the worker: what the controls say becomes a `View`, and what comes back is shown.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        mpsc::{Sender, channel},
    },
};

use engine::{
    grid::Grid,
    look::{Font, Ink, Look, Style},
    media::read_picture,
};
use slint::{Color, ComponentHandle, Global, Image, ModelRc, SharedString, VecModel, wgpu_30::wgpu};

use crate::{
    MainWindow, MenuRow, Studio,
    worker::{self, Command, Event, MOST, Shown, View},
};

/// Pixels across for a character that is easy to read, and the most there is any use for.
const CLOSE_UP: u32 = 10;
const CLOSEST: u32 = 48;

/// Lives on the window's thread; the others only pass it on, back to that thread.
pub struct App {
    window: slint::Weak<MainWindow>,
    commands: Sender<Command>,
    state: Mutex<State>,
}

struct State {
    font: Font,
    /// The last one that could be drawn with.
    good_font: Font,
    names: Vec<String>,
    /// Files opened so far: only the last one may still be shown.
    opened: u64,
    file: PathBuf,
    /// Pixels across for a character, or as many as fit.
    cell: Option<u32>,
    /// Where the middle goes once a drawing with these cells is there.
    centre: Option<(u32, f32, f32)>,
    /// The stage of the last view, and whether the columns wait to be chosen for it.
    stage: (u32, u32),
    choose_columns: bool,
    grid: Option<Grid>,
    fitting_cell: u32,
    /// The last error of a drawing, said only once.
    failed: Option<&'static str>,
}

impl App {
    pub fn new(window: &MainWindow) -> Arc<Self> {
        let (events, received) = channel::<Event>();
        let commands = worker::start(move |event| {
            // Fails only when the window is gone.
            let _ = events.send(event);
        });
        let font = Look::default().font;
        let app = Arc::new(Self {
            window: window.as_weak(),
            commands,
            state: Mutex::new(State {
                good_font: font.clone(),
                font,
                names: Vec::new(),
                opened: 0,
                file: PathBuf::new(),
                cell: None,
                centre: None,
                stage: (0, 0),
                choose_columns: true,
                grid: None,
                fitting_cell: 1,
                failed: None,
            }),
        });
        let to = app.clone();
        std::thread::spawn(move || {
            for event in received {
                let app = to.clone();
                if slint::invoke_from_event_loop(move || app.event(event)).is_err() {
                    return;
                }
            }
        });
        app.name_font();
        app
    }

    pub fn gpu(&self, device: &wgpu::Device, queue: &wgpu::Queue) {
        self.send(Command::Gpu(device.clone(), queue.clone()));
    }

    pub fn open(self: &Arc<Self>, path: PathBuf) {
        let ticket = {
            let mut state = self.state();
            state.opened += 1;
            state.opened
        };
        self.with(|studio| studio.set_opening(name(&path)));
        let app = self.clone();
        std::thread::spawn(move || {
            let read = read_picture(&path, MOST);
            let _ = slint::invoke_from_event_loop(move || {
                if app.state().opened != ticket {
                    return;
                }
                app.with(|studio| studio.set_opening(SharedString::new()));
                match read {
                    Ok(frame) => {
                        app.send(Command::Picture(frame));
                        app.show_file(path);
                    }
                    Err(e) => app.fail(&e),
                }
            });
        });
    }

    fn show_file(&self, path: PathBuf) {
        self.with(|studio| {
            studio.set_name(name(&path));
            studio.set_original(false);
            studio.set_close_up(false);
            studio.set_centre_x(0.5);
            studio.set_centre_y(0.5);
            studio.set_open(true);
        });
        {
            let mut state = self.state();
            state.file = path;
            state.choose_columns = true;
        }
        self.edited();
    }

    /// Something in the window changed: draws it, if there is a picture and a stage for it.
    pub fn edited(&self) {
        self.with(|studio| {
            let stage = (studio.get_stage_width().max(0) as u32, studio.get_stage_height().max(0) as u32);
            if !studio.get_open() || stage.0 == 0 || stage.1 == 0 {
                return;
            }
            let view = {
                let mut state = self.state();
                state.cell = match (studio.get_close_up(), state.cell) {
                    (false, _) => None,
                    (true, None) => Some((state.fitting_cell * 2).clamp(CLOSE_UP, CLOSEST)),
                    (true, cell) => cell,
                };
                state.choose_columns |= state.stage != stage;
                state.stage = stage;
                View {
                    choose_columns: state.choose_columns && state.cell.is_none() && !studio.get_columns_chosen(),
                    look: look(studio, state.font.clone()),
                    stage,
                    cell: state.cell,
                    original: studio.get_original(),
                }
            };
            self.send(Command::View(view));
        });
    }

    /// Nearer or further, with what is at this pixel of the stage staying there.
    pub fn zoom(&self, step: i32, x: f32, y: f32) {
        self.with(|studio| {
            {
                let mut state = self.state();
                let Some(grid) = state.grid else { return };
                let cell = state.cell.unwrap_or(state.fitting_cell);
                let by = (cell / 5).max(1);
                let next = if step > 0 { (cell + by).min(CLOSEST) } else { cell - by.min(cell) };
                if next <= state.fitting_cell {
                    state.cell = None;
                    state.centre = None;
                } else {
                    let (width, height) = grid.size();
                    let scale = studio.get_scale();
                    let grown = next as f32 / grid.cell_width as f32;
                    let middle = |at: f32, room: i32, size: u32, centre: f32| {
                        let (room, size) = (room as f32, size as f32);
                        let shown = size * scale;
                        let left = if shown <= room {
                            (room - shown) / 2.0
                        } else {
                            (room / 2.0 - centre * shown).clamp(room - shown, 0.0)
                        };
                        ((at - left) / shown).clamp(0.0, 1.0) + (room / 2.0 - at) / (size * grown)
                    };
                    state.centre = Some((
                        next,
                        middle(x, studio.get_stage_width(), width, studio.get_centre_x()),
                        middle(y, studio.get_stage_height(), height, studio.get_centre_y()),
                    ));
                    state.cell = Some(next);
                }
                studio.set_close_up(state.cell.is_some());
            }
            self.edited();
        });
    }

    pub fn pick_font(&self, i: usize) {
        {
            let mut state = self.state();
            // The first row is the heading, and there is another one after the bundled fonts.
            let row = i - 1 - usize::from(i > BUNDLED);
            let Some(name) = state.names.get(row).cloned() else { return };
            state.font = Font::Named(name);
        }
        self.font_changed();
    }

    pub fn open_font(&self, path: PathBuf) {
        self.state().font = Font::File(path);
        self.font_changed();
    }

    fn font_changed(&self) {
        self.name_font();
        self.edited();
    }

    /// Writes the name of the font, and the menu with it ticked.
    fn name_font(&self) {
        self.with(|studio| {
            let state = self.state();
            let chosen = match &state.font {
                Font::Named(name) => name.into(),
                Font::File(path) => name(path),
            };
            let heading = |text: &str| MenuRow { text: text.into(), heading: true, ..Default::default() };
            let mut rows: Vec<MenuRow> = state
                .names
                .iter()
                .map(|name| MenuRow {
                    checked: state.font == Font::Named(name.clone()),
                    text: name.into(),
                    ..Default::default()
                })
                .collect();
            if rows.len() > BUNDLED {
                rows.insert(BUNDLED, heading("On this PC"));
            }
            rows.insert(0, heading("With Glyph"));
            studio.set_font_row(rows.iter().position(|row| row.checked).map_or(-1, |i| i as i32));
            studio.set_font(chosen);
            studio.set_fonts(ModelRc::new(VecModel::from(rows)));
        });
    }

    pub fn copy(&self) {
        self.with(|studio| {
            if studio.get_open() {
                self.send(Command::Copy);
            }
        });
    }

    /// The name to propose for the exported file, if there is something to export now.
    pub fn export_name(&self) -> Option<(PathBuf, String)> {
        let window = self.window.upgrade()?;
        let studio = Studio::get(&window);
        let file = self.state().file.clone();
        let stem = file.file_stem()?.to_string_lossy().into_owned();
        (studio.get_open() && !studio.get_exporting())
            .then(|| (file.parent().map(Path::to_path_buf).unwrap_or_default(), format!("{stem} glyph.png")))
    }

    pub fn export(&self, path: PathBuf) {
        self.with(|studio| studio.set_exporting(true));
        self.send(Command::Export(path));
    }

    fn event(&self, event: Event) {
        match event {
            Event::Fonts(names) => {
                self.state().names = names;
                self.name_font();
            }
            Event::Shown(shown) => self.show(shown),
            Event::NotShown(e) => {
                let back = {
                    let mut state = self.state();
                    if state.failed.replace(e.message) != Some(e.message) || state.font != state.good_font {
                        self.fail(&e);
                    }
                    let back = state.font != state.good_font;
                    state.font = state.good_font.clone();
                    back
                };
                if back {
                    self.font_changed();
                }
            }
            Event::Copied(Ok(())) => self.with(|studio| studio.invoke_say("Copied the text".into())),
            Event::Copied(Err(e)) => self.fail(&e),
            Event::Exported(path, written) => {
                self.with(|studio| studio.set_exporting(false));
                match written {
                    Ok(()) => self.with(|studio| studio.invoke_say(format!("Saved {}", name(&path)).into())),
                    Err(e) => self.fail(&e),
                }
            }
        }
    }

    fn show(&self, shown: Shown) {
        let Shown { texture, grid, scale, fitting_cell, font, stage } = shown;
        let Ok(drawing) = Image::try_from(texture) else { return };
        self.with(|studio| {
            let mut state = self.state();
            studio.set_drawing(drawing);
            studio.set_scale(scale);
            studio.set_line(format!("{} by {} characters", grid.columns, grid.rows).into());
            if let Some((_, x, y)) = state.centre.take_if(|(cell, ..)| *cell == grid.cell_width) {
                studio.set_centre_x(x);
                studio.set_centre_y(y);
            }
            if state.stage == stage && state.choose_columns {
                state.choose_columns = false;
                if !studio.get_columns_chosen() {
                    studio.set_columns(grid.columns as f32);
                }
            }
            state.grid = Some(grid);
            state.fitting_cell = fitting_cell;
            state.good_font = font;
            state.failed = None;
        });
    }

    fn fail(&self, error: &engine::Error) {
        eprintln!("{error} ({})", error.detail);
        self.with(|studio| studio.invoke_fail(error.message.into()));
    }

    fn with(&self, f: impl FnOnce(&Studio)) {
        if let Some(window) = self.window.upgrade() {
            f(&Studio::get(&window));
        }
    }

    fn send(&self, command: Command) {
        // The worker ends only with the app.
        let _ = self.commands.send(command);
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Fonts that come with the app; `Fonts::names` has them first.
const BUNDLED: usize = 5;

fn name(path: &Path) -> SharedString {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().as_ref().into()
}

fn look(studio: &Studio, font: Font) -> Look {
    let rgb = |colour: Color| [colour.red(), colour.green(), colour.blue()];
    let own = studio.get_own();
    let characters = match studio.get_characters() {
        1 => " .:-=+*#%@",
        2 => " .-+#",
        3 => " 0123456789",
        4 => " 01",
        // Nothing typed yet is no error.
        5 if !own.trim().is_empty() => own.as_str(),
        _ => "",
    };
    let all = Look::default().characters;
    Look {
        columns: studio.get_columns().round() as u32,
        style: match studio.get_style() {
            0 => Style::Shape,
            1 => Style::Shading,
            _ => Style::Edges,
        },
        font,
        characters: if characters.is_empty() { all } else { characters.into() },
        line_height: studio.get_line_height(),
        exposure: studio.get_exposure(),
        contrast: studio.get_contrast(),
        gamma: studio.get_gamma(),
        invert: studio.get_invert(),
        ink: if studio.get_one_colour() { Ink::One(rgb(studio.get_ink())) } else { Ink::Picture },
        ground: rgb(studio.get_ground()),
    }
}
