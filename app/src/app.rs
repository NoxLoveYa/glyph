//! Between the window and the worker: what the controls say becomes a `View`, and what comes back is shown.

use std::{
    cell::OnceCell,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        mpsc::{Sender, channel},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use engine::{
    Error, Frame,
    grid::Grid,
    look::{Font, Ink, Look, Style},
    media::{Cancellers, Media, Program, Video, program, read_picture, read_picture_with},
    palettes::PALETTES,
};
use slint::{
    Color, ComponentHandle, Global, Image, LogicalSize, Model, ModelRc, PhysicalPosition, PhysicalSize, Rgba8Pixel,
    SharedPixelBuffer, SharedString, VecModel, wgpu_30::wgpu, winit_030::WinitWindowAccessor,
};

use crate::{
    Ffmpeg, FontRow, Frame as WindowFrame, MainWindow, MenuRow, Studio, Tile,
    crop::Crop,
    licences,
    looks::{self, SETS},
    save,
    settings::{History, Settings, Turn},
    store::{self, Left, Listed, MOST_RECENT, Named, Place, Theme, Trouble},
    worker::{self, Command, Event, Failed, MOST, Opened, Shown, View, smaller},
};
use video::{Found, Moving, card, look_at};

mod crop;
mod export;
mod video;

/// How many drawings the window got, for `shots.rs`.
#[cfg(debug_assertions)]
pub static SHOWN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Pixels across for a character that is easy to read, and the most there is any use for.
const CLOSE_UP: u32 = 10;
const CLOSEST: u32 = 48;
/// Fonts that come with the app; `Fonts::names` has them first.
const BUNDLED: usize = 5;
/// The longest side of the picture on the card of a recent file.
const RECENT_SIDE: u32 = 400;
/// The empty edge around a picture that is cropped, as a part of the lower side of the stage: room to grab the frame.
const CROP_EDGE: u32 = 24;
/// `Studio.ink-kind` for a palette.
const PALETTE: i32 = 2;
const TWICE: Duration = Duration::from_millis(400);
const SETTINGS: &str = "settings.json";
const LOOKS: &str = "looks.json";

thread_local! {
    /// Not in `App`, which other threads pass on.
    static KIT: OnceCell<nuk::Kit> = const { OnceCell::new() };
}

/// Lives on the window's thread; the others only pass it on, back to that thread.
pub struct App {
    window: slint::Weak<MainWindow>,
    commands: Sender<Command>,
    state: Mutex<State>,
}

struct State {
    /// Where things are remembered, if anywhere.
    folder: Option<PathBuf>,
    /// The settings in it are those of the start: `history` has the present ones.
    left: Left,
    /// What was done to its lists since it was last written.
    listed: Vec<Listed>,
    /// The settings can't be read, so they must not be written.
    shut: bool,
    /// Another window held them at the start: the first save that gets them reads them too.
    unread: bool,
    /// Where the window opened, noted while the stored place was not read.
    opened_at: Option<Place>,
    /// The stored place was read late and the window has not got it yet.
    unplaced: bool,
    /// Whether videos loop was chosen in this window.
    looping_chosen: bool,
    /// The last save failed, which was said.
    unsaved: bool,
    save_due: bool,
    history: History,
    /// The size of the picture as it was opened.
    size: (u32, u32),
    /// The user's own come first.
    looks: Vec<Named>,
    /// Their file could not be read at the start: it is read again with the settings.
    looks_unread: bool,
    /// The id of the look the dialog for a name is open for; 0 for a new one.
    renaming: u64,
    /// The size of their cards in pixels.
    card: (u32, u32),
    /// No control keeps it.
    font: Font,
    /// A palette brings its ground, and whether light and dark are swapped for it. These wait on the other side: those from
    /// before the palette while there is one, and those of the palette chosen last while there is none.
    other_ground: (Color, bool),
    /// The last font that could be drawn with.
    good_font: Font,
    turn: Turn,
    /// While it is chosen: on the picture as it is turned, and where it was when it was grabbed.
    crop: Crop,
    crop_held: Crop,
    names: Vec<String>,
    /// The font of each row of the list; a heading has none.
    font_rows: Vec<Option<Font>>,
    /// The slider pressed last.
    pressed: Option<(SharedString, Instant)>,
    /// Pictures opened so far: only the last one may still be shown. And the one that is.
    opened: u64,
    shown: u64,
    /// What the last one runs, while it is being opened.
    pending: Cancellers,
    moving: Moving,
    /// Has no folder if it was pasted.
    file: PathBuf,
    /// Pixels across for a character, or as many as fit.
    cell: Option<u32>,
    /// Where the middle goes once a drawing with these cells is there.
    centre: Option<(u32, f32, f32)>,
    /// The stage of the last view, and whether the columns wait to be chosen for it.
    stage: (u32, u32),
    choose_columns: bool,
    /// They were asked for, so close up as well, and only a drawing of this view or a later one answers.
    asked: Option<u64>,
    /// Whether they were chosen by hand when the last view was sent.
    chosen: bool,
    /// The number of that view.
    views: u64,
    /// What it was of: the source, how it is turned and whether it is cropped. Drawings from before the view `since`,
    /// the first that had this, are of something else.
    sent: (u64, Turn, bool),
    since: u64,
    /// The view of the newest drawing that was shown.
    drawn: u64,
    grid: Option<Grid>,
    fitting_cell: u32,
    /// The last error of a drawing, said only once.
    failed: Option<&'static str>,
    /// FFmpeg has not answered yet.
    asking_ffmpeg: bool,
}

impl App {
    pub fn new(window: &MainWindow, kit: &nuk::Kit) -> Arc<Self> {
        let _ = KIT.with(|slot| slot.set(kit.clone()));
        let (events, received) = channel::<Event>();
        let commands = worker::start(move |event| {
            // Fails only when the window is gone.
            let _ = events.send(event);
        });
        let folder = store::folder();
        let (mut shut, mut unread) = (false, false);
        let left: Left = read(folder.as_deref(), SETTINGS, "settings").unwrap_or_else(|e| {
            unread = e.kind() == std::io::ErrorKind::WouldBlock;
            shut = !unread;
            Left::default()
        });
        let own = read::<Vec<Named>>(folder.as_deref(), LOOKS, "looks");
        let looks_unread = own.is_err();
        let own = own.unwrap_or_default();
        let app = Arc::new(Self {
            window: window.as_weak(),
            commands,
            state: Mutex::new(State {
                folder,
                shut,
                unread,
                opened_at: None,
                unplaced: false,
                looping_chosen: false,
                looks_unread,
                renaming: 0,
                unsaved: false,
                save_due: false,
                history: History::new(left.settings.clone()),
                size: (1, 1),
                looks: own.into_iter().chain(looks::built_in()).collect(),
                card: (0, 0),
                font: left.settings.look.font.clone(),
                other_ground: (rgb(PALETTES[0].ground), PALETTES[0].light),
                good_font: Look::default().font,
                turn: Turn::default(),
                crop: Crop::default(),
                crop_held: Crop::default(),
                names: Vec::new(),
                font_rows: Vec::new(),
                pressed: None,
                opened: 0,
                shown: 0,
                pending: Cancellers::default(),
                moving: Moving::default(),
                file: PathBuf::new(),
                cell: None,
                centre: None,
                stage: (0, 0),
                choose_columns: true,
                asked: None,
                chosen: false,
                views: 0,
                sent: Default::default(),
                since: 0,
                drawn: 0,
                listed: Vec::new(),
                grid: None,
                fitting_cell: 1,
                failed: None,
                asking_ffmpeg: false,
                left,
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
        app.show_theme();
        app.with(|studio| studio.set_version(env!("CARGO_PKG_VERSION").into()));
        let settings = app.state().left.settings.clone();
        app.with(|studio| show_palette(studio, &PALETTES[0].ink(), PALETTES[0].ground));
        app.write(&settings);
        app.list_fonts();
        app.list_looks();
        app.settled("");
        app.list_recents(Vec::new());
        app.read_recents();
        app
    }

    pub fn gpu(&self, device: &wgpu::Device, queue: &wgpu::Queue) {
        self.send(Command::Gpu(device.clone(), queue.clone()));
    }

    // The picture.

    pub fn open(self: &Arc<Self>, path: PathBuf) {
        let path = std::path::absolute(&path).unwrap_or(path);
        let shown = name(&path);
        self.read(&shown, move |cancel| look_at(path, cancel));
    }

    pub fn open_recent(self: &Arc<Self>, i: usize) {
        self.with(|studio| {
            if let Some(tile) = studio.get_recents().row_data(i) {
                self.open(tile.path.as_str().into());
            }
        });
    }

    /// A picture on the clipboard, or a file that was copied.
    pub fn paste(self: &Arc<Self>) {
        self.read("the pasted picture", |cancel| {
            let nothing = |e: arboard::Error| Error {
                message: "There is no picture to paste. Copy a picture or its file first.",
                detail: e.to_string(),
            };
            let mut clipboard = arboard::Clipboard::new().map_err(nothing)?;
            if let Some(path) = clipboard.get().file_list().ok().and_then(|files| files.into_iter().next()) {
                return look_at(path, cancel);
            }
            let picture = clipboard.get_image().map_err(nothing)?;
            let mut rgba = picture.bytes.into_owned();
            // Some apps leave the fourth byte empty.
            if rgba.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 0) {
                rgba.as_chunks_mut::<4>().0.iter_mut().for_each(|pixel| pixel[3] = 255);
            }
            let frame = Frame { width: picture.width as u32, height: picture.height as u32, rgba };
            Ok(("Pasted picture".into(), Found::Picture(smaller(&frame, MOST).into_owned())))
        });
    }

    fn read(
        self: &Arc<Self>,
        shown: &str,
        read: impl FnOnce(&Cancellers) -> Result<(PathBuf, Found), Error> + Send + 'static,
    ) {
        let (ticket, cancel) = self.give_up_opening();
        self.with(|studio| studio.set_opening(shown.into()));
        let app = self.clone();
        std::thread::spawn(move || {
            let read = read(&cancel);
            let _ = slint::invoke_from_event_loop(move || {
                if app.state().opened != ticket {
                    return;
                }
                // It is what is shown from now on: opening something else must not end it.
                app.state().pending = Cancellers::default();
                app.with(|studio| studio.set_opening(SharedString::new()));
                match read {
                    Ok((_, Found::Cameras(lenses))) => app.choose_camera(lenses),
                    Ok((path, found)) => app.show_found(ticket, path, found),
                    Err(e) => fail(&e),
                }
            });
        });
    }

    /// What is still being opened is not wanted any more, and no camera is to come on for it. The number and the
    /// canceller of what may be opened in its place.
    fn give_up_opening(&self) -> (u64, Cancellers) {
        let cancel = Cancellers::default();
        let (ticket, before) = {
            let mut state = self.state();
            state.opened += 1;
            (state.opened, std::mem::replace(&mut state.pending, cancel.clone()))
        };
        // Not under the lock: it waits for FFmpeg to end.
        before.cancel();
        self.with(|studio| studio.set_opening(SharedString::new()));
        (ticket, cancel)
    }

    fn show_found(self: &Arc<Self>, id: u64, path: PathBuf, mut found: Found) {
        let (frame, size, turn) = match &mut found {
            Found::Video(reel, frame) => {
                (std::mem::take(frame), (reel.clip().width, reel.clip().height), Turn::default())
            }
            // People know themselves from the mirror.
            Found::Camera(.., frame) => {
                let size = (frame.width, frame.height);
                (std::mem::take(frame), size, Turn { flipped: true, ..Turn::default() })
            }
            Found::Picture(frame) => {
                let size = (frame.width, frame.height);
                (std::mem::take(frame), size, Turn::default())
            }
            Found::Cameras(_) => return,
        };
        self.state().shown = id;
        self.send(Command::Open(Opened { id, frame: Arc::new(frame), seconds: 0.0, size, turn }));
        let kind = self.set_moving(id, found);
        self.with(|studio| {
            studio.set_kind(kind);
            studio.set_name(name(&path));
            studio.set_original(false);
            studio.set_compare(false);
            studio.set_cropping(false);
            studio.set_close_up(false);
            studio.set_centre_x(0.5);
            studio.set_centre_y(0.5);
            studio.set_open(true);
        });
        {
            let mut state = self.state();
            state.choose_columns = true;
            state.turn = turn;
            state.size = size;
            state.history.forget_turns(turn);
            if let Some(folder) = path.parent().filter(|folder| !folder.as_os_str().is_empty()) {
                state.left.folder = Some(folder.into());
                state.list(Listed::Recent(path.clone()));
            }
            state.file = path.clone();
        }
        if path.is_absolute() {
            let mut tiles = self.recents();
            tiles.retain(|tile| Path::new(&tile.path) != path);
            tiles.insert(0, recent(&path));
            tiles.truncate(MOST_RECENT);
            self.list_recents(tiles);
            let app = self.clone();
            std::thread::spawn(move || app.draw_recent(path));
        }
        self.changed();
        self.edited();
    }

    pub fn turn(&self, how: i32) {
        {
            let mut state = self.state();
            state.turn = match how {
                0 => state.turn.quarter(false),
                1 => state.turn.quarter(true),
                _ => Turn { flipped: !state.turn.flipped, ..state.turn },
            };
            state.choose_columns = true;
        }
        self.edited();
        self.settled("");
    }

    // The settings.

    /// Something in the window changed: draws it, if there is a picture and a stage for it.
    pub fn edited(&self) {
        self.with(|studio| {
            self.mark_look(studio);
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
                // The full screen shows the same drawing, only larger.
                state.choose_columns |= state.stage != stage && !studio.get_full();
                state.stage = stage;
                let chosen = studio.get_columns_chosen();
                // The reset of the dial.
                if state.chosen && !chosen {
                    state.ask_columns();
                }
                state.chosen = chosen;
                state.views += 1;
                let number = state.views;
                let sent = (state.shown, state.turn, studio.get_cropping());
                if sent != state.sent {
                    (state.sent, state.since) = (sent, number);
                }
                let mut look = look(studio, &state.font);
                look.columns = studio.get_columns().round() as u32;
                if studio.get_cropping() {
                    let edge = 2 * (stage.0.min(stage.1) / CROP_EDGE);
                    View {
                        choose_columns: false,
                        look,
                        stage: (stage.0 - edge, stage.1 - edge),
                        cell: None,
                        original: true,
                        compare: false,
                        turn: state.turn.whole(),
                        number,
                    }
                } else {
                    View {
                        choose_columns: state.choose_columns
                            && (state.cell.is_none() || state.asked.is_some())
                            && !chosen,
                        look,
                        stage,
                        cell: state.cell,
                        original: studio.get_original() || studio.get_peek(),
                        compare: studio.get_compare(),
                        turn: state.turn,
                        number,
                    }
                }
            };
            self.send(Command::View(view));
        });
    }

    /// A change is complete: from here it can be undone.
    pub fn settled(&self, control: &str) {
        self.with(|studio| {
            let mut state = self.state();
            let now = Settings { look: look(studio, &state.font), turn: state.turn };
            state.history.step(now, control, Instant::now());
        });
        self.changed();
    }

    /// Something that is remembered changed.
    fn changed(&self) {
        self.mark_history();
        self.with(|studio| self.mark_look(studio));
        self.save_soon();
    }

    pub fn undo(&self) {
        let before = self.history_ways().0.then(|| self.state().history.undo().cloned()).flatten();
        self.go_to(before);
    }

    pub fn redo(&self) {
        let after = self.history_ways().1.then(|| self.state().history.redo().cloned()).flatten();
        self.go_to(after);
    }

    /// Whether undo and redo may go a step. A recording keeps its crop and turn, so not to one that has others.
    fn history_ways(&self) -> (bool, bool) {
        let recording = self.window.upgrade().is_some_and(|window| Studio::get(&window).get_recording());
        self.state().history.can(recording)
    }

    /// Shows it on their buttons.
    fn mark_history(&self) {
        let (undo, redo) = self.history_ways();
        self.with(|studio| {
            studio.set_can_undo(undo);
            studio.set_can_redo(redo);
        });
    }

    fn go_to(&self, settings: Option<Settings>) {
        if let Some(settings) = settings {
            self.write(&settings);
            self.changed();
        }
    }

    /// Sets every control.
    fn write(&self, Settings { look, turn }: &Settings) {
        self.with(|studio| {
            {
                let mut state = self.state();
                state.font = look.font.clone();
                state.turn = *turn;
                state.ask_columns();
            }
            studio.set_columns_chosen(look.columns != 0);
            if look.columns != 0 {
                studio.set_columns(look.columns as f32);
            }
            studio.set_style(match look.style {
                Style::Shape => 0,
                Style::Shading => 1,
                Style::Edges => 2,
                Style::Dots => 3,
                Style::Blocks => 4,
            });
            let set = SETS.iter().position(|set| *set == look.characters);
            studio.set_characters(set.unwrap_or(SETS.len()) as i32);
            if set.is_none() {
                studio.set_own(look.characters.as_str().into());
            }
            studio.set_line_height(look.line_height);
            studio.set_exposure(look.exposure);
            studio.set_contrast(look.contrast);
            studio.set_gamma(look.gamma);
            studio.set_dithering(look.dithering);
            let kind = match &look.ink {
                Ink::Picture => 0,
                Ink::One(ink) => {
                    studio.set_ink(rgb(*ink));
                    1
                }
                Ink::Scale(_) | Ink::Nearest(_) => {
                    show_palette(studio, &look.ink, look.ground);
                    PALETTE
                }
            };
            self.set_ink_kind(studio, kind);
            studio.set_invert(look.invert);
            studio.set_ground(rgb(look.ground));
            studio.set_glow(look.glow);
            studio.set_scanlines(look.scanlines);
            studio.set_grain(look.grain);
            studio.set_shift(look.shift);
        });
        self.mark_font();
        self.edited();
    }

    /// A palette and what is no palette each keep a ground of their own, so that going back leaves nothing unreadable.
    fn set_ink_kind(&self, studio: &Studio, kind: i32) {
        if (studio.get_ink_kind() == PALETTE) != (kind == PALETTE) {
            let now = (studio.get_ground(), studio.get_invert());
            let (ground, invert) = std::mem::replace(&mut self.state().other_ground, now);
            studio.set_ground(ground);
            studio.set_invert(invert);
        }
        studio.set_ink_kind(kind);
    }

    pub fn pick_ink(&self, kind: i32) {
        self.with(|studio| {
            self.set_ink_kind(studio, kind);
            let bright = |c: Color| {
                (2126 * u32::from(c.red()) + 7152 * u32::from(c.green()) + 722 * u32::from(c.blue())) / 10000
            };
            let ground = bright(studio.get_ground());
            // The ink may be from a look with quite another ground.
            if kind == 1 && bright(studio.get_ink()).abs_diff(ground) < 64 {
                studio.set_ink(rgb(if ground < 128 { [246, 243, 238] } else { [12, 11, 10] }));
            }
        });
        self.edited();
        self.settled("");
    }

    pub fn pick_palette(&self, i: usize) {
        let Some(palette) = PALETTES.get(i) else { return };
        self.with(|studio| {
            show_palette(studio, &palette.ink(), palette.ground);
            self.set_ink_kind(studio, PALETTE);
            studio.set_ground(rgb(palette.ground));
            studio.set_invert(palette.light);
        });
        self.edited();
        self.settled("");
    }

    /// A slider is pressed: whether it was a moment ago too.
    pub fn twice(&self, slider: SharedString) -> bool {
        let mut state = self.state();
        let twice = state.pressed.take().is_some_and(|(last, at)| last == slider && at.elapsed() < TWICE);
        if !twice {
            state.pressed = Some((slider, Instant::now()));
            state.history.cut();
        }
        twice
    }

    // The looks.

    pub fn apply_look(&self, i: usize) {
        let look = self.state().looks.get(i).map(|named| named.look.clone());
        if let Some(look) = look {
            self.take(look);
        }
    }

    pub fn surprise(&self) {
        let look = looks::surprise(&self.state().history.now().look);
        self.take(look);
    }

    fn take(&self, look: Look) {
        self.with(|studio| studio.set_original(false));
        let turn = self.state().turn;
        self.write(&Settings { look, turn });
        self.settled("");
    }

    /// The dialog for a name opens for the look on card `i`, if there is one, else for a new look. The cards may be
    /// others by the time it is confirmed.
    pub fn ask_name(&self, i: usize) {
        let mut state = self.state();
        state.renaming = state.looks.get(i).map_or(0, |look| look.id);
    }

    /// Saves everything that is set now as a look, or gives the look the dialog opened for this name, if it is still
    /// there.
    pub fn name_look(&self, name: &str) {
        let name = name.trim().to_owned();
        let id = self.state().renaming;
        if id != 0 {
            self.change_looks(|own| own.iter_mut().filter(|own| own.id == id).for_each(|own| own.name = name.clone()));
        } else {
            // Another window of Glyph may save one too, so it is no simple count.
            let id = SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |now| now.as_micros() as u64);
            let look = self.state().history.now().look.clone();
            self.change_looks(|own| own.insert(0, Named { id, name, look }));
        }
    }

    pub fn delete_look(self: &Arc<Self>, i: usize) {
        let Some(gone) = self.state().looks.get(i).filter(|look| look.id != 0).cloned() else { return };
        if self.change_looks(|own| own.retain(|own| own.id != gone.id)) {
            let app = self.clone();
            let text = format!("Deleted {}", gone.name);
            kit(|kit| {
                kit.toast_undo(&text, move || {
                    app.change_looks(|own| own.insert(i.min(own.len()), gone));
                });
            });
        }
    }

    /// Changes what the file has now, which another window of Glyph may have written.
    fn change_looks(&self, change: impl FnOnce(&mut Vec<Named>)) -> bool {
        let (path, mut own) = {
            let state = self.state();
            let own: Vec<Named> = state.looks.iter().filter(|look| look.id != 0).cloned().collect();
            (state.folder.as_ref().map(|folder| folder.join(LOOKS)), own)
        };
        if let Some(path) = path {
            let changed = store::change(&path, |now| {
                // Deleted by hand while Glyph runs: what is on the cards is all there is.
                let mut now = now.unwrap_or(own);
                change(&mut now);
                now
            });
            match changed {
                Ok((now, aside)) => {
                    aside.into_iter().for_each(|aside| put_aside("looks", aside));
                    own = now;
                }
                Err(e) => return not_saved(&e),
            }
        } else {
            change(&mut own);
        }
        self.state().looks = own.into_iter().chain(looks::built_in()).collect();
        self.list_looks();
        true
    }

    /// Writes the cards. Those that were there keep their pictures.
    fn list_looks(&self) {
        self.with(|studio| {
            let state = self.state();
            let before: Vec<Tile> = studio.get_looks().iter().collect();
            let tiles: Vec<Tile> = state
                .looks
                .iter()
                .map(|named| {
                    let key = format!("{:?}", named.look);
                    let picture = before.iter().find(|tile| tile.path == key).map(|tile| tile.picture.clone());
                    Tile {
                        name: named.name.as_str().into(),
                        picture: picture.unwrap_or_default(),
                        own: named.id != 0,
                        path: key.into(),
                        ..Default::default()
                    }
                })
                .collect();
            studio.set_looks(renewed(studio.get_looks(), tiles));
        });
        self.with(|studio| self.mark_look(studio));
        self.draw_cards();
    }

    fn mark_look(&self, studio: &Studio) {
        let state = self.state();
        let now = look(studio, &state.font);
        studio.set_look_in_use(row(state.looks.iter().position(|named| named.look == now)));
    }

    pub fn cards_sized(&self, width: i32, height: i32) {
        self.state().card = (width.max(1) as u32, height.max(1) as u32);
        self.draw_cards();
    }

    fn draw_cards(&self) {
        let state = self.state();
        if state.card.0 > 0 {
            self.send(Command::Cards(state.looks.iter().map(|named| named.look.clone()).collect(), state.card));
        }
    }

    // The fonts.

    pub fn pick_font(&self, i: usize) {
        {
            let mut state = self.state();
            let Some(Some(font)) = state.font_rows.get(i).cloned() else { return };
            state.font = font;
        }
        self.font_changed();
    }

    pub fn open_font(&self, path: PathBuf) {
        {
            let mut state = self.state();
            state.font = Font::File(path.clone());
            state.list(Listed::FontFile(path));
        }
        // It may not have the name that is searched for.
        self.with(|studio| studio.set_font_search(SharedString::new()));
        self.list_fonts();
        self.font_changed();
    }

    fn font_changed(&self) {
        self.mark_font();
        self.edited();
        self.settled("Font");
    }

    /// The fonts that fit the search.
    pub fn list_fonts(&self) {
        self.with(|studio| {
            let mut state = self.state();
            let search = studio.get_font_search().trim().to_lowercase();
            let (bundled, installed) = state.names.split_at(BUNDLED.min(state.names.len()));
            let named = |names: &[String]| names.iter().cloned().map(Font::Named).collect();
            let files = state.left.font_files.iter().cloned().map(Font::File).collect();
            let groups: [(&str, Vec<Font>); 3] =
                [("With Glyph", named(bundled)), ("Opened files", files), ("On this PC", named(installed))];
            let (mut rows, mut fonts) = (Vec::new(), Vec::new());
            for (heading, mut group) in groups {
                group.retain(|font| font_name(font).to_lowercase().contains(&search));
                if group.is_empty() {
                    continue;
                }
                rows.push(FontRow { name: heading.into(), heading: true, ..Default::default() });
                fonts.push(None);
                for font in group {
                    let family = if let Font::Named(name) = &font { name.as_str().into() } else { SharedString::new() };
                    rows.push(FontRow { name: font_name(&font), family, heading: false });
                    fonts.push(Some(font));
                }
            }
            state.font_rows = fonts;
            studio.set_fonts(ModelRc::new(VecModel::from(rows)));
        });
        self.mark_font();
    }

    fn mark_font(&self) {
        self.with(|studio| {
            let state = self.state();
            studio.set_font(font_name(&state.font));
            studio.set_font_row(row(state.font_rows.iter().position(|font| font.as_ref() == Some(&state.font))));
        });
    }

    // Out of the app.

    pub fn copy_text(&self) {
        self.when_open(Command::CopyText);
    }

    pub fn copy_picture(&self) {
        self.when_open(Command::CopyPicture);
    }

    fn when_open(&self, command: Command) {
        self.with(|studio| {
            if studio.get_open() {
                self.send(command);
            }
        });
    }

    // The settings of the app.

    pub fn pick_theme(&self, i: i32) {
        self.state().left.theme = [Theme::System, Theme::Dark, Theme::Light][i as usize];
        self.show_theme();
        self.save_soon();
    }

    fn show_theme(&self) {
        let theme = self.state().left.theme;
        kit(|kit| {
            kit.set_theme(match theme {
                Theme::System => nuk::Theme::System,
                Theme::Dark => nuk::Theme::Dark,
                Theme::Light => nuk::Theme::Light,
            });
        });
        self.with(|studio| studio.set_theme(theme as i32));
    }

    pub fn ask_ffmpeg(self: &Arc<Self>) {
        // One question at a time, so that no older answer comes after a newer one.
        if std::mem::replace(&mut self.state().asking_ffmpeg, true) {
            return;
        }
        self.with(|studio| studio.set_ffmpeg(Ffmpeg::Asking));
        let app = self.clone();
        std::thread::spawn(move || {
            let (found, version) = match program() {
                Some((Program::Beside, version)) => (Ffmpeg::Beside, version),
                Some((Program::Installed, version)) => (Ffmpeg::Installed, version),
                None => (Ffmpeg::None, None),
            };
            let _ = slint::invoke_from_event_loop(move || {
                app.state().asking_ffmpeg = false;
                app.with(|studio| {
                    studio.set_ffmpeg_version(version.unwrap_or_default().into());
                    studio.set_ffmpeg(found);
                });
            });
        });
    }

    pub fn read_notices(&self) {
        self.with(|studio| {
            if studio.get_notices().row_count() == 0 {
                studio.set_notices(ModelRc::new(VecModel::from(licences::lines())));
            }
        });
    }

    // What is remembered.

    /// Where the last picture was opened, if it is still there.
    pub fn folder(&self) -> Option<PathBuf> {
        self.state().left.folder.clone().filter(|folder| folder.is_dir())
    }

    /// Shows the files opened before that are still there.
    fn read_recents(self: &Arc<Self>) {
        let app = self.clone();
        let recents = self.state().left.recent.clone();
        std::thread::spawn(move || {
            let there: Vec<PathBuf> = recents.into_iter().filter(|path| path.is_file()).collect();
            let (to, paths) = (app.clone(), there.clone());
            let _ = slint::invoke_from_event_loop(move || {
                let mut tiles = to.recents();
                // One may have been opened by now.
                let new = |path: &&PathBuf| !tiles.iter().any(|tile| Path::new(&tile.path) == path.as_path());
                let more: Vec<Tile> = paths.iter().filter(new).map(|path| recent(path)).collect();
                tiles.extend(more);
                tiles.truncate(MOST_RECENT);
                to.list_recents(tiles);
            });
            there.into_iter().for_each(|path| app.draw_recent(path));
        });
    }

    /// Reads the file for its card. Not on the window's thread.
    fn draw_recent(self: &Arc<Self>, path: PathBuf) {
        let Ok((frame, length)) = card(&path) else { return };
        let app = self.clone();
        let _ = slint::invoke_from_event_loop(move || {
            let mut tiles = app.recents();
            if let Some(tile) = tiles.iter_mut().find(|tile| Path::new(&tile.path) == path) {
                (tile.picture, tile.length) = (picture(&frame), length.into());
                app.list_recents(tiles);
            }
        });
    }

    fn recents(&self) -> Vec<Tile> {
        self.window.upgrade().map_or(Vec::new(), |window| Studio::get(&window).get_recents().iter().collect())
    }

    fn list_recents(&self, tiles: Vec<Tile>) {
        let Some(window) = self.window.upgrade() else { return };
        let row = |text: &str, keys: &str| MenuRow { text: text.into(), keys: keys.into(), ..Default::default() };
        let mut rows = vec![row("Open", "Ctrl+O"), row("Paste", "Ctrl+V"), row("Open the camera", "")];
        if !tiles.is_empty() {
            rows.push(MenuRow { text: "Opened lately".into(), heading: true, ..Default::default() });
            rows.extend(tiles.iter().map(|tile| MenuRow {
                text: tile.name.clone(),
                picture: tile.picture.clone(),
                keys: tile.length.clone(),
                ..Default::default()
            }));
        }
        window.set_file_rows(ModelRc::new(VecModel::from(rows)));
        let studio = Studio::get(&window);
        studio.set_recents(renewed(studio.get_recents(), tiles));
    }

    /// Not on every step of a slider or of a window that is moved.
    pub fn save_soon(&self) {
        if std::mem::replace(&mut self.state().save_due, true) {
            return;
        }
        let window = self.window.clone();
        slint::Timer::single_shot(Duration::from_secs(1), move || {
            if let Some(window) = window.upgrade() {
                window.invoke_save();
            }
        });
    }

    /// `closing`: the window is about to go, so it is not moved any more.
    pub fn save(self: &Arc<Self>, closing: bool) {
        let Some(window) = self.window.upgrade() else { return };
        let mut state = self.state();
        state.save_due = false;
        let Some(path) = state.folder.as_ref().map(|folder| folder.join(SETTINGS)).filter(|_| !state.shut) else {
            return;
        };
        let studio = Studio::get(&window);
        let (full, unread) = (studio.get_full(), state.unread);
        // What the controls have, so that a slider that is still held is not thrown back by what is read late.
        let held = unread.then(|| look(&studio, &state.font));
        let window = window.window();
        // A full screen and a minimised window have no place to remember, and are not to be moved.
        let placed = !window.is_minimized() && !full;
        if placed {
            // With none stored, a maximised one keeps the place it opened at.
            let before = state.left.window.or(state.opened_at.filter(|opened| !opened.maximised));
            let now = place_of(window, before);
            // While it is where it opened, the stored place holds: not read yet, or the window has not got it.
            if (unread || state.unplaced) && state.opened_at.is_none_or(|opened| opened == now) {
                if unread {
                    state.left.window = None;
                }
            } else {
                (state.left.window, state.unplaced) = (Some(now), false);
            }
        }
        state.left.settings = state.history.now().clone();
        if let Some(held) = held {
            state.left.settings.look = held;
        }
        let saved = store::change(&path, |now| match now {
            Some(now) if unread => {
                let mut left = state.left.late(now, &state.listed);
                // Also when it was put back to how every window starts.
                if state.looping_chosen {
                    left.play_once = state.left.play_once;
                }
                left
            }
            now => state.left.merged(now, &state.listed),
        });
        let mut late = None;
        if let Ok((written, _)) = &saved {
            state.listed.clear();
            if unread {
                late = Some(written.settings.look != state.left.settings.look);
                // None: the window was not moved, or not looked at, so the stored place was taken.
                state.unplaced = state.left.window.is_none() && written.window.is_some();
                (state.left, state.unread) = (written.clone(), false);
            }
        }
        // Nor is it moved while a close that was confirmed waits for what is being saved.
        let stays = closing || state.moving.closing;
        let move_to = if placed && !stays && std::mem::take(&mut state.unplaced) { state.left.window } else { None };
        // The next change tries again, but one message is enough.
        let said = std::mem::replace(&mut state.unsaved, saved.is_err());
        drop(state);
        match saved {
            Ok((_, Some(aside))) => put_aside("settings", aside),
            Err(e) if !said => {
                not_saved(&e);
            }
            _ => {}
        }
        if let Some(other_look) = late {
            self.show_late(other_look);
        }
        if let Some(place) = move_to {
            self.put_window(place);
        }
    }

    /// Shows what was read only now, or the next save would write what the window started with over it.
    fn show_late(self: &Arc<Self>, other_look: bool) {
        if other_look {
            let settings = {
                let state = self.state();
                Settings { look: state.left.settings.look.clone(), turn: state.turn }
            };
            // No way back to before: those steps start from the defaults, and going to one would save them.
            self.state().history = History::new(settings.clone());
            self.write(&settings);
        }
        self.show_theme();
        self.list_fonts();
        self.read_recents();
        let looping = !self.state().left.play_once;
        self.set_looping(looping);
        let (folder, looks_unread) = {
            let state = self.state();
            (state.folder.clone(), state.looks_unread)
        };
        // Cards that came from the file at the start stay.
        if looks_unread && let Ok(own) = read::<Vec<Named>>(folder.as_deref(), LOOKS, "looks") {
            self.state().looks = own.into_iter().chain(looks::built_in()).collect();
            self.list_looks();
        }
        self.with(|studio| {
            if studio.get_asking_export() {
                self.say_export(studio);
            }
        });
        self.changed();
    }

    /// Puts the window where it was. If that could not be read yet, notes where it opens instead, to tell later whether
    /// it was moved.
    pub fn place_window(self: &Arc<Self>) {
        let (place, unread) = {
            let state = self.state();
            (state.left.window, state.unread)
        };
        if let Some(place) = place {
            self.put_window(place);
        } else if unread {
            let app = self.clone();
            let opened = async move {
                let Some(window) = app.window.upgrade() else { return };
                if window.window().winit_window().await.is_ok() {
                    app.state().opened_at = Some(place_of(window.window(), None));
                }
            };
            slint::spawn_local(opened).expect("the window's thread");
        }
    }

    /// Puts the window there, or as near as the screens of today allow.
    fn put_window(&self, place: Place) {
        let Some(window) = self.window.upgrade() else { return };
        window.window().set_size(LogicalSize::new(place.width.max(900.0), place.height.max(600.0)));
        window.window().set_position(PhysicalPosition::new(place.x, place.y));
        if place.maximised {
            window.window().set_maximized(true);
            return;
        }
        let shown = async move {
            let Ok(os) = window.window().winit_window().await else { return };
            let screens: Vec<Room> = os
                .available_monitors()
                .map(|m| (m.position().x, m.position().y, m.size().width as i32, m.size().height as i32))
                .collect();
            // Of a window that is shown, Slint learns the new size only later.
            let (at, size) = (window.window().position(), os.inner_size());
            let now = (at.x, at.y, size.width as i32, size.height as i32);
            let (x, y, width, height) = on_screen(now, &screens);
            if (x, y, width, height) != now {
                window.window().set_size(PhysicalSize::new(width as u32, height as u32));
                window.window().set_position(PhysicalPosition::new(x, y));
            }
        };
        slint::spawn_local(shown).expect("the window's thread");
    }

    // The window.

    pub fn set_full(&self, full: bool) {
        let Some(window) = self.window.upgrade() else { return };
        let studio = Studio::get(&window);
        if studio.get_full() == full || !studio.get_open() {
            return;
        }
        studio.set_full(full);
        // The kit draws a line and grips at the edges of every window that is not maximised.
        let frame = WindowFrame::get(&window);
        if full {
            window.window().set_fullscreen(true);
            frame.set_custom(false);
        } else {
            frame.set_custom(cfg!(windows));
            window.window().set_fullscreen(false);
        }
    }

    /// Nearer or further, with what is at this pixel of the stage staying there.
    pub fn zoom(&self, step: i32, x: f32, y: f32) {
        self.with(|studio| {
            if studio.get_cropping() {
                return;
            }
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
                    // With effects it may be drawn as small as it is shown.
                    let drawn = studio.get_drawing().size();
                    let middle = |at: f32, room: i32, drawn: u32, size: u32, centre: f32| {
                        let (room, shown, size) = (room as f32, drawn as f32 * scale, size as f32);
                        let left = if shown <= room {
                            (room - shown) / 2.0
                        } else {
                            (room / 2.0 - centre * shown).clamp(room - shown, 0.0)
                        };
                        ((at - left) / shown).clamp(0.0, 1.0) + (room / 2.0 - at) / (size * grown)
                    };
                    state.centre = Some((
                        next,
                        middle(x, studio.get_stage_width(), drawn.width, width, studio.get_centre_x()),
                        middle(y, studio.get_stage_height(), drawn.height, height, studio.get_centre_y()),
                    ));
                    state.cell = Some(next);
                }
                studio.set_close_up(state.cell.is_some());
            }
            self.edited();
        });
    }

    fn event(self: &Arc<Self>, event: Event) {
        match event {
            Event::Fonts(names) => {
                self.state().names = names;
                self.list_fonts();
            }
            Event::Shown(showing) => {
                let shown = showing.lock().unwrap_or_else(PoisonError::into_inner).take();
                if let Some(shown) = shown {
                    self.show(shown);
                }
            }
            Event::Progress(now) => self.progress(&now),
            Event::Saved(path, saved) => self.saved(path, saved),
            Event::Card(look, texture) => {
                let Ok(drawn) = Image::try_from(texture) else { return };
                let tiles: Vec<usize> = {
                    let state = self.state();
                    (0..state.looks.len()).filter(|i| state.looks[*i].look == look).collect()
                };
                self.with(|studio| {
                    let cards = studio.get_looks();
                    for i in tiles {
                        if let Some(tile) = cards.row_data(i) {
                            cards.set_row_data(i, Tile { picture: drawn.clone(), ..tile });
                        }
                    }
                });
            }
            Event::NotShown(failed) => self.not_shown(failed),
            Event::Copied(what, Ok(())) => kit(|kit| kit.toast(&format!("Copied the {what}"))),
            Event::Copied(_, Err(e)) => fail(&e),
            Event::Exported(path, written) => self.exported(path, written),
        }
    }

    fn not_shown(&self, Failed { error: ref e, id, view, font }: Failed) {
        let back = {
            let mut state = self.state();
            // One that comes late, of what a newer drawing or choice has taken the place of, says nothing about now.
            if state.outdated(id, view) || view < state.drawn || font != state.font {
                return;
            }
            let good = state.good_font.clone();
            if font == good {
                if state.failed.replace(e.message) != Some(e.message) {
                    fail(e);
                }
                false
            } else {
                eprintln!("{e} ({})", e.detail);
                let text = format!("Glyph can't draw with {}. It uses {} instead.", font_name(&font), font_name(&good));
                kit(|kit| kit.error(&text));
                if let Font::File(path) = font {
                    state.list(Listed::NoFontFile(path));
                }
                state.font = good.clone();
                state.history.amend(|now| now.look.font = good);
                true
            }
        };
        if back {
            self.list_fonts();
            self.edited();
            self.changed();
        }
    }

    fn show(&self, shown: Shown) {
        let Shown { texture, original, grid, scale, fitting_cell, font, stage, turn, id, seconds, view } = shown;
        if self.state().outdated(id, view) {
            return;
        }
        #[cfg(debug_assertions)]
        SHOWN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let Ok(drawing) = Image::try_from(texture) else { return };
        let original = original.and_then(|texture| Image::try_from(texture).ok()).unwrap_or_default();
        self.with(|studio| {
            let mut state = self.state();
            studio.set_drawing(drawing);
            studio.set_source(original);
            studio.set_scale(scale);
            let cropping = studio.get_cropping();
            studio.set_crop_ready(cropping && turn == state.turn.whole());
            let changed = state.grid != Some(grid);
            if changed {
                studio.set_line(format!("{} by {} characters", grid.columns, grid.rows).into());
            }
            state.drawn = view;
            studio.set_at(seconds as f32);
            Self::sharpen(&state, grid.columns);
            let most = Grid::columns_for(turn.size(state.size), u32::MAX, grid.aspect);
            studio.set_most_columns(most as i32);
            if let Some((_, x, y)) = state.centre.take_if(|(cell, ..)| *cell == grid.cell_width) {
                studio.set_centre_x(x);
                studio.set_centre_y(y);
            }
            let answers = state.asked.is_none_or(|from| view >= from);
            if (state.stage, state.turn) == (stage, turn) && state.choose_columns && answers && !cropping {
                (state.choose_columns, state.asked) = (false, None);
                if !studio.get_columns_chosen() {
                    studio.set_columns(grid.columns as f32);
                }
            }
            state.grid = Some(grid);
            state.fitting_cell = fitting_cell;
            state.good_font = font;
            state.failed = None;
            drop(state);
            if changed && studio.get_asking_export() {
                self.say_export(studio);
            }
        });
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

impl State {
    /// In a list that other windows of Glyph add to as well.
    fn list(&mut self, listed: Listed) {
        self.left.list(&listed);
        self.listed.push(listed);
    }

    /// As many columns as can be read, to be worked out for the next view.
    fn ask_columns(&mut self) {
        self.choose_columns = true;
        self.asked = Some(self.views + 1);
    }

    /// Whether what comes of this view of this source is of something that is not shown any more.
    fn outdated(&self, id: u64, view: u64) -> bool {
        id != self.shown || view < self.since
    }
}

/// Where the window is, to be remembered. A maximised one keeps the place it had `before`.
fn place_of(window: &slint::Window, before: Option<Place>) -> Place {
    let (at, size) = (window.position(), window.size().to_logical(window.scale_factor()));
    match (window.is_maximized(), before) {
        (true, Some(before)) => Place { maximised: true, ..before },
        (maximised, _) => Place { x: at.x, y: at.y, width: size.width, height: size.height, maximised },
    }
}

/// A place on the screens: x, y, width and height in pixels.
type Room = (i32, i32, i32, i32);

/// The window moved, and shrunk if it must be, so that all of it is on the screen that has most of it.
fn on_screen(window: Room, screens: &[Room]) -> Room {
    let shared = |a: i32, a_size: i32, b: i32, b_size: i32| ((a + a_size).min(b + b_size) - a.max(b)).max(0);
    let on =
        |s: &&Room| i64::from(shared(window.0, window.2, s.0, s.2)) * i64::from(shared(window.1, window.3, s.1, s.3));
    // The first of those that have the same: the main screen comes first.
    let Some(screen) = screens.iter().rev().max_by_key(on) else { return window };
    let (width, height) = (window.2.min(screen.2), window.3.min(screen.3));
    let x = window.0.clamp(screen.0, screen.0 + screen.2 - width);
    let y = window.1.clamp(screen.1, screen.1 + screen.3 - height);
    (x, y, width, height)
}

/// What a file has, or the defaults; an error if it must be left alone, `WouldBlock` if only for now. Says what is wrong
/// with it, unless it is just that.
fn read<T: serde::de::DeserializeOwned + Default>(folder: Option<&Path>, file: &str, what: &str) -> std::io::Result<T> {
    let Some(folder) = folder else { return Ok(T::default()) };
    match store::load(&folder.join(file)) {
        Ok(value) => Ok(value.unwrap_or_default()),
        Err(Trouble::Broken(aside)) => {
            put_aside(what, aside);
            Ok(T::default())
        }
        Err(Trouble::Shut(e)) => {
            eprintln!("{file}: {e}");
            if e.kind() != std::io::ErrorKind::WouldBlock {
                kit(|kit| kit.error(&format!("Glyph can't open your {what}. Changes to them are not kept.")));
            }
            Err(e)
        }
    }
}

/// Says where a file that made no sense was put.
fn put_aside(what: &str, aside: PathBuf) {
    let text = format!("Glyph couldn't read your {what}. They are kept in {}.", name(&aside));
    kit(|kit| kit.error_with(&text, "Show in folder", move || show_in_folder(&aside)));
}

fn not_saved(e: &std::io::Error) -> bool {
    eprintln!("not saved: {e}");
    let text = match e.kind() {
        std::io::ErrorKind::WouldBlock => "Glyph couldn't save this, as another window of Glyph is still saving.",
        _ => "Glyph couldn't save this. Check the free space on your disk.",
    };
    kit(|kit| kit.error(text));
    false
}

fn kit(f: impl FnOnce(&nuk::Kit)) {
    KIT.with(|slot| {
        if let Some(kit) = slot.get() {
            f(kit);
        }
    });
}

fn fail(error: &Error) {
    eprintln!("{error} ({})", error.detail);
    kit(|kit| kit.error(error.message));
}

fn show_in_folder(path: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Explorer has quotes of its own.
        let select = format!("/select,\"{}\"", path.display());
        if let Err(e) = std::process::Command::new("explorer").raw_arg(select).spawn() {
            eprintln!("explorer: {e}");
        }
    }
    #[cfg(not(windows))]
    let _ = path;
}

fn row(i: Option<usize>) -> i32 {
    i.map_or(-1, |i| i as i32)
}

fn name(path: &Path) -> SharedString {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().as_ref().into()
}

fn font_name(font: &Font) -> SharedString {
    match font {
        Font::Named(name) => name.into(),
        Font::File(path) => name(path),
    }
}

fn recent(path: &Path) -> Tile {
    Tile { name: name(path), path: path.to_string_lossy().as_ref().into(), ..Default::default() }
}

/// The same rows with what is new in them, so that one of them keeps the focus; others if there are more or fewer.
fn renewed<T: Clone + PartialEq + 'static>(before: ModelRc<T>, rows: Vec<T>) -> ModelRc<T> {
    if before.row_count() != rows.len() {
        return ModelRc::new(VecModel::from(rows));
    }
    for (i, row) in rows.into_iter().enumerate() {
        if before.row_data(i).as_ref() != Some(&row) {
            before.set_row_data(i, row);
        }
    }
    before
}

fn picture(frame: &Frame) -> Image {
    Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&frame.rgba, frame.width, frame.height))
}

fn rgb([r, g, b]: [u8; 3]) -> Color {
    Color::from_rgb_u8(r, g, b)
}

/// Puts the colours of this ink in the window, which has no other place for them.
fn show_palette(studio: &Studio, ink: &Ink, ground: [u8; 3]) {
    let (Ink::Scale(colours) | Ink::Nearest(colours)) = ink else { return };
    let mixed = matches!(ink, Ink::Scale(_));
    let current = PALETTES.iter().position(|palette| palette.ink() == *ink);
    studio.set_colours(ModelRc::new(VecModel::from_iter(colours.iter().map(|colour| rgb(*colour)))));
    studio.set_mixed(mixed);
    studio.set_palette(current.map_or("Its own colours", |i| PALETTES[i].name).into());
    studio.set_palette_strip(strip(colours, mixed, ground));
    let rows = PALETTES.iter().enumerate().map(|(i, palette)| MenuRow {
        text: palette.name.into(),
        picture: strip(palette.colours, palette.mixed, palette.ground),
        checked: current == Some(i),
        // Those that mix, then those that don't.
        gap: i > 0 && palette.mixed != PALETTES[i - 1].mixed,
        ..Default::default()
    });
    studio.set_palettes(renewed(studio.get_palettes(), rows.collect()));
}

/// The ground and the colours beside each other, one into the next if they mix.
fn strip(colours: &[[u8; 3]], mixed: bool, ground: [u8; 3]) -> Image {
    let mut stops = vec![ground];
    stops.extend(colours.iter().filter(|colour| **colour != ground));
    let width = 240;
    let pixel = |x: usize| {
        if !mixed {
            return stops[x * stops.len() / width];
        }
        let place = x as f32 / (width - 1) as f32 * (stops.len() - 1) as f32;
        let (from, to) = (stops[place as usize], stops[(place as usize + 1).min(stops.len() - 1)]);
        std::array::from_fn(|i| (f32::from(from[i]) + (f32::from(to[i]) - f32::from(from[i])) * place.fract()) as u8)
    };
    let rgba = (0..width)
        .flat_map(|x| {
            let [r, g, b] = pixel(x);
            [r, g, b, 255]
        })
        .collect();
    picture(&Frame { width: width as u32, height: 1, rgba })
}

/// With 0 columns if they were not chosen by hand.
fn look(studio: &Studio, font: &Font) -> Look {
    let rgb = |colour: Color| [colour.red(), colour.green(), colour.blue()];
    let colours = || studio.get_colours().iter().map(rgb).collect();
    let own = studio.get_own();
    let characters = match SETS.get(studio.get_characters().max(0) as usize) {
        Some(set) => set,
        // Nothing typed yet is no error.
        None if own.trim().is_empty() => SETS[0],
        None => own.as_str(),
    };
    Look {
        columns: if studio.get_columns_chosen() { studio.get_columns().round() as u32 } else { 0 },
        style: match studio.get_style() {
            0 => Style::Shape,
            1 => Style::Shading,
            2 => Style::Edges,
            3 => Style::Dots,
            _ => Style::Blocks,
        },
        font: font.clone(),
        characters: characters.into(),
        line_height: studio.get_line_height(),
        exposure: studio.get_exposure(),
        contrast: studio.get_contrast(),
        gamma: studio.get_gamma(),
        invert: studio.get_invert(),
        dithering: studio.get_dithering(),
        ink: match studio.get_ink_kind() {
            0 => Ink::Picture,
            1 => Ink::One(rgb(studio.get_ink())),
            _ if studio.get_mixed() => Ink::Scale(colours()),
            _ => Ink::Nearest(colours()),
        },
        ground: rgb(studio.get_ground()),
        glow: studio.get_glow(),
        scanlines: studio.get_scanlines(),
        grain: studio.get_grain(),
        shift: studio.get_shift(),
    }
}

#[cfg(test)]
mod tests {
    use slint::winit_030::winit::{event_loop::EventLoop, platform::windows::EventLoopBuilderExtWindows};

    use super::*;

    #[test]
    fn a_window_from_a_screen_that_is_gone_comes_back() {
        let screens = [(0, 0, 1920, 1080), (1920, 0, 2560, 1440)];
        assert_eq!(on_screen((2000, 100, 1100, 700), &screens), (2000, 100, 1100, 700));
        assert_eq!(on_screen((-3000, 100, 1100, 700), &screens), (0, 100, 1100, 700));
        assert_eq!(on_screen((1500, 900, 3000, 700), &screens[..1]), (0, 380, 1920, 700));
    }

    #[test]
    fn the_controls_keep_a_look_and_an_undo_gives_back_what_a_palette_took() {
        // A window that is never shown.
        let mut events = EventLoop::with_user_event();
        events.with_any_thread(true);
        assert!(nuk::install_backend_with(|selector| selector.with_winit_event_loop_builder(events)));
        let window = MainWindow::new().unwrap();
        let app = App::new(&window, &nuk::attach(&window));
        let studio = Studio::get(&window);
        let held = || look(&studio, &app.state().font);

        // Another window held the settings at the start. What is still as it started is then taken from the file.
        assert_eq!(held(), Settings::default().look, "what it starts with counts as unchanged");
        let folder = std::env::temp_dir().join(format!("glyph-late-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let stored = r#"{ "theme": "Light", "settings": { "look": { "gamma": 0.7 } }, "play_once": true,
            "window": { "x": 40, "y": 60, "width": 1000.0, "height": 700.0 },
            "export": { "picture": "Html", "png": "Large", "transparent": true } }"#;
        let place = Place { x: 40, y: 60, width: 1000.0, height: 700.0, maximised: false };
        std::fs::write(folder.join(SETTINGS), stored).unwrap();
        let look_named = |id, name: &str| Named { id, name: name.into(), ..Named::default() };
        let cards = [look_named(1, "a"), look_named(2, "b"), look_named(3, "c")];
        std::fs::write(folder.join(LOOKS), serde_json::to_vec(&cards).unwrap()).unwrap();
        let own =
            || app.state().looks.iter().filter(|look| look.id != 0).map(|look| look.name.clone()).collect::<Vec<_>>();
        let other = std::fs::File::create(folder.join("lock")).unwrap();
        other.lock().unwrap();
        let busy = read::<Left>(Some(&folder), SETTINGS, "settings").unwrap_err();
        assert_eq!(busy.kind(), std::io::ErrorKind::WouldBlock);
        (app.state().folder, app.state().unread) = (Some(folder.clone()), true);
        app.pick_theme(1);
        app.save(false);
        assert_eq!(std::fs::read_to_string(folder.join(SETTINGS)).unwrap(), stored);
        // A video plays in a loop, and an export is confirmed, before the settings are there.
        studio.set_looping(true);
        app.state().file = "a.png".into();
        let (.., chosen) = app.export_name().unwrap();
        drop(other);
        app.take(Look { contrast: 0.5, ..held() });
        // The second time, what was read must be what is written.
        let kept = || -> Left { store::load(&folder.join(SETTINGS)).unwrap().unwrap() };
        for _ in 0..2 {
            app.save(false);
            let kept = kept();
            assert_eq!((held().contrast, held().gamma), (0.5, 0.7));
            assert_eq!((kept.settings.look.contrast, kept.settings.look.gamma), (0.5, 0.7));
            assert_eq!(kept.theme, Theme::Dark);
            assert_eq!(kept.export.picture, crate::export::Format::Html);
            assert_eq!(kept.window, Some(place), "the window was not touched");
        }
        assert!(!studio.get_can_undo(), "no way back to the defaults");
        let at = || (window.window().position().x, window.window().position().y);
        assert_eq!(at(), (40, 60), "the window goes where it was left");
        assert!(!studio.get_looping(), "the video that is open stops at its end too");
        app.export("a.png".into(), chosen);
        let confirmed = (crate::export::Format::Png, crate::export::Size::Medium, false);
        assert_eq!(export::ORDERED.take(), Some(confirmed));
        studio.set_exporting(false);
        assert!(own().is_empty(), "cards that were read at the start stay");

        // A name that does not end as the chosen format does saves nothing, and the message says why.
        let said = || window.global::<crate::Shell>().get_toast_text();
        let video = crate::export::Chosen { format: crate::export::Format::Mp4, ..chosen };
        app.export("a.gif".into(), video);
        assert_eq!(said(), "The name ends in .gif, but you chose MP4. Nothing was saved.");
        app.export("a".into(), chosen);
        assert_eq!(said(), "The name has no ending, but you chose PNG. Nothing was saved.");
        assert_eq!(export::ORDERED.take(), None);
        app.export("a.PNG".into(), chosen);
        assert_eq!(export::ORDERED.take(), Some(confirmed));
        studio.set_exporting(false);
        app.record("a.txt".into());
        assert_eq!(said(), "The name ends in .txt, but a recording needs .mp4 or .gif. Nothing was recorded.");

        // As at a start that could not read them, with the window where it opens.
        let start_again = || {
            std::fs::write(folder.join(SETTINGS), stored).unwrap();
            window.window().set_position(PhysicalPosition::new(5, 5));
            let mut state = app.state();
            (state.left, state.unread, state.looping_chosen) = (Left::default(), true, false);
            state.opened_at = Some(place_of(window.window(), None));
        };
        // What the user did meanwhile stays, also what is as every window starts. Cards that could not be read come now.
        start_again();
        app.state().looks_unread = true;
        window.window().set_position(PhysicalPosition::new(200, 300));
        app.set_looping(false);
        app.set_looping(true);
        app.save(false);
        assert_eq!(kept().window.map(|place| (place.x, place.y)), Some((200, 300)), "moved");
        assert_eq!(at(), (200, 300));
        assert!(!kept().play_once && studio.get_looping());
        assert_eq!(own(), ["a", "b", "c"]);
        // A window that closes is not moved any more.
        start_again();
        app.save(true);
        assert_eq!((at(), kept().window), ((5, 5), Some(place)));
        // Nor one that fills the screen, until it leaves that.
        start_again();
        studio.set_full(true);
        app.save(false);
        assert_eq!((at(), kept().window), ((5, 5), Some(place)));
        studio.set_full(false);
        app.save(false);
        assert_eq!((at(), kept().window), ((40, 60), Some(place)));
        // Nor while a close waits for what is being saved. Called off, it gets the place at the next save.
        start_again();
        app.state().moving.closing = true;
        app.save(false);
        assert_eq!((at(), kept().window), ((5, 5), Some(place)), "closing");
        app.state().moving.closing = false;
        app.save(false);
        assert_eq!((at(), kept().window), ((40, 60), Some(place)));
        // Maximised before the settings are there: what is kept beside that is where it opened.
        start_again();
        let opened = app.state().opened_at.unwrap();
        window.window().set_maximized(true);
        window.window().set_position(PhysicalPosition::new(-8, -8));
        app.save(false);
        assert_eq!(kept().window, Some(Place { maximised: true, ..opened }), "maximised");
        window.window().set_maximized(false);

        // The dialog renames the look it opened for, wherever its card is by then, and none if that one is gone.
        app.ask_name(1);
        app.delete_look(0);
        app.name_look("new");
        assert_eq!(own(), ["new", "c"]);
        app.ask_name(0);
        app.delete_look(0);
        app.name_look("gone");
        assert_eq!(own(), ["c"]);
        app.ask_name(usize::MAX);
        app.name_look("d");
        assert_eq!(own(), ["d", "c"]);
        app.state().folder = None;
        std::fs::remove_dir_all(&folder).unwrap();

        let edited = Look { ink: Ink::Scale(vec![[1, 2, 3], [250, 0, 9]]), dithering: 0.35, ..Look::default() };
        let edited = Look { glow: 0.3, scanlines: 0.4, grain: 0.5, shift: 0.6, ..edited };
        let palettes = PALETTES.iter().map(|palette| Look { ink: palette.ink(), ..Look::default() });
        for look in looks::built_in().into_iter().map(|named| named.look).chain(palettes).chain([edited.clone()]) {
            app.take(look.clone());
            assert_eq!(held(), look);
        }
        assert_eq!(studio.get_palette(), "Its own colours");

        // A light palette over a dark look, then another one.
        let before = Look { ground: [1, 2, 3], ..Look::default() };
        app.take(before.clone());
        app.pick_palette(9);
        app.pick_palette(0);
        app.pick_ink(0);
        assert_eq!(held(), before, "the ground and the swap from before the palettes");
        app.undo();
        app.undo();
        let print = Look { ink: PALETTES[9].ink(), ground: PALETTES[9].ground, invert: true, ..before.clone() };
        assert_eq!(held(), print);
        app.undo();
        assert_eq!(held(), before);
        app.undo();
        assert_eq!(held(), edited);
        app.redo();
        app.redo();
        assert_eq!(held(), print);

        // What comes late. A drawing on the way during a drag counts, one from before a turn or of another picture not.
        studio.set_open(true);
        studio.set_stage_width(800);
        studio.set_stage_height(600);
        app.edited();
        let on_the_way = app.state().views;
        app.edited();
        assert!(!app.state().outdated(0, on_the_way), "a drag");
        assert!(app.state().outdated(1, on_the_way), "another picture");
        app.turn(1);
        assert!(app.state().outdated(0, on_the_way), "turned since");

        // A failure of a font that is not chosen any more leaves the chosen one, the list and the history alone.
        app.open_font("chosen.ttf".into());
        let view = app.state().views;
        let error = || Error { message: "", detail: String::new() };
        let failed = |font: &str| Failed { error: error(), id: 0, view, font: Font::File(font.into()) };
        let chosen = Font::File("chosen.ttf".into());
        app.not_shown(failed("before.ttf"));
        assert_eq!(app.state().font, chosen);
        assert_eq!(app.state().left.font_files, [PathBuf::from("chosen.ttf")]);
        assert_eq!(app.state().history.now().look.font, chosen);
        app.not_shown(failed("chosen.ttf"));
        assert_eq!(app.state().font, Look::default().font);
        assert!(app.state().left.font_files.is_empty());

        // While the camera records, undo and redo keep to its crop, turn and mirror; the look still goes back and forth.
        let unturned = app.state().turn;
        app.turn(1);
        let turned = app.state().turn;
        let plain = held();
        let strong = Look { contrast: 0.5, ..plain.clone() };
        app.take(strong.clone());
        studio.set_recording(true);
        app.undo();
        assert_eq!((held(), app.state().turn), (plain.clone(), turned));
        assert!(!studio.get_can_undo() && studio.get_can_redo());
        app.undo();
        assert_eq!(app.state().turn, turned, "the step before has another turn");
        app.redo();
        assert_eq!(held(), strong);
        studio.set_recording(false);
        app.undo();
        app.undo();
        assert_eq!(app.state().turn, unturned);
        studio.set_recording(true);
        app.redo();
        assert_eq!(app.state().turn, unturned, "the step ahead has another turn");
        studio.set_recording(false);

        // The window waits for a still that is being written, and stays if it could not be.
        studio.set_exporting(true);
        let opening = app.state().pending.clone();
        assert!(!app.may_close());
        assert!(opening.cancelled(), "no camera is to come on once the close was asked for");
        app.event(Event::Exported("a.png".into(), Err(error())));
        assert!(!studio.get_exporting());
        assert!(app.may_close());
    }
}
