//! The frames of a video, one after the other.

use std::io::BufReader;
use std::process::{ChildStdout, Command, Stdio};
use std::sync::Arc;

use super::camera::Newest;
use super::picture::unreadable;
use super::probe::{Clip, Seek};
use super::process::{Canceller, Process, ffmpeg, input, open};
use super::{BROKEN, NO_CAMERA, UNREADABLE, pam};
use crate::{Error, Frame};

/// Seconds that a rough seek starts early.
const MARGIN: f64 = 5.0;

/// A video being read, or a camera. It decodes only as far ahead as its pipe holds, and dropping it ends FFmpeg.
pub struct Video {
    pub(super) process: Process,
    pub(super) source: Source,
}

pub(super) enum Source {
    File {
        pipe: BufReader<ChildStdout>,
        rate: (u32, u32),
        /// The number of the frame the reading started with, and of the one that comes next.
        first: u64,
        next: u64,
        done: bool,
    },
    Camera(Arc<Newest>),
}

impl Video {
    /// Starts with the frame that is on show at `from_seconds`. The longest side is at most `most`.
    pub fn open(clip: &Clip, from_seconds: f64, most: u32) -> Result<Self, Error> {
        let file = open(&clip.path)?;
        let (num, den) = clip.rate;
        let fps = f64::from(num) / f64::from(den);
        // Never past the last frame.
        let last = clip.duration.map_or(f64::MAX, |d| ((d * fps - 0.01).ceil() - 1.0).max(0.0));
        let wanted = (from_seconds.max(0.0) * fps + 1e-6).floor().min(last) as u64;
        // FFmpeg starts at frame `seek`, and `skip` more frames are thrown away.
        let (seek, skip) = match clip.seek {
            Seek::Exact => (wanted, 0),
            Seek::Rough => {
                let margin = wanted.min((MARGIN * fps) as u64);
                (wanted - margin, margin)
            }
            Seek::Never => (0, wanted),
        };

        let mut command = ffmpeg();
        if seek > 0 {
            // Not `accurate_seek`: it drops the frame that is on show when the time falls within it.
            command.args(["-noaccurate_seek", "-ss", &format!("{:.6}", seek as f64 / fps)]);
        }
        input(&mut command, file);
        let scale = most.max(1).min(clip.width.max(clip.height));
        let fit = |side: u32| {
            let longest = u64::from(clip.width.max(clip.height).max(1));
            ((u64::from(side) * u64::from(scale) + longest / 2) / longest).max(1)
        };
        // `trim` and not the `fps` filter's `start_time`: that one pads again when a change of size restarts it.
        let filter = format!(
            "fps={num}/{den},trim=start_pts={skip},scale={}:{}:flags=bicubic+accurate_rnd+full_chroma_int",
            fit(clip.width),
            fit(clip.height)
        );
        command.args(["-map", "0:V:0", "-vf", &filter]);
        // A file whose pictures start late has nothing to show before them.
        let first = wanted.max((clip.first * fps).round() as u64);
        Self::read_from(command, clip.rate, first)
    }

    pub(super) fn read_from(mut command: Command, rate: (u32, u32), first: u64) -> Result<Self, Error> {
        output_pictures(&mut command);
        let (process, _, stdout) = Process::spawn(&mut command)?;
        let pipe = BufReader::new(stdout.expect("stdout is piped"));
        Ok(Self { process, source: Source::File { pipe, rate, first, next: first, done: false } })
    }

    /// The next frame, written over `frame`, and its time in seconds. `None` at the end and after a cancel. A camera
    /// gives the newest frame it has, waiting for one if it has been taken.
    pub fn read(&mut self, frame: &mut Frame) -> Result<Option<f64>, Error> {
        let canceller = self.process.canceller();
        match &mut self.source {
            Source::Camera(newest) => newest.read(&mut self.process, frame),
            Source::File { pipe, rate, first, next, done } => {
                if *done || canceller.cancelled() {
                    return Ok(None);
                }
                let read = pam::read(pipe, frame);
                if canceller.cancelled() {
                    return Ok(None);
                }
                if let Ok(true) = read {
                    let seconds = *next as f64 * f64::from(rate.1) / f64::from(rate.0);
                    *next += 1;
                    return Ok(Some(seconds));
                }
                *done = true;
                let broken = |detail| {
                    if next == first { unreadable(detail) } else { Error::new(BROKEN, detail) }
                };
                match read {
                    Ok(_) => self.process.wait().map(|()| None).map_err(broken),
                    Err(e) => {
                        canceller.cancel();
                        Err(broken(e.detail))
                    }
                }
            }
        }
    }

    /// The first frame of a source just opened: one that has none is an error, not an empty picture.
    pub fn first(&mut self, frame: &mut Frame) -> Result<f64, Error> {
        let none = match self.source {
            Source::Camera(_) => NO_CAMERA,
            Source::File { .. } => UNREADABLE,
        };
        self.read(frame)?.ok_or_else(|| Error::new(none, "no first frame"))
    }

    /// For ending the reading from another thread.
    pub fn canceller(&self) -> Canceller {
        self.process.canceller()
    }
}

/// Sends the frames down the pipe, each with its own size.
pub(super) fn output_pictures(command: &mut Command) {
    command.args(["-fps_mode", "passthrough", "-pix_fmt", "rgba", "-c:v", "pam", "-f", "image2pipe", "pipe:1"]);
    command.stdout(Stdio::piped());
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::mpsc::channel;
    use std::time::Duration;

    use super::*;
    use crate::media::testing::Folder;
    use crate::media::{Media, probe};

    /// 50 frames at 25 per second, frame `n` of the grey `5 * n`.
    fn numbered(folder: &Folder, name: &str, more: &[&str]) -> PathBuf {
        let source = "color=black:s=64x48:r=25:d=2,format=gray,geq=lum='N*5'";
        let encoded = ["-f", "lavfi", "-i", source, "-c:v", "libx264", "-qp", "0", "-g", "20", "-pix_fmt", "yuv420p"];
        folder.make(name, &[&encoded[..], more].concat())
    }

    fn clip(path: &Path) -> Clip {
        match probe(path).unwrap() {
            Media::Video(clip) => clip,
            Media::Picture => panic!("{} is a video", path.display()),
        }
    }

    /// The time and the number of every frame from `from` on.
    fn frames(clip: &Clip, from: f64) -> Vec<(f64, u32)> {
        let mut video = Video::open(clip, from, 4000).unwrap();
        let mut frame = Frame::default();
        std::iter::from_fn(|| {
            let time = video.read(&mut frame).unwrap()?;
            Some((time, (u32::from(frame.rgba[0]) + 2) / 5))
        })
        .collect()
    }

    /// Frames `from..50`, each at its time.
    fn expected(from: u32) -> Vec<(f64, u32)> {
        (from..50).map(|n| (f64::from(n) / 25.0, n)).collect()
    }

    #[test]
    fn frames_come_in_order_and_seeking_finds_the_one_on_show() {
        let folder = Folder::new("frames");
        // With an index, without one, and where every frame builds on the last.
        for name in ["a.mp4", "a.ts"] {
            let clip = clip(&numbered(&folder, name, &[]));
            assert_eq!(frames(&clip, 0.0), expected(0), "{name}");
            assert_eq!(frames(&clip, 1.0), expected(25), "{name}");
            assert_eq!(frames(&clip, 1.02), expected(25), "{name}: within a frame");
            assert_eq!(frames(&clip, 9.0), expected(49), "{name}: past the end");
        }
        let gif = clip(&folder.make("a.gif", &["-i", folder.0.join("a.mp4").to_str().unwrap()]));
        assert_eq!(
            frames(&gif, 1.0).iter().map(|f| f.0).collect::<Vec<_>>(),
            expected(25).iter().map(|f| f.0).collect::<Vec<_>>()
        );

        // Pictures that start after the sound does: there is nothing before them.
        let source = folder.0.join("a.mp4");
        let delayed = ["-itsoffset", "0.4", "-i", source.to_str().unwrap(), "-f", "lavfi", "-i", "sine=d=2"];
        let late = clip(&folder.make("late.mp4", &[&delayed[..], &["-c:v", "copy", "-c:a", "aac"]].concat()));
        assert_eq!(frames(&late, 0.0)[..2], [(0.4, 0), (0.44, 1)]);
        assert_eq!(frames(&late, 1.0)[0], (1.0, 15));

        // One frame held from the start to 1 s, as screen recordings do.
        let held = numbered(&folder, "held.mp4", &["-vf", "select='eq(n,0)+gte(n,25)'", "-fps_mode", "vfr"]);
        let mut clip = clip(&held);
        clip.rate = (25, 1);
        assert_eq!(frames(&clip, 0.5)[..2], [(0.48, 0), (0.52, 0)]);
    }

    #[test]
    fn a_turned_clip_is_upright_and_most_shrinks_it() {
        let folder = Folder::new("upright");
        let source = numbered(&folder, "a.mp4", &[]);
        let turned = folder.0.join("turned.mp4");
        let mut turn = ffmpeg();
        turn.args(["-display_rotation", "90", "-i"]).arg(source).args(["-c", "copy"]).arg(&turned);
        assert!(turn.status().unwrap().success());
        let clip = clip(&turned);
        assert_eq!((clip.width, clip.height), (48, 64));
        let mut frame = Frame::default();
        Video::open(&clip, 0.0, 32).unwrap().read(&mut frame).unwrap().unwrap();
        assert_eq!((frame.width, frame.height, frame.rgba.len()), (24, 32, 24 * 32 * 4));
    }

    #[test]
    fn a_change_of_size_in_the_middle_changes_nothing_outside() {
        let folder = Folder::new("sizes");
        let mut bytes = Vec::new();
        for (name, size, offset) in [("a.ts", "64x48", "0"), ("b.ts", "96x80", "1")] {
            let source = format!("testsrc2=s={size}:r=25:d=1");
            let path = folder.make(name, &["-f", "lavfi", "-i", &source, "-output_ts_offset", offset]);
            bytes.extend(std::fs::read(path).unwrap());
        }
        let path = folder.0.join("both.ts");
        std::fs::write(&path, bytes).unwrap();
        let mut video = Video::open(&clip(&path), 0.0, 4000).unwrap();
        let (mut frame, mut count) = (Frame::default(), 0);
        while video.read(&mut frame).unwrap().is_some() {
            assert_eq!((frame.width, frame.height), (64, 48));
            count += 1;
        }
        assert!((48..=51).contains(&count), "{count}");
    }

    #[test]
    fn cancelling_ends_a_waiting_read_and_ffmpeg() {
        // An input that never comes.
        let mut command = ffmpeg();
        command.args(["-f", "rawvideo", "-pix_fmt", "rgba", "-video_size", "8x8", "-i", "pipe:0"]);
        command.stdin(Stdio::piped());
        output_pictures(&mut command);
        let (process, stdin, stdout) = Process::spawn(&mut command).unwrap();
        let pipe = BufReader::new(stdout.unwrap());
        let mut video = Video { process, source: Source::File { pipe, rate: (25, 1), first: 0, next: 0, done: false } };

        let canceller = video.canceller();
        let (send, done) = channel();
        let reading = std::thread::spawn(move || send.send(video.read(&mut Frame::default()).map_err(|e| e.detail)));
        canceller.cancel();
        assert_eq!(done.recv_timeout(Duration::from_secs(60)).unwrap(), Ok(None));
        assert!(canceller.child().try_wait().unwrap().is_some(), "FFmpeg is gone");
        reading.join().unwrap().unwrap();
        drop(stdin);
    }
}
