//! Webcams, through FFmpeg's DirectShow.

use std::io::BufReader;
use std::process::{ChildStdout, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::picture::scale_to_fit;
use super::process::{Cancellers, Process, ffmpeg};
use super::video::{Source, Video, output_pictures};
use super::{NO_CAMERA, NO_PICTURE, pam};
use crate::{Error, Frame};

#[derive(Clone, Debug, PartialEq)]
pub struct Camera {
    /// For a person to read.
    pub name: String,
    /// For DirectShow: its "alternative name", which tells two of the same kind apart.
    id: String,
}

/// So long a camera has for its first frame.
const FIRST_FRAME: Duration = Duration::from_secs(15);

impl Camera {
    /// What tells it from the others, also from one of the same name, and from one run of the app to the next.
    pub fn id(&self) -> &str {
        &self.id
    }
}

/// The webcams there are.
pub fn cameras(cancel: &Cancellers) -> Result<Vec<Camera>, Error> {
    let mut command = ffmpeg();
    command.args(["-loglevel", "info", "-list_devices", "true", "-f", "dshow", "-i", "dummy"]).stdin(Stdio::null());
    let output = cancel.output(&mut command)?;
    Ok(parse_cameras(&String::from_utf8_lossy(&output.stderr)))
}

/// Lines such as `[in#0 @ 0000] "Name" (video)`, each followed by `[in#0 @ 0000]   Alternative name "@device..."`.
fn parse_cameras(log: &str) -> Vec<Camera> {
    let mut cameras: Vec<Camera> = Vec::new();
    let mut in_video = false;
    for line in log.lines() {
        let Some((_, said)) = line.strip_prefix('[').and_then(|l| l.split_once("] ")) else { continue };
        if let Some(rest) = said.strip_prefix('"') {
            let named = rest.rsplit_once("\" (");
            in_video = named.is_some_and(|(_, kinds)| kinds.contains("video"));
            if let Some((name, _)) = named.filter(|_| in_video) {
                cameras.push(Camera { name: name.to_owned(), id: name.to_owned() });
            }
        } else if let Some(rest) = said.trim_start().strip_prefix("Alternative name \"")
            && let (true, Some(camera), Some(id)) = (in_video, cameras.last_mut(), rest.strip_suffix('"'))
        {
            camera.id = id.to_owned();
        }
    }
    // A colon ends the name in `video=...:audio=...`, and DirectShow has no way to write one.
    cameras.retain(|camera| !camera.id.contains(':'));
    cameras
}

/// The last frame a camera sent. A thread takes them as they come, so that none ever waits to be read.
#[derive(Default)]
pub(super) struct Newest {
    slot: Mutex<Slot>,
    changed: Condvar,
    /// How long the first one is waited for.
    patience: Duration,
}

#[derive(Default)]
struct Slot {
    frame: Frame,
    seconds: f64,
    fresh: bool,
    /// One has come.
    seen: bool,
    /// Set once no more will come.
    end: Option<Result<(), String>>,
}

impl Newest {
    fn fill(&self, mut pipe: BufReader<ChildStdout>) {
        let started = Instant::now();
        let mut frame = Frame::default();
        let end = loop {
            match pam::read(&mut pipe, &mut frame) {
                Ok(true) => {
                    let mut slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
                    std::mem::swap(&mut slot.frame, &mut frame);
                    (slot.seconds, slot.fresh, slot.seen) = (started.elapsed().as_secs_f64(), true, true);
                    self.changed.notify_all();
                }
                Ok(false) => break Ok(()),
                Err(e) => break Err(e.detail),
            }
        };
        self.slot.lock().unwrap_or_else(PoisonError::into_inner).end = Some(end);
        self.changed.notify_all();
    }

    pub(super) fn read(&self, process: &mut Process, frame: &mut Frame) -> Result<Option<f64>, Error> {
        let canceller = process.canceller();
        if canceller.cancelled() {
            return Ok(None);
        }
        let slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        let waiting = |slot: &mut Slot| !slot.fresh && slot.end.is_none();
        let mut slot = if slot.seen {
            self.changed.wait_while(slot, waiting).unwrap_or_else(PoisonError::into_inner)
        } else {
            let waited = self.changed.wait_timeout_while(slot, self.patience, waiting);
            let (slot, waited) = waited.unwrap_or_else(PoisonError::into_inner);
            if waited.timed_out() && !canceller.cancelled() {
                drop(slot);
                canceller.cancel();
                return Err(Error::new(NO_PICTURE, format!("no frame in {:?}", self.patience)));
            }
            slot
        };
        if canceller.cancelled() {
            return Ok(None);
        }
        if slot.fresh {
            std::mem::swap(&mut slot.frame, frame);
            slot.fresh = false;
            return Ok(Some(slot.seconds));
        }
        let end = slot.end.clone().unwrap_or(Ok(()));
        drop(slot);
        let ended = end.and_then(|()| process.wait());
        // The end is told once.
        canceller.cancel();
        ended.map(|()| None).map_err(|detail| Error::new(NO_CAMERA, detail))
    }
}

impl Video {
    /// The camera's newest frames, their longest side at most `most`. Times count from now.
    /// The camera is not switched on once `cancel` is cancelled, and is switched off by that.
    pub fn camera(camera: &Camera, most: u32, cancel: &Cancellers) -> Result<Self, Error> {
        let mut command = ffmpeg();
        command.args(["-f", "dshow", "-rtbufsize", "64M", "-fflags", "nobuffer", "-flags", "low_delay", "-i"]);
        command.arg(format!("video={}", camera.id)).args(["-map", "0:V:0", "-vf", &scale_to_fit(most)]);
        Self::live(command, FIRST_FRAME, cancel)
    }

    /// Reads a source that doesn't wait for its reader.
    fn live(mut command: Command, patience: Duration, cancel: &Cancellers) -> Result<Self, Error> {
        output_pictures(&mut command);
        let (process, _, stdout) = cancel.spawn(&mut command)?;
        let pipe = BufReader::new(stdout.expect("stdout is piped"));
        let newest = Arc::new(Newest { patience, ..Newest::default() });
        let filled = newest.clone();
        std::thread::spawn(move || filled.fill(pipe));
        Ok(Self { process, source: Source::Camera(newest) })
    }
}

#[cfg(test)]
mod tests {
    use std::io::{PipeWriter, pipe};
    use std::sync::mpsc::channel;

    use super::*;

    #[test]
    fn the_listing_gives_the_video_devices() {
        let log = concat!(
            "[in#0 @ 000001d3] \"Cam: \"Pro\" (HD)\" (video)\n",
            "[in#0 @ 000001d3]   Alternative name \"@device_pnp_\\\\?\\usb#vid_0c45#{65e8}\\global\"\n",
            "[dshow @ 000001d3] \"Microphone (Cam)\" (audio)\n",
            "[dshow @ 000001d3]   Alternative name \"@device_cm_{33D9}\\wave_{C462}\"\n",
            "[dshow @ 000001d3] \"Virtual\" (video, audio)\n",
            "[dshow @ 000001d3] \"No: other name\" (video)\n",
            "Error opening input file dummy.\n",
        );
        let camera = |name: &str, id: &str| Camera { name: name.into(), id: id.into() };
        let listed = [
            camera("Cam: \"Pro\" (HD)", "@device_pnp_\\\\?\\usb#vid_0c45#{65e8}\\global"),
            camera("Virtual", "Virtual"),
        ];
        assert_eq!(parse_cameras(log), listed);
        assert_eq!(parse_cameras("Error opening input file dummy.\n"), []);
    }

    #[test]
    fn a_slow_reader_gets_the_newest_frame_only() {
        let mut command = ffmpeg();
        let source = "color=black:s=8x8:r=25:d=2,format=gray,geq=lum='N*5'";
        command.args(["-f", "lavfi", "-i", source]);
        let mut video = Video::live(command, FIRST_FRAME, &Cancellers::default()).unwrap();
        let Source::Camera(newest) = &video.source else { panic!("a live source") };
        // All of them have come before the first is asked for.
        let slot = newest.slot.lock().unwrap();
        drop(newest.changed.wait_while(slot, |slot| slot.end.is_none()).unwrap());
        let mut frame = Frame::default();
        assert!(video.read(&mut frame).unwrap().is_some());
        assert!(frame.rgba[0].abs_diff(245) <= 2, "frame 49, not {}", frame.rgba[0]);
        assert_eq!(video.read(&mut frame).unwrap(), None);
    }

    /// A camera that takes forever: frames that never come, for as long as the pipe is held.
    fn silent() -> (Command, PipeWriter) {
        let (read, held) = pipe().unwrap();
        let mut command = ffmpeg();
        command.args(["-f", "rawvideo", "-pix_fmt", "rgba", "-video_size", "8x8", "-i", "pipe:0"]);
        command.stdin(read);
        (command, held)
    }

    #[test]
    fn a_camera_given_up_on_is_not_switched_on() {
        let cancel = Cancellers::default();
        cancel.cancel();
        // Had it been started, the error would be that there is no such program.
        let started = Video::live(Command::new("no-such-program"), FIRST_FRAME, &cancel);
        assert_eq!(started.err().unwrap().detail, "given up on");

        // While the first frame is waited for.
        let cancel = Cancellers::default();
        let (silent, _held) = silent();
        let mut video = Video::live(silent, Duration::from_secs(3600), &cancel).unwrap();
        let (send, done) = channel();
        std::thread::spawn(move || send.send(video.first(&mut Frame::default()).is_err()));
        cancel.cancel();
        assert_eq!(done.recv_timeout(Duration::from_secs(60)), Ok(true));
    }

    #[test]
    fn a_camera_that_sends_nothing_is_not_waited_for_forever() {
        let (silent, _held) = silent();
        let mut video = Video::live(silent, Duration::from_millis(100), &Cancellers::default()).unwrap();
        assert_eq!(video.first(&mut Frame::default()).unwrap_err().message, NO_PICTURE);
    }
}
