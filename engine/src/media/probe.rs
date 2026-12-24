//! What a file is, by its content: a still picture or something that moves.

use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use super::UNREADABLE;
use super::picture::unreadable;
use super::process::{Canceller, Cancellers, ffmpeg, input, open};
use crate::Error;

/// Used where a file says nothing usable about its frame rate.
const USUAL_RATE: f64 = 30.0;
const MOST_RATE: f64 = 60.0;

#[derive(Debug)]
pub enum Media {
    /// Read it with `read_picture`.
    Picture,
    Video(Clip),
}

/// A file with more than one picture: a video, or an animated GIF, PNG or WebP.
#[derive(Clone, Debug)]
pub struct Clip {
    /// Upright, in square pixels.
    pub width: u32,
    pub height: u32,
    /// Frames per second as a fraction, at most 60.
    pub rate: (u32, u32),
    /// Seconds, where the file can tell.
    pub duration: Option<f64>,
    pub sound: bool,
    pub(super) path: PathBuf,
    pub(super) seek: Seek,
    /// Seconds from the start of the file to its first frame.
    pub(super) first: f64,
}

/// How a place in the file is reached.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Seek {
    /// The file has an index.
    Exact,
    /// FFmpeg may land after the place asked for.
    Rough,
    /// Every frame builds on the ones before it.
    Never,
}

/// What FFmpeg says about a file when it opens it.
#[derive(Debug, Default)]
struct Info {
    format: String,
    duration: Option<f64>,
    fps: Option<f64>,
    tbr: Option<f64>,
    /// The codec of the first sound.
    sound: Option<String>,
}

pub fn probe(path: &Path) -> Result<Media, Error> {
    probe_with(path, &Cancellers::default())
}

/// `probe`, which a cancel of `cancel` ends with an error.
pub fn probe_with(path: &Path, cancel: &Cancellers) -> Result<Media, Error> {
    let file = open(path)?;
    let mut command = ffmpeg();
    // One thread: starting more takes longer than the two frames.
    command.args(["-loglevel", "info", "-nostats", "-threads", "1"]);
    input(&mut command, file);
    // Two frames tell a picture from a video, and their size is the size after turning.
    command.args(["-map", "0:V:0", "-frames:v", "2", "-fps_mode", "passthrough", "-f", "framecrc", "pipe:1"]);
    let output = cancel.output(&mut command)?;
    let log = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        return Err(unreadable(format!("{}: {log}", output.status)));
    }
    let info = parse_info(&log);
    let frames = parse_frames(&String::from_utf8_lossy(&output.stdout));
    if frames.times.is_empty() {
        return Err(Error::new(UNREADABLE, format!("no frames: {log}")));
    }
    // A photo can hold a second picture (for HDR or depth), and FFmpeg then calls it a still format or raw MJPEG.
    let still = info.format.ends_with("_pipe") || info.format == "image2" || info.format == "mjpeg";
    if still || frames.times.len() < 2 {
        return Ok(Media::Picture);
    }

    let animation = matches!(info.format.as_str(), "gif" | "apng" | "webp_anim");
    let seek = if animation {
        Seek::Never
    } else if info.format.starts_with("mov,") || info.format.starts_with("matroska") {
        Seek::Exact
    } else {
        Seek::Rough
    };
    let (width, height) = frames.size;
    let width = match frames.aspect {
        Some(aspect) if (0.1..=10.0).contains(&aspect) => (f64::from(width) * aspect).round().max(1.0) as u32,
        _ => width,
    };
    let duration = info.duration.filter(|d| (0.001..1e6).contains(d));
    let duration = match duration {
        Some(duration) => Some(duration),
        None => measure(path, cancel)?,
    };
    Ok(Media::Video(Clip {
        width,
        height,
        rate: rate(info.fps, info.tbr, animation),
        duration,
        sound: info.sound.is_some(),
        path: path.to_owned(),
        seek,
        first: frames.times[0].0.max(0.0),
    }))
}

/// The codec of the file's sound, if it has any that FFmpeg can find.
pub(super) fn sound_codec(file: File, canceller: &Canceller) -> Option<String> {
    let mut command = ffmpeg();
    command.args(["-loglevel", "info"]);
    input(&mut command, file);
    // With nothing to write FFmpeg fails, after it has said what is in the file.
    let (output, _) = canceller.run(&mut command, &[]).ok()??;
    parse_info(&String::from_utf8_lossy(&output.stderr)).sound
}

/// The length of the pictures, for a file that doesn't say: every packet is read, none is decoded.
fn measure(path: &Path, cancel: &Cancellers) -> Result<Option<f64>, Error> {
    let mut command = ffmpeg();
    input(&mut command, open(path)?);
    command.args(["-map", "0:V:0", "-c", "copy", "-f", "framecrc", "pipe:1"]).stdout(Stdio::piped());
    let (_process, _, stdout) = cancel.spawn(&mut command)?;
    // A line at a time: a long file has millions of packets.
    let mut frames = Frames::default();
    let (mut start, mut end) = (None, 0.0_f64);
    for line in BufReader::new(stdout.expect("stdout is piped")).lines().map_while(Result::ok) {
        if let Some((time, length)) = frames.line(&line) {
            start.get_or_insert(time);
            end = end.max(time + length);
        }
    }
    Ok(start.map(|start| end - start).filter(|d| (0.001..1e6).contains(d)))
}

/// Only the lines FFmpeg itself starts: what a file says about itself is printed further in.
fn parse_info(log: &str) -> Info {
    let mut info = Info::default();
    let mut picture_seen = false;
    for line in log.lines() {
        if line.starts_with("Stream mapping") || line.starts_with("Output #") {
            break;
        }
        if let Some(rest) = line.strip_prefix("Input #0, ") {
            info.format = rest.split_once(", from ").map_or(rest, |(format, _)| format).to_owned();
        } else if let Some(rest) = line.strip_prefix("  Duration: ") {
            let parts = rest.split(',').next().unwrap_or_default().split(':');
            let seconds = parts.map(|p| p.parse::<f64>().ok()).try_fold(0.0, |sum, p| Some(sum * 60.0 + p?));
            info.duration = seconds;
        } else if line.starts_with("  Stream #0:") {
            if let Some((_, rest)) = line.split_once(": Audio: ") {
                let codec = rest.split([' ', ',']).next().unwrap_or_default();
                info.sound.get_or_insert_with(|| codec.to_owned());
            } else if line.contains(": Video: ") && !line.contains("(attached pic)") && !picture_seen {
                picture_seen = true;
                let number = |unit| {
                    let word = line.split(", ").find_map(|part| part.split(" (").next()?.strip_suffix(unit))?;
                    match word.strip_suffix('k') {
                        Some(thousands) => thousands.parse::<f64>().ok().map(|n| n * 1000.0),
                        None => word.parse().ok(),
                    }
                };
                (info.fps, info.tbr) = (number(" fps"), number(" tbr"));
            }
        }
    }
    info
}

#[derive(Default)]
struct Frames {
    size: (u32, u32),
    /// The width of a pixel by its height.
    aspect: Option<f64>,
    /// The unit of the times, in seconds.
    unit: f64,
    /// When each starts and how long it lasts, in seconds.
    times: Vec<(f64, f64)>,
}

impl Frames {
    /// Takes a line of FFmpeg's `framecrc`: a header with the size and the unit of time, then a line for every frame.
    /// For a frame, when it starts and how long it lasts.
    fn line(&mut self, line: &str) -> Option<(f64, f64)> {
        let ratio = |text: &str, separator| {
            let (over, under) = text.trim().split_once(separator)?;
            let value = over.parse::<f64>().ok()? / under.parse::<f64>().ok()?;
            (value.is_finite() && value > 0.0).then_some(value)
        };
        if let Some(value) = line.strip_prefix("#tb 0:") {
            self.unit = ratio(value, '/').unwrap_or(0.0);
        } else if let Some(value) = line.strip_prefix("#dimensions 0:") {
            if let Some((width, height)) = value.trim().split_once('x') {
                self.size = (width.parse().unwrap_or(0), height.parse().unwrap_or(0));
            }
        } else if let Some(value) = line.strip_prefix("#sar 0:") {
            self.aspect = ratio(value, '/');
        } else if line.starts_with("0,") {
            let mut fields = line.split(',').skip(2).map(|f| f.trim().parse::<f64>().unwrap_or(0.0) * self.unit);
            return Some((fields.next().unwrap_or(0.0), fields.next().unwrap_or(0.0)));
        }
        None
    }
}

fn parse_frames(text: &str) -> Frames {
    let mut frames = Frames::default();
    for line in text.lines() {
        if let Some(time) = frames.line(line) {
            frames.times.push(time);
        }
    }
    frames
}

/// A video plays at its average rate. An animation plays at the rate its shortest steps need.
fn rate(fps: Option<f64>, tbr: Option<f64>, animation: bool) -> (u32, u32) {
    // 90000 and the like are units of time, not frames.
    let usable = |rate: &f64| *rate > 0.0 && *rate < 1000.0;
    let (first, second) = if animation { (tbr, fps) } else { (fps, tbr) };
    let rate = first.filter(usable).or(second.filter(usable)).unwrap_or(USUAL_RATE).clamp(1.0, MOST_RATE);

    // FFmpeg prints two decimals: find the fraction they were made from.
    if (rate - rate.round()).abs() < 0.005 {
        return (rate.round() as u32, 1);
    }
    let television = (rate * 1.001).round();
    if (rate * 1.001 - television).abs() < 0.006 {
        return (television as u32 * 1000, 1001);
    }
    let (mut a, mut b) = ((rate * 100.0).round() as u32, 100);
    let hundredths = a;
    while b != 0 {
        (a, b) = (b, a % b);
    }
    (hundredths / a, 100 / a)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::testing::Folder;

    fn video(path: &Path) -> Clip {
        match probe(path).unwrap() {
            Media::Video(clip) => clip,
            Media::Picture => panic!("{} is a video", path.display()),
        }
    }

    #[test]
    fn a_file_is_known_by_what_is_in_it() {
        let folder = Folder::new("kinds");
        let source = ["-f", "lavfi", "-i", "testsrc2=s=64x48:r=10:d=1"];
        let make = |name, more: &[&str]| folder.make(name, &[&source[..], more].concat());
        for still in [make("a.png", &["-frames:v", "1"]), make("one.gif", &["-frames:v", "1"])] {
            assert!(matches!(probe(&still).unwrap(), Media::Picture), "{}", still.display());
        }
        // A photo with a second picture after it, as phones write them.
        let photo = folder.make("a.jpg", &[&source[..], &["-frames:v", "1", "-update", "1"]].concat());
        std::fs::write(&photo, std::fs::read(&photo).unwrap().repeat(2)).unwrap();
        assert!(matches!(probe(&photo).unwrap(), Media::Picture));

        // Each under a name that says something else.
        let animations = [
            make("gif.png", &["-f", "gif"]),
            make("apng.jpg", &["-plays", "0", "-f", "apng"]),
            make("webp.mp4", &["-c:v", "libwebp_anim", "-f", "webp"]),
        ];
        for path in animations {
            let clip = video(&path);
            assert_eq!((clip.width, clip.height, clip.rate, clip.sound), (64, 48, (10, 1), false));
            assert!((clip.duration.unwrap() - 1.0).abs() < 0.05, "{:?} of {}", clip.duration, path.display());
        }
        let sound = ["-f", "lavfi", "-i", "sine=d=1", "-c:a", "aac", "-r", "30000/1001", "-metadata"];
        // What a file says about itself can't pass for what FFmpeg says about it.
        let mp4 = make("a.gif", &[&sound[..], &["title=a\n  Duration: 09:00:00.00", "-f", "mp4"]].concat());
        let clip = video(&mp4);
        assert_eq!((clip.width, clip.height, clip.rate, clip.sound), (64, 48, (30000, 1001), true));
        assert!((clip.duration.unwrap() - 1.0).abs() < 0.1, "{:?}", clip.duration);
    }

    #[test]
    fn absurd_rates_are_replaced() {
        assert_eq!(rate(Some(0.0), Some(90000.0), false), (30, 1));
        assert_eq!(rate(None, Some(25.0), false), (25, 1));
        assert_eq!(rate(Some(120.0), None, false), (60, 1));
        assert_eq!(rate(Some(23.98), Some(24.0), false), (24000, 1001));
        assert_eq!(rate(Some(59.94), None, false), (60000, 1001));
        assert_eq!(rate(Some(12.5), None, false), (25, 2));
        assert_eq!(rate(Some(3.0), Some(100.0), true), (60, 1));
    }

    #[test]
    fn a_file_that_points_at_another_is_refused() {
        let folder = Folder::new("list");
        folder.make("real.ts", &["-f", "lavfi", "-i", "testsrc2=s=64x48:d=1"]);
        let real = folder.0.join("real.ts").to_string_lossy().replace('\\', "/");
        let lists = [
            format!("#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXTINF:1,\nfile:{real}\n#EXT-X-ENDLIST\n"),
            format!("ffconcat version 1.0\nfile 'file:{real}'\n"),
        ];
        for (number, list) in lists.iter().enumerate() {
            let path = folder.0.join(format!("{number}.mp4"));
            std::fs::write(&path, list).unwrap();
            assert_eq!(probe(&path).unwrap_err().message, UNREADABLE, "{list}");
        }
    }
}
