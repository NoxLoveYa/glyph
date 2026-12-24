//! Frames to a video: an MP4 with the sound of the source, or a GIF that loops.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, ChildStdout, Stdio};
use std::sync::OnceLock;

use super::probe::sound_codec;
use super::process::{Canceller, Process, ffmpeg, input, open};
use super::temporary::Temporary;
use super::{MOST_PIXELS, UNSAVED_VIDEO};
use crate::{Error, Frame};

/// GIF counts time in hundredths of a second, and players slow down anything quicker than two of them.
const MOST_GIF_RATE: u32 = 50;

/// What became of a finished movie.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Saved {
    /// With everything asked for.
    Whole,
    /// Saved, but without the sound asked for, which couldn't be added.
    Silent,
    /// Not saved, because it was cancelled: nothing to tell a person.
    Cancelled,
}

/// A video being written. Nothing is at its path until `finish`; dropping it before leaves nothing behind.
pub struct Movie {
    // Before `made`: FFmpeg is ended before its file is removed.
    process: Process,
    /// Gone once a write has failed or all frames are in.
    pipe: Option<ChildStdin>,
    /// The palette of a GIF comes out of here.
    palette: Option<ChildStdout>,
    size: (u32, u32),
    rate: (u32, u32),
    frames: u64,
    sound: Option<(PathBuf, f64)>,
    path: PathBuf,
    /// The MP4 without its sound, or the frames a GIF will be made from, kept without loss.
    made: Temporary,
    gif: bool,
}

fn unsaved(detail: impl std::fmt::Display) -> Error {
    Error::new(UNSAVED_VIDEO, detail)
}

impl Movie {
    /// A GIF if the path ends in `.gif`, else an MP4. `rate` is frames per second as a fraction. `sound` is the file
    /// whose sound an MP4 gets, and the second in it where that starts.
    pub fn create(path: &Path, size: (u32, u32), rate: (u32, u32), sound: Option<(&Path, f64)>) -> Result<Self, Error> {
        let pixels = u64::from(size.0) * u64::from(size.1);
        if pixels == 0 || pixels > MOST_PIXELS || rate.0 == 0 || rate.1 == 0 {
            return Err(unsaved(format!("{}x{} at {}/{}", size.0, size.1, rate.0, rate.1)));
        }
        let gif = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("gif"));
        let made = Temporary::beside(path).map_err(unsaved)?;

        let mut command = ffmpeg();
        command.args(["-f", "rawvideo", "-pix_fmt", "rgba", "-video_size", &format!("{}x{}", size.0, size.1)]);
        command.args(["-framerate", &format!("{}/{}", rate.0, rate.1), "-i", "pipe:0"]);
        if gif {
            let slower = u64::from(rate.0) > u64::from(MOST_GIF_RATE) * u64::from(rate.1);
            let slow = if slower { format!("fps={MOST_GIF_RATE},") } else { String::new() };
            let graph = format!("[0:v]{slow}format=gbrp,split[kept][seen];[seen]palettegen[palette]");
            command.args(["-filter_complex", &graph, "-map", "[kept]", "-c:v", "utvideo", "-f", "matroska", "-y"]);
            command.arg(made.url()).args(["-map", "[palette]", "-frames:v", "1", "-c:v", "png"]);
            command.args(["-f", "image2pipe", "pipe:1"]).stdout(Stdio::piped());
        } else {
            command.args(["-vf", &to_yuv(size)]);
            command.args(encoder());
            command.args(["-movflags", "+faststart", "-f", "mp4", "-y"]).arg(made.url()).stdout(Stdio::null());
        }
        command.stdin(Stdio::piped());
        let (process, pipe, palette) = Process::spawn(&mut command)?;
        let sound = sound.map(|(source, from)| (source.to_owned(), from.max(0.0)));
        Ok(Self { process, pipe, palette, size, rate, frames: 0, sound, path: path.to_owned(), made, gif })
    }

    /// For ending the movie from another thread: `finish` then saves nothing and says `Saved::Cancelled`.
    pub fn canceller(&self) -> Canceller {
        self.process.canceller()
    }

    /// The next frame, of the size given to `create`. After a cancel it goes nowhere: ask the canceller whether to go on.
    pub fn write(&mut self, frame: &Frame) -> Result<(), Error> {
        let bytes = u64::from(self.size.0) * u64::from(self.size.1) * 4;
        if (frame.width, frame.height) != self.size || frame.rgba.len() as u64 != bytes {
            return Err(unsaved(format!("a frame of {}x{}, not {:?}", frame.width, frame.height, self.size)));
        }
        let canceller = self.process.canceller();
        if canceller.cancelled() {
            return Ok(());
        }
        let pipe = self.pipe.as_mut().ok_or_else(|| unsaved("writing had already failed"))?;
        if let Err(e) = pipe.write_all(&frame.rgba) {
            self.pipe = None;
            let said = self.process.wait().err().unwrap_or_default();
            return if canceller.cancelled() { Ok(()) } else { Err(unsaved(format!("{e}: {said}"))) };
        }
        self.frames += 1;
        Ok(())
    }

    /// Makes the file whole and puts it at its path.
    pub fn finish(self) -> Result<Saved, Error> {
        let canceller = self.process.canceller();
        match self.complete(&canceller) {
            // Whatever failed, it was ended on purpose.
            Err(_) if canceller.cancelled() => Ok(Saved::Cancelled),
            done => done,
        }
    }

    fn complete(mut self, canceller: &Canceller) -> Result<Saved, Error> {
        let pipe = self.pipe.take().filter(|_| self.frames > 0);
        drop(pipe.ok_or_else(|| unsaved("no frames, or writing had failed"))?);
        let mut palette = Vec::new();
        if let Some(mut out) = self.palette.take() {
            out.read_to_end(&mut palette).map_err(unsaved)?;
        }
        self.process.wait().map_err(unsaved)?;
        let other = if self.gif { Some(self.draw_gif(&palette, canceller)?) } else { self.add_sound(canceller)? };
        if canceller.cancelled() {
            return Ok(Saved::Cancelled);
        }
        // A GIF has no sound to miss.
        let silent = !self.gif && self.sound.is_some() && other.is_none();
        other.unwrap_or(self.made).replace(&self.path).map_err(unsaved)?;
        Ok(if silent { Saved::Silent } else { Saved::Whole })
    }

    /// The GIF, from the kept frames and the palette of them all.
    fn draw_gif(&self, palette: &[u8], canceller: &Canceller) -> Result<Temporary, Error> {
        let gif = Temporary::beside(&self.path).map_err(unsaved)?;
        let mut command = ffmpeg();
        command.args(["-protocol_whitelist", "file", "-f", "matroska", "-i"]).arg(self.made.url());
        command.args(["-protocol_whitelist", "pipe", "-f", "png_pipe", "-i", "pipe:0"]);
        // A faint, regular dither: noise would blur thin characters and make the file large.
        let graph = "paletteuse=dither=bayer:bayer_scale=5:diff_mode=rectangle";
        command.args(["-lavfi", graph, "-loop", "0", "-f", "gif", "-y"]).arg(gif.url());
        command.stdin(Stdio::piped());
        let (output, fed) = canceller.run(&mut command, palette)?.ok_or_else(|| unsaved("cancelled"))?;
        if !output.status.success() || !fed {
            return Err(unsaved(format!("{}: {}", output.status, String::from_utf8_lossy(&output.stderr))));
        }
        Ok(gif)
    }

    /// The MP4 again with the sound in it. `None` where there is no sound to be had: the movie is then silent.
    fn add_sound(&self, canceller: &Canceller) -> Result<Option<Temporary>, Error> {
        let Some((source, from)) = &self.sound else { return Ok(None) };
        let Some(codec) = sound_codec(source, canceller) else { return Ok(None) };
        let seconds = self.frames as f64 * f64::from(self.rate.1) / f64::from(self.rate.0);
        // AAC and MP3 play everywhere and are copied; so would others be, but not every player knows them.
        let copy: &[&str] = &["-c:a", "copy"];
        let encode: &[&str] = &["-c:a", "aac", "-b:a", "192k"];
        let ways = if matches!(codec.as_str(), "aac" | "mp3") { vec![copy, encode] } else { vec![encode] };
        for way in ways {
            let with = Temporary::beside(&self.path).map_err(unsaved)?;
            let Ok(file) = open(source) else { break };
            let mut command = ffmpeg();
            command.args(["-protocol_whitelist", "file", "-f", "mp4", "-i"]).arg(self.made.url());
            command.args(["-ss", &format!("{from:.6}"), "-t", &format!("{seconds:.6}")]);
            input(&mut command, file);
            command.args(["-map", "0:v:0", "-map", "1:a:0", "-c:v", "copy"]).args(way);
            command.args(["-movflags", "+faststart", "-f", "mp4", "-y"]).arg(with.url());
            let Some((output, _)) = canceller.run(&mut command, &[])? else { break };
            if output.status.success() {
                return Ok(Some(with));
            }
            let log = String::from_utf8_lossy(&output.stderr);
            if log.contains("No space left") {
                return Err(unsaved(log));
            }
        }
        Ok(None)
    }
}

/// RGB to what every player takes, said to be BT.709 so that colours stay. An odd side gets one more line, a copy of
/// the last.
fn to_yuv((width, height): (u32, u32)) -> String {
    let (right, bottom) = (width % 2, height % 2);
    let pad = if right + bottom > 0 {
        let (w, h) = (width + right, height + bottom);
        format!("pad={w}:{h},fillborders=right={right}:bottom={bottom}:mode=smear,")
    } else {
        String::new()
    };
    format!(
        "{pad}scale=out_color_matrix=bt709:out_range=tv:flags=accurate_rnd+full_chroma_int,format=yuv420p,\
         setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv"
    )
}

/// x264 where FFmpeg has it, else the encoder of Windows.
fn encoder() -> &'static [&'static str] {
    static X264: OnceLock<bool> = OnceLock::new();
    let x264 = X264.get_or_init(|| {
        let asked = ffmpeg().args(["-h", "encoder=libx264"]).output();
        asked.is_ok_and(|a| String::from_utf8_lossy(&a.stdout).contains("Encoder libx264"))
    });
    if *x264 {
        &["-c:v", "libx264", "-preset", "medium", "-crf", "17"]
    } else {
        &["-c:v", "h264_mf", "-rate_control", "quality", "-quality", "90"]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::testing::Folder;
    use crate::media::{Media, Video, probe, read_picture};

    const COLOURS: [[u8; 4]; 4] = [[255, 0, 0, 255], [0, 200, 60, 255], [40, 80, 250, 255], [230, 230, 20, 255]];

    /// Flat colour, a different one for each frame in turn.
    fn flat(number: usize, (width, height): (u32, u32)) -> Frame {
        Frame { width, height, rgba: COLOURS[number % 4].repeat((width * height) as usize) }
    }

    /// The frames of the file, each checked for its colour in the middle and in the far corner.
    fn check_colours(path: &Path, size: (u32, u32)) -> usize {
        let Media::Video(clip) = probe(path).unwrap() else { panic!("a video") };
        assert_eq!((clip.width, clip.height), size);
        let mut video = Video::open(&clip, 0.0, 4000).unwrap();
        let mut frame = Frame::default();
        let mut count = 0;
        while video.read(&mut frame).unwrap().is_some() {
            for pixel in [frame.rgba.len() / 8 * 4, frame.rgba.len() - 4] {
                let (read, written) = (&frame.rgba[pixel..pixel + 3], &COLOURS[count % 4][..3]);
                let close = read.iter().zip(written).all(|(a, b)| a.abs_diff(*b) <= 6);
                assert!(close, "frame {count} is {read:?}, not {written:?}");
            }
            count += 1;
        }
        count
    }

    /// The length of the sound, read back on its own.
    fn sound_seconds(path: &Path) -> f64 {
        let mut command = ffmpeg();
        input(&mut command, open(path).unwrap());
        command.args(["-map", "0:a:0", "-ac", "1", "-ar", "8000", "-f", "u8", "pipe:1"]);
        command.output().unwrap().stdout.len() as f64 / 8000.0
    }

    #[test]
    fn an_mp4_has_the_frames_their_colours_and_the_sound() {
        let folder = Folder::new("mp4");
        let sound = ["-f", "lavfi", "-i", "sine=d=3"];
        let sources = [
            folder.make("aac.m4a", &[&sound[..], &["-c:a", "aac"]].concat()),
            folder.make("vorbis.ogg", &[&sound[..], &["-c:a", "libvorbis"]].concat()),
        ];
        // Odd sides, and a name FFmpeg would take for a pattern.
        let size = (65, 49);
        for source in sources {
            let path = folder.0.join("out %d.mp4");
            let mut movie = Movie::create(&path, size, (25, 1), Some((&source, 0.5))).unwrap();
            for number in 0..30 {
                movie.write(&flat(number, size)).unwrap();
            }
            assert_eq!(movie.finish().unwrap(), Saved::Whole);
            assert_eq!(check_colours(&path, (66, 50)), 30);
            let seconds = sound_seconds(&path);
            assert!((seconds - 1.2).abs() < 0.1, "{seconds} of {}", source.display());
        }
        assert_eq!(folder.names(), ["aac.m4a", "out %d.mp4", "vorbis.ogg"]);

        // A source without sound, and one that is no file of any kind, still give a movie.
        std::fs::write(folder.0.join("broken"), b"not sound").unwrap();
        for source in [folder.0.join("out %d.mp4.none"), folder.0.join("broken")] {
            let path = folder.0.join("silent.mp4");
            let mut movie = Movie::create(&path, (64, 48), (25, 1), Some((&source, 0.0))).unwrap();
            movie.write(&flat(0, (64, 48))).unwrap();
            assert_eq!(movie.finish().unwrap(), Saved::Silent);
            assert_eq!(read_picture(&path, 100).unwrap().width, 64);
            assert_eq!(sound_seconds(&path), 0.0);
        }
    }

    #[test]
    fn a_gif_reads_back() {
        let folder = Folder::new("gif");
        let path = folder.0.join("out.GIF");
        let mut movie = Movie::create(&path, (31, 17), (10, 1), None).unwrap();
        for number in 0..8 {
            movie.write(&flat(number, (31, 17))).unwrap();
        }
        movie.finish().unwrap();
        assert!(std::fs::read(&path).unwrap().starts_with(b"GIF89a"));
        assert_eq!(check_colours(&path, (31, 17)), 8);
        assert_eq!(folder.names(), ["out.GIF"]);

        // Too quick for a GIF: half a second stays half a second, in fewer frames.
        let mut movie = Movie::create(&path, (31, 17), (60, 1), None).unwrap();
        for number in 0..30 {
            movie.write(&flat(number, (31, 17))).unwrap();
        }
        movie.finish().unwrap();
        let Media::Video(clip) = probe(&path).unwrap() else { panic!("a video") };
        assert!(clip.rate == (50, 1) && (clip.duration.unwrap() - 0.5).abs() < 0.03, "{clip:?}");
    }

    #[test]
    fn a_movie_given_up_on_leaves_the_folder_as_it_was() {
        let folder = Folder::new("given-up");
        for name in ["old.mp4", "old.gif"] {
            std::fs::write(folder.0.join(name), b"old").unwrap();
        }
        for name in ["old.mp4", "old.gif", "new.mp4"] {
            let mut movie = Movie::create(&folder.0.join(name), (64, 48), (25, 1), None).unwrap();
            assert!(movie.write(&flat(0, (32, 32))).is_err(), "the wrong size");
            movie.write(&flat(0, (64, 48))).unwrap();
            drop(movie);
        }
        assert!(Movie::create(&folder.0.join("old.mp4"), (64, 48), (25, 1), None).unwrap().finish().is_err());
        assert_eq!(folder.names(), ["old.gif", "old.mp4"]);
        assert_eq!(std::fs::read(folder.0.join("old.mp4")).unwrap(), b"old");
    }

    #[test]
    fn a_cancelled_finish_leaves_the_folder_as_it_was() {
        let folder = Folder::new("cancelled");
        let sound = folder.make("sound.m4a", &["-f", "lavfi", "-i", "sine=d=1", "-c:a", "aac"]);
        for name in ["old.mp4", "old.gif"] {
            std::fs::write(folder.0.join(name), b"old").unwrap();
        }
        let before = folder.names();
        // Cancelled before `finish`, then as each later FFmpeg starts: for an MP4 the look at the sound and the adding
        // of it, for a GIF the drawing of it.
        for (name, later) in [("old.mp4", 2), ("old.gif", 1)] {
            for stage in 0..=later {
                let path = folder.0.join(name);
                let mut movie = Movie::create(&path, (64, 48), (25, 1), Some((&sound, 0.0))).unwrap();
                movie.write(&flat(0, (64, 48))).unwrap();
                let canceller = movie.canceller();
                if stage == 0 {
                    std::thread::spawn(move || canceller.cancel()).join().unwrap();
                    movie.write(&flat(1, (64, 48))).unwrap();
                } else {
                    canceller.stop_at(stage);
                }
                assert_eq!(movie.finish().unwrap(), Saved::Cancelled, "{name} at {stage}");
                assert_eq!(folder.names(), before, "{name} at {stage}");
                assert_eq!(std::fs::read(&path).unwrap(), b"old", "{name} at {stage}");
            }
        }
    }
}
