//! Webcams, through FFmpeg's DirectShow.

use std::io::BufReader;
use std::process::{ChildStdout, Command};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Instant;

use super::picture::scale_to_fit;
use super::process::{Process, ffmpeg, spawn_error};
use super::video::{Source, Video, output_pictures};
use super::{NO_CAMERA, pam};
use crate::{Error, Frame};

#[derive(Clone, Debug, PartialEq)]
pub struct Camera {
    /// For a person to read.
    pub name: String,
    /// For DirectShow: its "alternative name", which tells two of the same kind apart.
    id: String,
}

/// The webcams there are.
pub fn cameras() -> Result<Vec<Camera>, Error> {
    let mut command = ffmpeg();
    command.args(["-loglevel", "info", "-list_devices", "true", "-f", "dshow", "-i", "dummy"]);
    let output = command.output().map_err(spawn_error)?;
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
        } else if let Some(rest) = said.trim_start().strip_prefix("Alternative name \"") {
            if let (true, Some(camera), Some(id)) = (in_video, cameras.last_mut(), rest.strip_suffix('"')) {
                camera.id = id.to_owned();
            }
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
}

#[derive(Default)]
struct Slot {
    frame: Frame,
    seconds: f64,
    fresh: bool,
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
                    (slot.seconds, slot.fresh) = (started.elapsed().as_secs_f64(), true);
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
        let mut slot = self.changed.wait_while(slot, waiting).unwrap_or_else(PoisonError::into_inner);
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
        if let Err(detail) = end {
            canceller.cancel();
            return Err(Error::new(NO_CAMERA, detail));
        }
        process.wait().map(|()| None).map_err(|detail| Error::new(NO_CAMERA, detail))
    }
}

impl Video {
    /// The camera's newest frames, their longest side at most `most`. Times count from now.
    pub fn camera(camera: &Camera, most: u32) -> Result<Self, Error> {
        let mut command = ffmpeg();
        command.args(["-f", "dshow", "-rtbufsize", "64M", "-fflags", "nobuffer", "-flags", "low_delay", "-i"]);
        command.arg(format!("video={}", camera.id)).args(["-map", "0:V:0", "-vf", &scale_to_fit(most)]);
        Self::live(command)
    }

    /// Reads a source that doesn't wait for its reader.
    fn live(mut command: Command) -> Result<Self, Error> {
        output_pictures(&mut command);
        let (process, _, stdout) = Process::spawn(&mut command)?;
        let pipe = BufReader::new(stdout.expect("stdout is piped"));
        let newest = Arc::new(Newest::default());
        let filled = newest.clone();
        std::thread::spawn(move || filled.fill(pipe));
        Ok(Self { process, source: Source::Camera(newest) })
    }
}

#[cfg(test)]
mod tests {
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
        let mut video = Video::live(command).unwrap();
        let Source::Camera(newest) = &video.source else { panic!("a live source") };
        // All of them have come before the first is asked for.
        let slot = newest.slot.lock().unwrap();
        drop(newest.changed.wait_while(slot, |slot| slot.end.is_none()).unwrap());
        let mut frame = Frame::default();
        assert!(video.read(&mut frame).unwrap().is_some());
        assert!(frame.rgba[0].abs_diff(245) <= 2, "frame 49, not {}", frame.rgba[0]);
        assert_eq!(video.read(&mut frame).unwrap(), None);
    }
}
