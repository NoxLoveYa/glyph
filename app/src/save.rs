//! Videos of characters: a video saved, a camera recorded. Each has threads and a renderer of its own, so that the
//! preview goes on beside it and nothing depends on the window being drawn.

use std::{
    fs::File,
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
    grid::Grid,
    look::Look,
    media::{Cancellers, Clip, Movie, Saved, Video},
};
use slint::wgpu_30::wgpu;

use crate::{
    export::{self, Format, Size},
    settings::Turn,
    worker::{Aspect, Drawer, largest, turned},
};

/// The most frames in a second of a GIF.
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
    size: Size,
    /// Of a camera, so there is no second chance.
    pub recording: bool,
    /// How it is drawn. A recording follows the look, not the crop and turn.
    pub view: Mutex<(Look, Turn)>,
    /// Of a recording: what is looked at from then on is not part of it.
    stopped: AtomicBool,
    cancellers: Cancellers,
}

impl Job {
    pub fn new(path: PathBuf, size: Size, recording: bool) -> Arc<Self> {
        let (view, stopped, cancellers) = Default::default();
        Arc::new(Self { path, size, recording, view, stopped, cancellers })
    }

    pub fn cancel(&self) {
        self.cancellers.cancel();
    }

    /// The look that is on now, for a recording. A crop or a turn made meanwhile is not: it was taken as it started.
    pub fn follow(&self, look: &Look) {
        let mut view = self.view.lock().unwrap_or_else(PoisonError::into_inner);
        if !self.stopped.load(Ordering::SeqCst) {
            view.0 = look.clone();
        }
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
    }

    pub fn view(&self) -> (Look, Turn) {
        self.view.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn gif(&self) -> bool {
        self.path.extension().is_some_and(|e| e.eq_ignore_ascii_case("gif"))
    }

    fn grid(&self, tools: &Tools, look: &Look, picture: (u32, u32)) -> Result<Grid, Error> {
        let aspect = tools.fonts.aspect(look)?;
        let format = if self.gif() { Format::Gif } else { Format::Mp4 };
        Ok(export::grid(format, self.size, picture, look.columns, aspect))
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
    // Held from the start: the sound is to be that of these pictures, also if another file takes its name meanwhile.
    let source = File::open(&order.source).ok();
    let mut video = Video::open(&clip, order.part.0, order.most)?;
    job.cancellers.add(video.canceller());
    let mut first = Frame::default();
    // Pictures that start after the part ends are none of it.
    let Some(from) = video.read(&mut first)?.filter(|from| from + 1e-6 < order.part.1) else {
        if job.cancellers.cancelled() {
            return Ok(Saved::Cancelled);
        }
        return Err(Error {
            message: "The part you marked has no pictures, only sound. Mark another one.",
            detail: format!("no frame after {} s", order.part.0),
        });
    };
    let seconds = order.part.1 - from;
    let rate = f64::from(clip.rate.0) / f64::from(clip.rate.1);
    let total = seconds.is_finite().then(|| (seconds * rate).round().max(1.0) as u64);

    let size = turn.size((clip.width, clip.height));
    let mut drawer = Drawer::new(&tools.device, &tools.queue);
    let grid = job.grid(tools, &look, size)?;
    let sound = source.filter(|_| clip.sound && !job.gif()).map(|source| (source, from));
    let mut movie = Movie::create(&job.path, grid.size(), clip.rate, sound)?;
    job.cancellers.add(movie.canceller());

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
    if job.cancellers.cancelled() {
        return Ok(Saved::Cancelled);
    }
    tell(Progress::Finishing);
    movie.finish()
}

/// Goes on until no more frames can come. They have the seconds they came at. The size is that of `asked`, the view
/// there was when it was asked for; it is drawn with the look that is followed.
pub fn record(
    tools: &Tools,
    frames: &Receiver<(f64, Arc<Frame>)>,
    job: &Job,
    (look, turn): (Look, Turn),
    tell: &impl Fn(Progress),
) -> Result<Saved, Error> {
    let Ok((seconds, mut frame)) = frames.recv() else { return Ok(Saved::Cancelled) };
    let size = job.grid(tools, &look, turn.size((frame.width, frame.height)))?.size();
    let rate = if job.gif() { GIF_RATE } else { RECORDED_RATE };
    let mut movie = Movie::record(&job.path, size, rate)?;
    let mut drawer = Drawer::new(&tools.device, &tools.queue);
    let mut aspect = Aspect::default();
    let mut pace = Pace { rate: f64::from(rate.0) / f64::from(rate.1), start: seconds, written: 0 };
    // The last look that could be drawn, for when one can't: its font file may be gone.
    let mut good = look;
    let mut bad = None;
    let mut failure = None;
    loop {
        // Each is on show until the next one came.
        let next = frames.recv().ok();
        let times = next.as_ref().map_or(1, |(seconds, _)| pace.times(*seconds));
        if times > 0 {
            let (look, turn) = job.view();
            let picture = turned(&frame, turn);
            drawer.renderer.set_picture(&picture);
            let mut draw = |look: &Look| {
                let aspect = aspect.of(&tools.fonts, look)?;
                let grid = largest((picture.width, picture.height), look.columns, aspect, size);
                drawer.draw(&tools.fonts, look, grid, true)?;
                Ok::<Frame, Error>(laid(drawer.renderer.read(), size, look.ground))
            };
            let drawn = if bad.as_ref() == Some(&look) {
                draw(&good)
            } else {
                match draw(&look) {
                    Ok(drawn) => {
                        good = look;
                        Ok(drawn)
                    }
                    Err(e) => {
                        eprintln!("{e} ({})", e.detail);
                        bad = Some(look);
                        draw(&good)
                    }
                }
            };
            if let Err(e) = drawn.and_then(|drawn| (0..times).try_for_each(|_| movie.write(&drawn))) {
                failure = Some(e);
                break;
            }
            tell(Progress::Recorded(pace.written as f64 / pace.rate));
        }
        match next {
            Some((_, next)) => frame = next,
            None => break,
        }
    }
    tell(Progress::Finishing);
    let Some(failure) = failure else { return movie.finish() };
    // What there is until then is saved, and said to be only that.
    match movie.finish() {
        Ok(Saved::Whole) => Ok(Saved::Cut(job.path.clone())),
        Ok(Saved::Elsewhere(at)) => Ok(Saved::Cut(at)),
        Ok(saved) => Ok(saved),
        Err(_) => Err(failure),
    }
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

#[cfg(test)]
mod tests {
    use std::{
        pin::pin,
        process::Command,
        task::{Context, Poll, Waker},
    };

    use engine::{
        look::Font,
        media::{Media, probe},
    };

    use super::*;
    use crate::crop::Crop;

    fn now<T>(future: impl Future<Output = T>) -> T {
        let mut future = pin!(future);
        loop {
            if let Poll::Ready(value) = future.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
                return value;
            }
        }
    }

    #[test]
    fn uneven_frames_become_a_constant_rate() {
        let mut pace = Pace { rate: 10.0, start: 5.0, written: 0 };
        // Two at once, a long wait, then steady ones.
        let times: Vec<_> = [5.01, 5.1, 5.6, 5.7, 5.8].map(|until| pace.times(until)).into();
        assert_eq!(times, [0, 1, 5, 1, 1]);
        assert_eq!(pace.written, 8, "0.8 seconds");
    }

    // The only test here with a graphics device: two made side by side can hang.
    #[test]
    fn a_marked_second_is_saved_with_its_sound_and_a_cancel_leaves_nothing() {
        let folder = std::env::temp_dir().join(format!("glyph-save-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let source = folder.join("source.mp4");
        let made = Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=3"])
            .args(["-f", "lavfi", "-i", "sine=d=4", "-pix_fmt", "yuv420p"])
            .arg(&source)
            .status();
        assert!(made.unwrap().success());
        let clip = |path: &Path| match probe(path).unwrap() {
            Media::Video(clip) => clip,
            Media::Picture => panic!("a video"),
        };

        let adapter = now(wgpu::Instance::default().request_adapter(&Default::default())).expect("a graphics card");
        let (device, queue) = now(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .unwrap();
        let tools = Tools { device, queue, fonts: Arc::new(Fonts::load()) };
        let order = Order { source: source.clone(), clip: clip(&source), part: (1.0, 2.0), most: 1280 };

        let job = Job::new(folder.join("saved.mp4"), Size::Large, false);
        *job.view.lock().unwrap() = (Look { columns: 41, ..Look::default() }, Turn::default());
        assert_eq!(save(&tools, &order, &job, &|_| {}).unwrap(), Saved::Whole);
        let saved = clip(&job.path);
        assert!((saved.duration.unwrap() - 1.0).abs() < 0.1, "{:?}", saved.duration);
        assert!(saved.sound);
        assert_eq!(saved.rate, (30, 1));
        let grid = job.grid(&tools, &job.view().0, (320, 180)).unwrap();
        assert_eq!((saved.width, saved.height), export::pixels(Format::Mp4, grid), "as large as the dialog says");

        for end in ["mp4", "gif"] {
            let job = Job::new(folder.join(format!("cancelled.{end}")), Size::Medium, false);
            let cancel = |now| {
                if let Progress::Finishing = now {
                    job.cancel();
                }
            };
            assert_eq!(save(&tools, &order, &job, &cancel).unwrap(), Saved::Cancelled);
        }
        // Sound that goes on after the pictures.
        let order = Order { part: (3.5, 4.0), ..order };
        let job = Job::new(folder.join("sound.mp4"), Size::Medium, false);
        assert!(save(&tools, &order, &job, &|_| {}).unwrap_err().message.contains("only sound"));
        // And sound that starts before them: the first picture, at 0.4 s, is not part of the first 0.2 s.
        let late = folder.join("late.mp4");
        let made = Command::new("ffmpeg")
            .args(["-v", "error", "-itsoffset", "0.4", "-i"])
            .arg(&source)
            .args(["-f", "lavfi", "-i", "sine=d=4", "-map", "0:v", "-map", "1:a", "-c:v", "copy", "-c:a", "aac"])
            .arg(&late)
            .status();
        assert!(made.unwrap().success());
        let order = Order { source: late.clone(), clip: clip(&late), part: (0.0, 0.2), most: 1280 };
        let job = Job::new(folder.join("before.mp4"), Size::Medium, false);
        assert!(save(&tools, &order, &job, &|_| {}).unwrap_err().message.contains("only sound"));
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 3, "the sources and what was saved");

        // A recording of the left half of a camera, whose look turns into one that can't be drawn: it goes on with the
        // last one. Once it is stopped, another look is not its own.
        let job = Job::new(folder.join("camera.mp4"), Size::Medium, true);
        let turn = Turn { crop: Crop { right: 0.5, ..Crop::default() }, ..Turn::default() };
        let look = Look { columns: 40, ..Look::default() };
        *job.view.lock().unwrap() = (look.clone(), turn);
        // Another look before the camera's first frame is drawn with, but the size is that of the one asked with.
        let asked = job.grid(&tools, &look, turn.size((320, 180))).unwrap();
        job.follow(&Look { columns: 100, ..look.clone() });
        let (send, frames) = sync_channel(3);
        for seconds in [0.0, 0.5, 1.0] {
            let frame = Frame { width: 320, height: 180, rgba: vec![200; 320 * 180 * 4] };
            send.send((seconds, Arc::new(frame))).unwrap();
        }
        drop(send);
        let gone = Look { font: Font::File(folder.join("gone.ttf")), ..look.clone() };
        assert_eq!(record(&tools, &frames, &job, (look, turn), &|_| job.follow(&gone)).unwrap(), Saved::Whole);
        let recorded = clip(&job.path);
        assert!((recorded.duration.unwrap() - 31.0 / 30.0).abs() < 0.05, "{:?}", recorded.duration);
        assert_eq!((recorded.width, recorded.height), export::pixels(Format::Mp4, asked));
        assert!(recorded.width < recorded.height, "the half, not the whole: {}x{}", recorded.width, recorded.height);
        job.stop();
        job.follow(&Look::default());
        assert_eq!(job.view(), (gone, turn));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
