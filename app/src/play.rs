//! What moves: a clock that says which moment of a video it is, and the threads that have the frame of that moment
//! ready. A camera has no clock: its newest frame is the one to show.

use std::{
    path::Path,
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc::SyncSender},
    time::{Duration, Instant},
};

use engine::{
    Error, Frame,
    media::{Camera, Canceller, Cancellers, Clip, Video},
};

/// A file that is read slower than it plays goes on where the clock is once it is this far behind.
const BEHIND: f64 = 1.0;
/// Something new is shown at least this often, late or not.
const STALE: Duration = Duration::from_millis(100);
/// So long before the end of the part, its start is made ready.
const AHEAD: f64 = 1.5;
/// Frames that are read through sooner than the file is opened again.
const NEAR: f64 = 8.0;
/// So much longer than its pictures the sound of a file may be.
const TAIL: f64 = 2.0;

/// The second that is due.
#[derive(Default)]
pub struct Clock {
    at: f64,
    /// While it runs.
    since: Option<Instant>,
}

impl Clock {
    fn now(&self, now: Instant) -> f64 {
        self.at + self.since.map_or(0.0, |since| now.saturating_duration_since(since).as_secs_f64())
    }

    fn set(&mut self, at: f64, now: Instant) {
        self.at = at;
        self.since = self.since.map(|_| now);
    }

    fn run(&mut self, run: bool, now: Instant) {
        if run != self.since.is_some() {
            self.at = self.now(now);
            self.since = run.then_some(now);
        }
    }
}

#[derive(Debug, PartialEq)]
enum Due {
    In(Duration),
    Now,
    /// The one after it is due already.
    Past,
    /// Reading can't keep up.
    Lost,
}

/// Whether the frame of `seconds`, on show for `long`, is due when the clock says `clock`.
fn due(seconds: f64, long: f64, clock: f64) -> Due {
    let late = clock - seconds;
    if late < 0.0 {
        Due::In(Duration::from_secs_f64((-late).min(1.0)))
    } else if late >= BEHIND.max(2.0 * long) {
        Due::Lost
    } else if late >= long {
        Due::Past
    } else {
        Due::Now
    }
}

/// A frame on its way to the drawing. There is only room for one: a newer one takes its place.
pub struct Slot {
    /// Which of the things opened so far it is of.
    pub id: u64,
    moment: Mutex<Option<Moment>>,
}

pub struct Moment {
    /// Shared, not copied: the recorder of a camera takes it too.
    pub frame: Arc<Frame>,
    pub seconds: f64,
    /// Not the one after the last: nothing of that is to be kept.
    pub fresh: bool,
}

impl Slot {
    pub fn new(id: u64) -> Arc<Self> {
        Arc::new(Self { id, moment: Mutex::default() })
    }

    pub fn take(&self) -> Option<Moment> {
        lock(&self.moment).take()
    }

    /// Whether the drawing must be told, as nothing was waiting.
    fn put(&self, mut moment: Moment) -> bool {
        let mut slot = lock(&self.moment);
        moment.fresh |= slot.as_ref().is_some_and(|before| before.fresh);
        slot.replace(moment).is_none()
    }
}

/// What the thread is to do. `Player::set` changes it.
pub struct Wanted {
    pub playing: bool,
    /// The window is minimised.
    pub hidden: bool,
    /// The timeline is held.
    held: bool,
    pub looping: bool,
    /// The part that plays; the end is the first second no longer in it.
    pub part: (f64, f64),
    /// The longest side of the frames.
    pub most: u32,
    /// Takes the frames of a camera with their times too.
    pub recorder: Option<SyncSender<(f64, Arc<Frame>)>>,
    clock: Clock,
    /// The second of the frame shown last.
    at: f64,
    seek: Option<f64>,
    landing: bool,
    reading: Option<Canceller>,
    gone: bool,
}

impl Wanted {
    fn runs(&self) -> bool {
        self.playing && !self.hidden && !self.held && !self.landing
    }
}

pub enum Told {
    /// It came to the end of the part and stopped there.
    Stopped,
    /// How long it is, for a file that could not say.
    Length(f64),
    Failed(Error),
}

struct Shared {
    wanted: Mutex<Wanted>,
    changed: Condvar,
}

/// Dropping it ends the reading and switches a camera off.
pub struct Player {
    shared: Arc<Shared>,
    /// Seconds a frame is on show.
    long: f64,
}

impl Player {
    /// `ready` says that a frame is in the slot.
    pub fn play(
        reel: Reel,
        slot: Arc<Slot>,
        looping: bool,
        ready: impl Fn() + Send + 'static,
        tell: impl Fn(Told) + Send + 'static,
    ) -> Self {
        let part = (0.0, reel.clip.duration.unwrap_or(f64::INFINITY));
        let player = Self::new(reel.video.as_ref(), reel.seconds, part, reel.most, reel.long);
        player.set(|wanted| wanted.looping = looping);
        let shared = player.shared.clone();
        std::thread::spawn(move || run(&shared, reel, &slot, &ready, &tell));
        player
    }

    pub fn live(
        mut live: Live,
        slot: Arc<Slot>,
        ready: impl Fn() + Send + 'static,
        tell: impl Fn(Told) + Send + 'static,
    ) -> Self {
        let player = Self::new(Some(&live.video), 0.0, (0.0, f64::INFINITY), 0, 0.0);
        let shared = player.shared.clone();
        std::thread::spawn(move || {
            loop {
                let mut frame = Frame::default();
                let read = live.read(&mut frame);
                let wanted = lock(&shared.wanted);
                if wanted.gone {
                    return;
                }
                match read {
                    Ok(Some(seconds)) => {
                        let frame = Arc::new(frame);
                        if let Some(recorder) = &wanted.recorder {
                            // One that finds no room is made up for by the one before it.
                            let _ = recorder.try_send((seconds, frame.clone()));
                        }
                        if !wanted.hidden && slot.put(Moment { frame, seconds, fresh: false }) {
                            ready();
                        }
                    }
                    Ok(None) => return,
                    Err(e) => {
                        drop(wanted);
                        return tell(Told::Failed(e));
                    }
                }
            }
        });
        player
    }

    fn new(video: Option<&Video>, at: f64, part: (f64, f64), most: u32, long: f64) -> Self {
        let wanted = Wanted {
            playing: true,
            hidden: false,
            held: false,
            looping: true,
            part,
            most,
            recorder: None,
            clock: Clock { at, since: None },
            at,
            seek: None,
            landing: false,
            reading: video.map(Video::canceller),
            gone: false,
        };
        Self { shared: Arc::new(Shared { wanted: Mutex::new(wanted), changed: Condvar::new() }), long }
    }

    pub fn set<T>(&self, change: impl FnOnce(&mut Wanted) -> T) -> T {
        let answer = change(&mut lock(&self.shared.wanted));
        self.shared.changed.notify_all();
        answer
    }

    /// Plays or stops. At the end of the part, and before it, it starts with the part.
    pub fn toggle(&self) -> bool {
        self.set(|wanted| {
            wanted.playing = !wanted.playing;
            let at = wanted.seek.unwrap_or(wanted.at);
            if wanted.playing && (at + 1.5 * self.long >= wanted.part.1 || at + 0.5 * self.long < wanted.part.0) {
                wanted.seek = Some(wanted.part.0);
            }
            wanted.playing
        })
    }

    /// Shows the frame of this second. While the timeline is `held` the clock stands, and a frame that is on its way
    /// may still land, so that there is always something to see; else only the last one asked for does.
    pub fn seek(&self, to: f64, held: bool) {
        self.set(|wanted| {
            wanted.held = held;
            wanted.seek = Some(to.max(0.0));
            if let Some(reading) = wanted.reading.as_ref().filter(|_| wanted.landing && !held) {
                reading.cancel();
            }
        });
    }

    /// Forward or back from where it is, or is going.
    pub fn step(&self, seconds: f64) {
        let to = self.set(|wanted| wanted.seek.unwrap_or(wanted.at)) + seconds;
        self.seek(to, false);
    }

    /// The second of the frame shown last, and how long each is on show.
    pub fn at(&self) -> (f64, f64) {
        (self.set(|wanted| wanted.at), self.long)
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let reading = self.set(|wanted| {
            wanted.gone = true;
            wanted.recorder = None;
            wanted.reading.take()
        });
        if let Some(reading) = reading {
            reading.cancel();
        }
    }
}

/// A video file being read, with the frame read last.
pub struct Reel {
    clip: Clip,
    most: u32,
    long: f64,
    /// None once reading failed.
    video: Option<Video>,
    /// The start of the part, ready for the next time round, and which second that is.
    ahead: Option<(f64, Video)>,
    frame: Frame,
    seconds: f64,
    /// The one read last was the last of the file.
    ended: bool,
}

impl Reel {
    /// With its first frame.
    pub fn open(clip: Clip, most: u32, cancel: &Cancellers) -> Result<(Self, Frame), Error> {
        let mut video = Video::open(&clip, 0.0, most)?;
        cancel.add(video.canceller());
        let mut first = Frame::default();
        let seconds = video.first(&mut first)?;
        let long = f64::from(clip.rate.1) / f64::from(clip.rate.0);
        let frame = Frame::default();
        Ok((Self { clip, most, long, video: Some(video), ahead: None, frame, seconds, ended: false }, first))
    }

    pub fn clip(&self) -> &Clip {
        &self.clip
    }

    /// Whether the frame read last is on show at this second.
    fn shows(&self, at: f64) -> bool {
        (self.seconds - 1e-6..self.seconds + self.long - 1e-6).contains(&at)
    }

    fn read(&mut self) -> Result<bool, Error> {
        let Some(video) = &mut self.video else { return Ok(false) };
        match video.read(&mut self.frame) {
            Ok(Some(seconds)) => {
                self.seconds = seconds;
                Ok(true)
            }
            Ok(None) => Ok(false),
            Err(e) => {
                self.video = None;
                Err(e)
            }
        }
    }

    /// Goes to this second, reading on if it is near. Whether there is a frame.
    fn go(&mut self, to: f64, most: u32, shared: &Shared) -> Result<bool, Error> {
        let near = to - self.seconds;
        if self.most == most && !self.ended && self.video.is_some() && near >= 0.0 && near < NEAR * self.long {
            while !self.shows(to) {
                if !self.read()? {
                    return Ok(false);
                }
            }
            return Ok(true);
        }
        let ready = self.ahead.take().filter(|(from, _)| self.most == most && *from == to);
        self.most = most;
        let video = match ready {
            Some((_, video)) => video,
            None => Video::open(&self.clip, to, most)?,
        };
        {
            let mut wanted = lock(&shared.wanted);
            if wanted.gone || (wanted.seek.is_some() && !wanted.held) {
                return Ok(false);
            }
            wanted.reading = Some(video.canceller());
        }
        self.video = Some(video);
        self.ended = false;
        if self.read()? {
            return Ok(true);
        }
        let last = self.clip.duration.unwrap_or(0.0);
        if to < last - TAIL || last <= TAIL || self.video.as_ref().is_none_or(|video| video.canceller().cancelled()) {
            return Ok(false);
        }
        // The sound goes on after the pictures: the last of them is on show.
        self.video = Some(Video::open(&self.clip, last - TAIL, most)?);
        let mut any = false;
        while self.read()? {
            any = true;
        }
        self.ended = any;
        Ok(any)
    }
}

enum Todo {
    Read,
    Show,
    Go(f64, u32),
}

fn run(shared: &Shared, mut reel: Reel, slot: &Slot, ready: &impl Fn(), tell: &impl Fn(Told)) {
    // Whether the frame of the reel has yet to be shown.
    let mut pending = false;
    let mut shown = Instant::now();
    loop {
        let mut wanted = lock(&shared.wanted);
        let todo = loop {
            let now = Instant::now();
            if wanted.gone {
                return;
            }
            if wanted.seek.is_none() && (wanted.most != reel.most || (reel.video.is_none() && wanted.playing)) {
                wanted.seek = Some(wanted.at);
            }
            // Let go of where it already is.
            if !pending
                && reel.video.is_some()
                && wanted.most == reel.most
                && wanted.seek.is_some_and(|to| reel.shows(to))
            {
                wanted.seek = None;
                wanted.clock.set(reel.seconds, now);
            }
            wanted.landing = wanted.seek.is_some();
            let runs = wanted.runs();
            wanted.clock.run(runs, now);
            if let Some(to) = wanted.seek.take() {
                break Todo::Go(to, wanted.most);
            }
            if !runs {
                wanted = shared.changed.wait(wanted).unwrap_or_else(PoisonError::into_inner);
                continue;
            }
            let clock = wanted.clock.now(now);
            let end = if reel.ended { wanted.part.1.min(reel.seconds + reel.long) } else { wanted.part.1 };
            let wait = if reel.ended || (pending && reel.seconds > end - reel.long / 2.0) {
                if clock >= end {
                    if wanted.looping {
                        wanted.seek = Some(wanted.part.0);
                    } else {
                        wanted.playing = false;
                        tell(Told::Stopped);
                    }
                    continue;
                }
                Duration::from_secs_f64((end - clock).min(1.0))
            } else if !pending {
                break Todo::Read;
            } else {
                match due(reel.seconds, reel.long, clock) {
                    Due::In(wait) => wait,
                    Due::Now => break Todo::Show,
                    Due::Past if shown.elapsed() > STALE => break Todo::Show,
                    Due::Past => break Todo::Read,
                    Due::Lost => {
                        wanted.seek = Some(clock);
                        continue;
                    }
                }
            };
            wanted = shared.changed.wait_timeout(wanted, wait).unwrap_or_else(PoisonError::into_inner).0;
        };
        let part = wanted.part;
        let clock = wanted.clock.now(Instant::now());
        let again = wanted.looping && reel.ahead.is_none() && clock > part.1 - AHEAD;
        drop(wanted);

        let read = match todo {
            Todo::Read => {
                if again {
                    // If that fails, so will the opening of it when it is due.
                    reel.ahead = Video::open(&reel.clip, part.0, reel.most).ok().map(|video| (part.0, video));
                }
                reel.read()
            }
            Todo::Show => Ok(true),
            Todo::Go(to, most) => reel.go(to, most, shared),
        };
        let landing = matches!(todo, Todo::Go(..));
        let mut wanted = lock(&shared.wanted);
        wanted.landing = false;
        match read {
            Ok(true) => {
                pending = matches!(todo, Todo::Read);
                if !pending {
                    wanted.at = reel.seconds;
                    if landing {
                        wanted.clock.set(reel.seconds, Instant::now());
                    }
                    drop(wanted);
                    shown = Instant::now();
                    let frame = Arc::new(std::mem::take(&mut reel.frame));
                    if slot.put(Moment { frame, seconds: reel.seconds, fresh: landing }) {
                        ready();
                    }
                }
            }
            // Ended for another seek, or for good.
            Ok(false) if wanted.gone || wanted.seek.is_some() => {}
            Ok(false) => {
                pending = false;
                reel.ended = true;
                if reel.clip.duration.is_none() && !landing {
                    let length = reel.seconds + reel.long;
                    reel.clip.duration = Some(length);
                    wanted.part.1 = wanted.part.1.min(length);
                    drop(wanted);
                    tell(Told::Length(length));
                }
            }
            Err(e) => {
                pending = false;
                wanted.playing = false;
                drop(wanted);
                tell(Told::Failed(e));
            }
        }
    }
}

/// A camera that is on.
pub struct Live {
    video: Video,
    /// Debug builds take a video file for a camera: the file, the time its first frame came, and its longest side.
    file: Option<(Clip, Instant, f64, u32)>,
}

impl Live {
    /// With its first frame. A cancel of `cancel` keeps the camera off, or switches it off again.
    pub fn open(source: &Lens, most: u32, cancel: &Cancellers) -> Result<(Self, Frame), Error> {
        let mut live = match source {
            Lens::Camera(camera) => Self { video: Video::camera(camera, most, cancel)?, file: None },
            Lens::File(_, clip) => {
                let video = Video::open(clip, 0.0, most)?;
                cancel.add(video.canceller());
                Self { video, file: Some((clip.clone(), Instant::now(), 0.0, most)) }
            }
        };
        let mut frame = Frame::default();
        live.video.first(&mut frame)?;
        Ok((live, frame))
    }

    fn read(&mut self, frame: &mut Frame) -> Result<Option<f64>, Error> {
        let Some((clip, started, before, most)) = &mut self.file else { return self.video.read(frame) };
        let seconds = match self.video.read(frame)? {
            Some(seconds) => seconds,
            None if self.video.canceller().cancelled() => return Ok(None),
            None => {
                *before = started.elapsed().as_secs_f64();
                self.video = Video::open(clip, 0.0, *most)?;
                self.video.read(frame)?.unwrap_or(0.0)
            }
        };
        let seconds = seconds + *before;
        let early = seconds - started.elapsed().as_secs_f64();
        std::thread::sleep(Duration::from_secs_f64(early.max(0.0)));
        Ok(Some(seconds))
    }
}

/// What a camera's pictures come from.
#[derive(Clone)]
pub enum Lens {
    Camera(Camera),
    /// The path of a file. Only debug builds make one.
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    File(String, Clip),
}

impl Lens {
    pub fn name(&self) -> &str {
        match self {
            Self::Camera(camera) => &camera.name,
            Self::File(path, _) => Path::new(path).file_name().and_then(|name| name.to_str()).unwrap_or(path),
        }
    }

    /// Tells it from every other, also from one of the same name.
    pub fn id(&self) -> &str {
        match self {
            Self::Camera(camera) => camera.id(),
            Self::File(path, _) => path,
        }
    }
}

/// What cameras of these names are called: the second of a name is "W4GS (2)".
pub fn labels(names: &[&str]) -> Vec<String> {
    let label = |(i, name): (usize, &&str)| match names[..i].iter().filter(|other| *other == name).count() {
        0 => name.to_string(),
        before => format!("{name} ({})", before + 1),
    };
    names.iter().enumerate().map(label).collect()
}

/// Which of these cameras, each with its id and name, is the one used last: by its id, else by its name where only one
/// has it, as settings from before the ids say it.
pub fn known(cameras: &[(&str, &str)], last: &str) -> Option<usize> {
    cameras.iter().position(|(id, _)| *id == last).or_else(|| {
        let mut named = (0..cameras.len()).filter(|&i| cameras[i].1 == last);
        named.next().filter(|_| named.next().is_none())
    })
}

/// The longest side to read a picture at that has one of `longest` pixels, where so many columns go across `width` of
/// them: four pixels for each, and enough for the original not to look poor. In steps, as every change opens the file
/// again.
pub fn most(longest: u32, width: u32, columns: u32) -> u32 {
    let needed = u64::from(columns * 4) * u64::from(longest) / u64::from(width.max(1));
    // Rounded first: the step above 8192 is more than a GPU takes.
    (needed.min(8192) as u32).next_multiple_of(640).clamp(1280, 8192)
}

/// "1:02:03"; with tenths where the whole is less than a minute.
pub fn time(seconds: f64, whole: f64) -> String {
    let tenths = (seconds.max(0.0) * 10.0 + 1e-3) as u64;
    let (hours, minutes, rest) = (tenths / 36000, tenths / 600 % 60, tenths / 10 % 60);
    if whole >= 3600.0 || hours > 0 {
        format!("{hours}:{minutes:02}:{rest:02}")
    } else if whole >= 60.0 {
        format!("{minutes}:{rest:02}")
    } else {
        format!("{minutes}:{rest:02}.{}", tenths % 10)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_stands_while_paused_and_skips_what_is_late() {
        let start = Instant::now();
        let after = |ms| start + Duration::from_millis(ms);
        let mut clock = Clock::default();
        clock.run(true, start);
        clock.run(false, after(500));
        assert_eq!(clock.now(after(9000)), 0.5, "paused");
        clock.run(true, after(9000));
        assert_eq!(clock.now(after(9250)), 0.75, "it goes on where it stood");
        clock.set(3.0, after(9250));
        assert_eq!(clock.now(after(9500)), 3.25, "after a seek");

        let due = |frame| due(frame, 0.04, 3.25);
        assert_eq!(due(3.5), Due::In(Duration::from_millis(250)));
        assert_eq!((due(3.22), due(3.2), due(2.2)), (Due::Now, Due::Past, Due::Lost));
    }

    #[test]
    fn a_camera_is_found_by_its_id_and_twins_are_told_apart() {
        assert_eq!(labels(&["W4GS", "Cam", "W4GS"]), ["W4GS", "Cam", "W4GS (2)"]);
        let cameras = [("a", "W4GS"), ("b", "Cam"), ("c", "W4GS")];
        assert_eq!((known(&cameras, "c"), known(&cameras, "Cam")), (Some(2), Some(1)));
        assert_eq!(known(&cameras, "W4GS"), None, "which of the two is asked again");
        assert_eq!(most(20_000, 1920, 2000), 8192, "what a GPU takes");
    }

    #[test]
    fn times_are_as_long_as_the_whole() {
        assert_eq!((time(0.96, 1.0), time(7.3, 59.0)), ("0:00.9".into(), "0:07.3".into()));
        assert_eq!((time(7.9, 600.0), time(65.0, 7200.0)), ("0:07".into(), "0:01:05".into()));
        assert_eq!((time(7199.99, 7200.0), time(3725.0, 0.0)), ("1:59:59".into(), "1:02:05".into()));
    }
}
