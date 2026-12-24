//! Videos of characters: a video saved, a camera recorded. Each has threads and a renderer of its own, so that the
//! preview goes on beside it and nothing depends on the window being drawn.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, sync_channel},
    },
    time::{Duration, Instant},
};

use engine::{
    Error, Frame,
    font::Fonts,
    look::Look,
    media::{Canceller, Clip, Movie, Saved, Video},
};
use slint::wgpu_30::wgpu;

use crate::{
    settings::Turn,
    worker::{Drawer, EXPORTED_CELL, exported, largest, turned},
};

/// Players show nothing larger than 4K, and not all of them that.
const MOST: u32 = 3840;
/// A GIF: its width, pixels across for a character at least, and the most frames in a second.
const GIF: u32 = 960;
const GIF_CELL: u32 = 6;
const GIF_RATE: (u32, u32) = (25, 1);
const RECORDED_RATE: (u32, u32) = (30, 1);
/// Frames that wait between two threads.
const WAITING: usize = 2;
/// Before that the time left is a guess.
const RELIABLE: Duration = Duration::from_secs(2);
const OFTEN: Duration = Duration::from_millis(100);

/// What every drawing needs.
#[derive(Clone)]
pub struct Tools {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub fonts: Arc<Fonts>,
}

/// A video that is being made.
pub struct Job {
    pub path: PathBuf,
    /// Of a camera, so there is no second chance.
    pub recording: bool,
    /// How it is drawn. A recording follows it.
    pub view: Mutex<(Look, Turn)>,
    cancelled: AtomicBool,
    cancellers: Mutex<Vec<Canceller>>,
}

impl Job {
    pub fn new(path: PathBuf, recording: bool) -> Arc<Self> {
        let cancelled = AtomicBool::new(false);
        Arc::new(Self { path, recording, view: Mutex::default(), cancelled, cancellers: Mutex::default() })
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.cancellers.lock().unwrap_or_else(PoisonError::into_inner).iter().for_each(Canceller::cancel);
    }

    fn cancels(&self, canceller: Canceller) {
        let mut cancellers = self.cancellers.lock().unwrap_or_else(PoisonError::into_inner);
        if self.cancelled.load(Ordering::SeqCst) {
            canceller.cancel();
        }
        cancellers.push(canceller);
    }

    fn view(&self) -> (Look, Turn) {
        self.view.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn gif(&self) -> bool {
        self.path.extension().is_some_and(|e| e.eq_ignore_ascii_case("gif"))
    }
}

/// The video to save.
pub struct Order {
    pub source: PathBuf,
    pub clip: Clip,
    pub part: (f64, f64),
    /// The size the preview reads it at: the same pixels give the same characters.
    pub most: u32,
}

pub enum Progress {
    /// The part that is done, where the whole is known, and the time left once that can be told.
    Saving(Option<f32>, Option<Duration>),
    /// Seconds.
    Recorded(f64),
    /// All frames are in.
    Finishing,
}

/// Waits until it is saved, and makes nothing after a cancel.
pub fn save(tools: &Tools, order: &Order, job: &Job, tell: &(impl Fn(Progress) + Sync)) -> Result<Saved, Error> {
    let (look, turn) = job.view();
    let mut clip = order.clip.clone();
    if job.gif() && clip.rate.0 * GIF_RATE.1 > GIF_RATE.0 * clip.rate.1 {
        clip.rate = GIF_RATE;
    }
    let mut video = Video::open(&clip, order.part.0, order.most)?;
    job.cancels(video.canceller());
    let mut first = Frame::default();
    let Some(from) = video.read(&mut first)? else { return Ok(Saved::Cancelled) };
    let seconds = order.part.1 - from;
    let rate = f64::from(clip.rate.0) / f64::from(clip.rate.1);
    let total = seconds.is_finite().then(|| (seconds * rate).round().max(1.0) as u64);

    let size = turn.size((clip.width, clip.height));
    let mut drawer = Drawer::new(&tools.device, &tools.queue);
    let grid = grid(tools, &look, size, job.gif())?;
    let sound = (clip.sound && !job.gif()).then_some((order.source.as_path(), from));
    let mut movie = Movie::create(&job.path, grid.size(), clip.rate, sound)?;
    job.cancels(movie.canceller());

    let (frames, to_draw) = sync_channel::<Frame>(WAITING);
    let (drawn, to_write) = sync_channel::<Frame>(WAITING);
    let movie = std::thread::scope(|scope| {
        let reading = scope.spawn(move || {
            let mut frame = first;
            for count in 1.. {
                if frames.send(frame).is_err() || total == Some(count) {
                    break;
                }
                frame = Frame::default();
                if video.read(&mut frame)?.is_none() {
                    break;
                }
            }
            Ok::<(), Error>(())
        });
        let writing = scope.spawn(move || {
            let (started, mut told) = (Instant::now(), Instant::now());
            for (count, frame) in (1u64..).zip(to_write) {
                movie.write(&frame)?;
                if told.elapsed() >= OFTEN {
                    told = Instant::now();
                    let share = total.map(|total| count as f32 / total as f32);
                    let left = share.map(|share| started.elapsed().mul_f32((1.0 - share).max(0.0) / share));
                    tell(Progress::Saving(share, left.filter(|_| started.elapsed() >= RELIABLE)));
                }
            }
            Ok::<Movie, Error>(movie)
        });
        let drawing = (move || {
            for frame in to_draw {
                drawer.renderer.set_picture(&turned(&frame, turn));
                drawer.draw(&tools.fonts, &look, grid, true)?;
                if drawn.send(drawer.renderer.read()).is_err() {
                    break;
                }
            }
            Ok::<(), Error>(())
        })();
        let movie = writing.join().expect("the writing goes on")?;
        reading.join().expect("the reading goes on")?;
        drawing.map(|()| movie)
    })?;
    tell(Progress::Finishing);
    movie.finish()
}

/// Goes on until no more frames can come. They have the seconds they came at.
pub fn record(
    tools: &Tools,
    frames: &Receiver<(f64, Frame)>,
    job: &Job,
    tell: &impl Fn(Progress),
) -> Result<Saved, Error> {
    let Ok((seconds, mut frame)) = frames.recv() else { return Ok(Saved::Cancelled) };
    let (look, turn) = job.view();
    let size = grid(tools, &look, turn.size((frame.width, frame.height)), job.gif())?.size();
    let rate = if job.gif() { GIF_RATE } else { RECORDED_RATE };
    let mut movie = Movie::create(&job.path, size, rate, None)?;
    job.cancels(movie.canceller());
    let mut drawer = Drawer::new(&tools.device, &tools.queue);
    let mut pace = Pace { rate: f64::from(rate.0) / f64::from(rate.1), start: seconds, written: 0 };
    loop {
        // Each is on show until the next one came.
        let next = frames.recv().ok();
        let times = next.as_ref().map_or(1, |(seconds, _)| pace.times(*seconds));
        if times > 0 {
            let (look, turn) = job.view();
            let picture = turned(&frame, turn);
            let aspect = tools.fonts.aspect(&look.font, look.line_height)?;
            let grid = largest((picture.width, picture.height), look.columns, aspect, size);
            drawer.renderer.set_picture(&picture);
            drawer.draw(&tools.fonts, &look, grid, true)?;
            let drawn = laid(drawer.renderer.read(), size, look.ground);
            for _ in 0..times {
                movie.write(&drawn)?;
            }
            tell(Progress::Recorded(pace.written as f64 / pace.rate));
        }
        match next {
            Some((_, next)) => frame = next,
            None => break,
        }
    }
    tell(Progress::Finishing);
    movie.finish()
}

/// Makes frames that came at uneven times into a constant rate.
struct Pace {
    /// Frames in a second.
    rate: f64,
    start: f64,
    written: u64,
}

impl Pace {
    /// How often to write a frame that was on show until this second: 0 for one too many.
    fn times(&mut self, until: f64) -> u64 {
        let due = ((until - self.start) * self.rate).round() as u64;
        let times = due.saturating_sub(self.written);
        self.written += times;
        times
    }
}

fn grid(tools: &Tools, look: &Look, picture: (u32, u32), gif: bool) -> Result<engine::grid::Grid, Error> {
    let aspect = tools.fonts.aspect(&look.font, look.line_height)?;
    Ok(if gif {
        let most = GIF.max(look.columns * GIF_CELL);
        largest(picture, look.columns, aspect, (most, most))
    } else {
        exported(picture, look.columns, aspect, EXPORTED_CELL, MOST)
    })
}

/// In the middle of a frame of this size: another look has other cells, but a video keeps its size.
fn laid(frame: Frame, (width, height): (u32, u32), [r, g, b]: [u8; 3]) -> Frame {
    if (frame.width, frame.height) == (width, height) {
        return frame;
    }
    let mut rgba = [r, g, b, 255].repeat((width * height) as usize);
    let left = (width.saturating_sub(frame.width) / 2) as usize * 4;
    let top = (height.saturating_sub(frame.height) / 2) as usize;
    let row = frame.width.min(width) as usize * 4;
    let rows = rgba.chunks_exact_mut(width as usize * 4).skip(top);
    for (to, from) in rows.zip(frame.rgba.chunks_exact(frame.width as usize * 4)) {
        to[left..left + row].copy_from_slice(&from[..row]);
    }
    Frame { width, height, rgba }
}

/// `folder` with "stem.end", or the first "stem 2.end" that is free.
pub fn free(folder: &Path, stem: &str, end: &str) -> String {
    let name = |n: u32| if n == 1 { format!("{stem}.{end}") } else { format!("{stem} {n}.{end}") };
    (1..).map(name).find(|name| !folder.join(name).exists()).expect("numbers don't end")
}
