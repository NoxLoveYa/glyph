//! What moves, as the window sees it: a video and its timeline, the camera, and a video being saved or recorded.

use std::sync::mpsc::sync_channel;

use engine::media::{Clip, Saved, cameras, probe, probe_with};

use super::*;
use crate::{
    Kind,
    export::{Format, Size},
    play::{self, Lens, Live, Player, Reel, Slot, Told},
    save::{Job, Order, Progress},
};

/// The longest side of a camera's pictures: what is taken from it is a picture like any other.
const CAMERA_SIDE: u32 = 1920;
/// Frames of a camera that wait to be recorded.
const WAITING: usize = 4;

/// The video or the camera that is shown.
#[derive(Default)]
pub struct Moving {
    pub player: Option<Player>,
    clip: Option<Clip>,
    /// The camera that is on, and those there are.
    lens: Option<Lens>,
    lenses: Vec<Lens>,
    job: Option<Arc<Job>>,
    /// The window closes when the job is done, and the still that is being written.
    pub(super) closing: bool,
}

/// What an opened file or a camera turned out to be, with its first frame.
pub enum Found {
    Picture(Frame),
    Video(Reel, Frame),
    Camera(Vec<Lens>, Lens, Live, Frame),
    /// The user must say which.
    Cameras(Vec<Lens>),
}

/// Reads a file by what is in it.
pub fn look_at(path: PathBuf, cancel: &Cancellers) -> Result<(PathBuf, Found), Error> {
    let found = match probe_with(&path, cancel)? {
        Media::Picture => Found::Picture(read_picture_with(&path, MOST, cancel)?),
        Media::Video(clip) => {
            let most = play::most(clip.width.max(clip.height), clip.width, 0);
            let (reel, frame) = Reel::open(clip, most, cancel)?;
            Found::Video(reel, frame)
        }
    };
    Ok((path, found))
}

/// What the card of a file shows, and how long it is if it is a video.
pub fn card(path: &Path) -> Result<(Frame, String), Error> {
    let Media::Video(clip) = probe(path)? else { return Ok((read_picture(path, RECENT_SIDE)?, String::new())) };
    // The first frames are often black.
    let at = clip.duration.unwrap_or(0.0) / 10.0;
    let mut frame = Frame::default();
    Video::open(&clip, at, RECENT_SIDE)?.first(&mut frame)?;
    let length = clip.duration.map_or("Video".into(), |seconds| play::time(seconds, seconds.max(60.0)));
    Ok((frame, length))
}

fn lenses(cancel: &Cancellers) -> Result<Vec<Lens>, Error> {
    #[cfg(debug_assertions)]
    if let Ok(files) = std::env::var("GLYPH_CAMERA") {
        let lens = |file: &str| match probe_with(Path::new(file), cancel) {
            Ok(Media::Video(clip)) => Some(Lens::File(file.into(), clip)),
            _ => None,
        };
        return Ok(files.split(';').filter_map(lens).collect());
    }
    Ok(cameras(cancel)?.into_iter().map(Lens::Camera).collect())
}

/// What each is called, where one is to be told from another.
fn labels(lenses: &[Lens]) -> Vec<String> {
    play::labels(&lenses.iter().map(Lens::name).collect::<Vec<_>>())
}

impl App {
    /// Starts what moves, in the place of what did before.
    pub(super) fn set_moving(self: &Arc<Self>, id: u64, found: Found) -> Kind {
        self.close_moving();
        let (slot, commands) = (Slot::new(id), self.commands.clone());
        let ready = {
            let slot = slot.clone();
            move || {
                let _ = commands.send(Command::Frame(slot.clone()));
            }
        };
        let app = self.clone();
        let tell = move |told| {
            let app = app.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if app.state().shown == id {
                    app.told(told);
                }
            });
        };
        let mut state = self.state();
        match found {
            Found::Video(reel, _) => {
                let clip = reel.clip().clone();
                let looping = !state.left.play_once;
                state.moving.player = Some(Player::play(reel, slot, looping, ready, tell));
                drop(state);
                let length = clip.duration.unwrap_or(0.0);
                self.state().moving.clip = Some(clip);
                self.with(|studio| {
                    studio.set_playing(true);
                    studio.set_looping(looping);
                    studio.set_at(0.0);
                    studio.set_from(0.0);
                    studio.set_until(length as f32);
                    studio.set_length(length as f32);
                });
                Kind::Video
            }
            Found::Camera(lenses, lens, live, _) => {
                state.moving.player = Some(Player::live(live, slot, ready, tell));
                state.left.camera = Some(lens.id().into());
                let row = |(other, label): (&Lens, String)| MenuRow {
                    text: label.into(),
                    checked: other.id() == lens.id(),
                    ..Default::default()
                };
                let rows: Vec<MenuRow> = lenses.iter().zip(labels(&lenses)).map(row).collect();
                (state.moving.lens, state.moving.lenses) = (Some(lens), lenses);
                drop(state);
                self.with(|studio| studio.set_cameras(ModelRc::new(VecModel::from(rows))));
                Kind::Camera
            }
            Found::Picture(_) | Found::Cameras(_) => Kind::Picture,
        }
    }

    /// Ends the playing, or switches the camera off. A recording is saved.
    fn close_moving(&self) {
        self.stop_recording();
        let mut state = self.state();
        let gone = (state.moving.player.take(), state.moving.lens.take(), state.moving.clip.take());
        drop(state);
        drop(gone);
    }

    fn told(self: &Arc<Self>, told: Told) {
        match told {
            Told::Stopped => {
                self.with(|studio| studio.set_playing(false));
                self.send(Command::CardsNow);
            }
            Told::Length(length) => self.with(|studio| {
                studio.set_length(length as f32);
                studio.set_until(length as f32);
            }),
            Told::Failed(e) => {
                let camera = self.state().moving.lens.is_some();
                if camera {
                    self.freeze();
                }
                self.with(|studio| studio.set_playing(false));
                fail(&e);
            }
        }
    }

    // The timeline.

    fn player<T>(&self, f: impl FnOnce(&Player) -> T) -> Option<T> {
        self.state().moving.player.as_ref().map(f)
    }

    pub fn toggle_playing(&self) {
        let Some(playing) = self.player(Player::toggle) else { return };
        self.with(|studio| studio.set_playing(playing));
        if !playing {
            self.send(Command::CardsNow);
        }
    }

    pub fn seek(&self, to: f32, held: bool) {
        self.player(|player| player.seek(to.into(), held));
    }

    /// By so many frames or seconds.
    pub fn step(&self, by: i32, seconds: bool) {
        let stopped = self.player(|player| {
            let (_, long) = player.at();
            player.step(f64::from(by) * if seconds { 1.0 } else { long });
            // Frame by frame there is nothing to see while it plays on.
            !seconds && player.set(|wanted| std::mem::replace(&mut wanted.playing, false))
        });
        if stopped == Some(true) {
            self.with(|studio| studio.set_playing(false));
        }
    }

    pub fn set_looping(&self, looping: bool) {
        self.player(|player| player.set(|wanted| wanted.looping = looping));
        {
            let mut state = self.state();
            (state.left.play_once, state.looping_chosen) = (!looping, true);
        }
        self.with(|studio| studio.set_looping(looping));
        self.save_soon();
    }

    /// Puts the start or the end of the part that plays at a second, and shows it.
    pub fn mark(&self, end: bool, to: f32, held: bool) {
        self.set_mark(end, to.into(), false);
        let part = self.player(|player| player.set(|wanted| wanted.part));
        if let Some((from, until)) = part {
            self.player(|player| player.seek(if end { until - player.at().1 } else { from }, held));
        }
    }

    /// The part starts or ends with the frame that is shown.
    pub fn mark_here(&self, end: bool) {
        if let Some((at, long)) = self.player(Player::at) {
            self.set_mark(end, if end { at + long } else { at }, true);
        }
    }

    /// `over` moves the other mark away where it is in the way.
    fn set_mark(&self, end: bool, to: f64, over: bool) {
        let length = self.state().moving.clip.as_ref().and_then(|clip| clip.duration);
        let part = self.player(|player| {
            let (_, long) = player.at();
            player.set(|wanted| {
                let (from, until) = &mut wanted.part;
                let last = length.unwrap_or(f64::INFINITY);
                if end {
                    if over && to <= *from {
                        *from = 0.0;
                    }
                    *until = to.max(*from + long).min(last);
                } else {
                    if over && to + long > *until {
                        *until = last;
                    }
                    *from = to.min(*until - long).max(0.0);
                }
                wanted.part
            })
        });
        if let Some((from, until)) = part {
            self.with(|studio| {
                studio.set_from(from as f32);
                if until.is_finite() {
                    studio.set_until(until as f32);
                }
            });
        }
    }

    /// Reads the video as sharp as so many columns need.
    pub(super) fn sharpen(state: &State, columns: u32) {
        if let (Some(player), Some(clip)) = (&state.moving.player, &state.moving.clip) {
            let (width, _) = state.turn.size((clip.width, clip.height));
            let most = play::most(clip.width.max(clip.height), width, columns);
            player.set(|wanted| wanted.most = most);
        }
    }

    /// Nothing is read or drawn while the window is minimised, but a recording goes on.
    pub fn hide(&self, hidden: bool) {
        self.player(|player| player.set(|wanted| wanted.hidden = hidden));
    }

    // The camera.

    /// The one used last, or the only one there is; else the user chooses.
    pub fn open_camera(self: &Arc<Self>) {
        let (last, on) = {
            let state = self.state();
            (state.left.camera.clone(), state.moving.lens.is_some())
        };
        if on {
            return;
        }
        self.read("the camera", move |cancel| {
            let lenses = lenses(cancel)?;
            let named: Vec<_> = lenses.iter().map(|lens| (lens.id(), lens.name())).collect();
            match (last.and_then(|last| play::known(&named, &last)), lenses.len()) {
                (Some(i), _) => switch_on(&lenses, i, cancel),
                (None, 1) => switch_on(&lenses, 0, cancel),
                (None, 0) => Err(Error {
                    message: "There is no camera. Plug one in, then try again.",
                    detail: "none is listed".into(),
                }),
                _ => Ok((PathBuf::new(), Found::Cameras(lenses))),
            }
        });
    }

    pub(super) fn choose_camera(&self, lenses: Vec<Lens>) {
        let names = labels(&lenses).into_iter().map(|label| MenuRow { text: label.into(), ..Default::default() });
        self.with(|studio| {
            studio.set_cameras(ModelRc::new(names.collect::<VecModel<_>>()));
            studio.set_choosing(true);
        });
        self.state().moving.lenses = lenses;
    }

    pub fn pick_camera(self: &Arc<Self>, i: usize) {
        let (lenses, on) = {
            let state = self.state();
            (state.moving.lenses.clone(), state.moving.lens.as_ref().map(|lens| lens.id().to_owned()))
        };
        if lenses.get(i).is_none_or(|lens| Some(lens.id()) == on.as_deref()) {
            return;
        }
        let label = labels(&lenses).swap_remove(i);
        self.read(&label, move |cancel| switch_on(&lenses, i, cancel));
    }

    /// The frame that is shown becomes a picture, and the camera goes off.
    fn freeze(&self) {
        self.close_moving();
        let name = "Camera picture";
        self.state().file = name.into();
        self.with(|studio| {
            studio.set_kind(Kind::Picture);
            studio.set_name(name.into());
        });
        self.send(Command::CardsNow);
    }

    pub fn take_picture(self: &Arc<Self>) {
        if self.state().moving.lens.is_none() {
            return;
        }
        self.freeze();
        let app = self.clone();
        kit(|kit| kit.toast_with("Took a picture", "Back to the camera", move || app.open_camera()));
    }

    // Saving and recording.

    /// The name to propose for a recording, if one can start now.
    pub fn recording_name(&self, end: &str) -> Option<(PathBuf, String)> {
        let state = self.state();
        if state.moving.job.is_some() || state.moving.lens.is_none() {
            return None;
        }
        let folder = state.left.folder.clone().unwrap_or_default();
        let name = save::free(&folder, "Camera", end);
        Some((folder, name))
    }

    pub(super) fn has_sound(&self) -> bool {
        self.state().moving.clip.as_ref().is_some_and(|clip| clip.sound)
    }

    pub fn save_video(&self, path: PathBuf, size: Size) {
        let order = {
            let state = self.state();
            let (Some(player), Some(clip)) = (&state.moving.player, &state.moving.clip) else { return };
            let (part, most) = player.set(|wanted| (wanted.part, wanted.most));
            Order { source: state.file.clone(), clip: clip.clone(), part, most }
        };
        if let Some(job) = self.start_job(path, size, false) {
            self.progress(&Progress::Saving(Some(0.0), None));
            self.send(Command::Save(order, job));
        }
    }

    pub fn record(&self, path: PathBuf) {
        // The ending says which of the two it becomes.
        if !export::ends_in(&path, Format::Mp4) && !export::ends_in(&path, Format::Gif) {
            let ending = export::ending(&path);
            let text = format!("{ending}, but a recording needs .mp4 or .gif. Nothing was recorded.");
            return kit(|kit| kit.error(&text));
        }
        // The camera may have gone while the dialog was open.
        if self.state().moving.lens.is_none() {
            return;
        }
        if let Some(job) = self.start_job(path, Size::Medium, true) {
            let (sender, frames) = sync_channel(WAITING);
            self.progress(&Progress::Recorded(0.0));
            self.send(Command::Record(frames, job));
            self.player(|player| player.set(|wanted| wanted.recorder = Some(sender)));
        }
    }

    fn start_job(&self, path: PathBuf, size: Size, recording: bool) -> Option<Arc<Job>> {
        let mut state = self.state();
        if state.moving.job.is_some() {
            return None;
        }
        let job = Job::new(path, size, recording);
        state.moving.job = Some(job.clone());
        drop(state);
        self.with(|studio| {
            studio.set_recording(recording);
            studio.set_saving(!recording);
            studio.set_saving_recording(recording);
        });
        self.mark_history();
        Some(job)
    }

    pub fn stop_recording(&self) {
        let Some(job) = self.state().moving.job.clone().filter(|job| job.recording) else { return };
        // First of all: what is looked at from here on is not part of it.
        job.stop();
        self.player(|player| player.set(|wanted| wanted.recorder = None));
        self.with(|studio| {
            studio.set_recording(false);
            studio.set_saving(true);
        });
        self.mark_history();
        self.progress(&Progress::Finishing);
    }

    /// Gives up on what is being saved. Not on a recording: it can't be made again.
    pub fn cancel_job(&self) {
        // Not under the lock: it waits for FFmpeg to end.
        let job = self.state().moving.job.clone().filter(|job| !job.recording);
        if let Some(job) = job {
            job.cancel();
        }
    }

    pub(super) fn progress(&self, now: &Progress) {
        self.with(|studio| match now {
            Progress::Saving(share, left) => {
                studio.set_saved_share(share.unwrap_or(0.0));
                // Never "100" before it is there.
                let percent = share.map_or(0, |share| (share * 100.0).min(99.0) as u32);
                studio.set_saving_text(format!("Saving {percent}%").into());
                studio.set_saving_left(left.map_or(SharedString::new(), |left| time_left(left).into()));
            }
            Progress::Recorded(seconds) => studio.set_recorded(play::time(*seconds, 60.0).into()),
            Progress::Finishing => {
                studio.set_saved_share(1.0);
                studio.set_saving_text("Finishing".into());
                studio.set_saving_left(SharedString::new());
            }
        });
    }

    pub(super) fn saved(self: &Arc<Self>, path: PathBuf, saved: Result<Saved, Error>) {
        self.player(|player| player.set(|wanted| wanted.recorder = None));
        let closing = {
            let mut state = self.state();
            state.moving.job = None;
            std::mem::take(&mut state.moving.closing)
        };
        self.with(|studio| {
            studio.set_saving(false);
            studio.set_recording(false);
            studio.set_closing(false);
        });
        self.mark_history();
        let text = match saved {
            Ok(Saved::Whole) => format!("Saved {}", name(&path)),
            Ok(Saved::Silent) => format!("Saved {}, but without its sound", name(&path)),
            Ok(Saved::Cancelled) => String::new(),
            // Where it is has to be read: the window stays, also if it was to close.
            Ok(Saved::Elsewhere(at)) => {
                let text = format!("Glyph couldn't write {}. The recording is at {}.", name(&path), at.display());
                return kit(|kit| kit.error_with(&text, "Show in folder", move || show_in_folder(&at)));
            }
            Ok(Saved::Cut(at)) => {
                let text = format!("The recording broke off. What was saved of it is at {}.", at.display());
                return kit(|kit| kit.error_with(&text, "Show in folder", move || show_in_folder(&at)));
            }
            Err(e) => return fail(&e),
        };
        if closing {
            self.close_window();
        } else if text.is_empty() {
            kit(|kit| kit.toast("Stopped. Nothing was saved."));
        } else {
            kit(|kit| kit.toast_with(&text, "Show in folder", move || show_in_folder(&path)));
        }
    }

    // Closing.

    /// A still is written, or could not be: a window that waited for it closes, or stays to say why.
    pub(super) fn exported(self: &Arc<Self>, path: PathBuf, written: Result<(), Error>) {
        self.with(|studio| studio.set_exporting(false));
        let close = {
            let mut state = self.state();
            if written.is_err() {
                state.moving.closing = false;
            }
            state.moving.job.is_none() && std::mem::take(&mut state.moving.closing)
        };
        match written {
            Ok(()) if close => self.close_window(),
            Ok(()) => kit(|kit| {
                kit.toast_with(&format!("Saved {}", name(&path)), "Show in folder", move || show_in_folder(&path));
            }),
            Err(e) => fail(&e),
        }
    }

    fn exporting(&self) -> bool {
        self.window.upgrade().is_some_and(|window| Studio::get(&window).get_exporting())
    }

    /// Whether the window may close now; else it asks, or closes once a still is written.
    pub fn may_close(&self) -> bool {
        let recording = self.state().moving.job.as_ref().map(|job| job.recording);
        if let Some(recording) = recording {
            self.with(|studio| {
                studio.set_closing_recording(recording);
                studio.set_closing(true);
            });
            return false;
        }
        // Also when the close has to wait: no camera is to come on once it was asked for.
        self.give_up_opening();
        if self.exporting() {
            self.state().moving.closing = true;
            return false;
        }
        self.close_moving();
        true
    }

    /// A recording is saved before the window closes; a video that is being saved is given up on.
    pub fn close_anyway(self: &Arc<Self>) {
        self.give_up_opening();
        let Some(job) = self.state().moving.job.clone() else { return self.close_window() };
        self.state().moving.closing = true;
        if job.recording {
            self.stop_recording();
        } else {
            job.cancel();
        }
    }

    /// Or once the still that is being written is there.
    fn close_window(self: &Arc<Self>) {
        if self.exporting() {
            self.state().moving.closing = true;
            return;
        }
        self.give_up_opening();
        self.close_moving();
        self.save(true);
        if let Some(window) = self.window.upgrade() {
            let _ = window.hide();
        }
    }
}

fn switch_on(lenses: &[Lens], i: usize, cancel: &Cancellers) -> Result<(PathBuf, Found), Error> {
    let lens = &lenses[i];
    let (live, frame) = Live::open(lens, CAMERA_SIDE, cancel)?;
    Ok((labels(lenses).swap_remove(i).into(), Found::Camera(lenses.to_vec(), lens.clone(), live, frame)))
}

fn time_left(left: Duration) -> String {
    match left.as_secs() {
        seconds @ 0..60 => format!("{} s left", seconds.max(1)),
        seconds => format!("{} min left", seconds.div_ceil(60)),
    }
}
