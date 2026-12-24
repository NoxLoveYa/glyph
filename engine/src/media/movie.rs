//! Frames to a video: an MP4 with the sound of the source, or a GIF that loops. A recording of a camera can't be made
//! a second time, so it is written in a way that stays readable when cut off, and no failure removes it.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, ChildStdout, Command, Stdio};
use std::sync::OnceLock;
use std::time::SystemTime;

use super::probe::sound_codec;
use super::process::{Canceller, Cancellers, Process, ffmpeg, input};
use super::temporary::Temporary;
use super::{MOST_PIXELS, UNSAVED_VIDEO};
use crate::{Error, Frame};

/// GIF counts time in hundredths of a second, and players slow down anything quicker than two of them.
const MOST_GIF_RATE: u32 = 50;

/// What became of a finished movie.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Saved {
    /// With everything asked for.
    Whole,
    /// Saved, but without the sound asked for, which couldn't be added.
    Silent,
    /// A recording with all its frames that couldn't be put at its path: where it is.
    Elsewhere(PathBuf),
    /// A recording whose writing failed before the end: where what was made until then is.
    Cut(PathBuf),
    /// Not saved, because it was cancelled: nothing to tell a person.
    Cancelled,
}

/// The file the sound comes from, held open from the start: replaced by another, it is still the one.
struct Sound {
    file: File,
    /// Its size and time then, which change when it is written over.
    stamp: Option<(u64, SystemTime)>,
    /// The second in it where the sound starts.
    from: f64,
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
    sound: Option<Sound>,
    path: PathBuf,
    /// The MP4 without its sound, or the frames a GIF will be made from, kept without loss.
    made: Temporary,
    gif: bool,
    recording: bool,
    /// The FFmpeg that makes the result out of `made`: tests put a mute program in its place.
    converter: fn() -> Command,
}

fn unsaved(detail: impl std::fmt::Display) -> Error {
    Error::new(UNSAVED_VIDEO, detail)
}

fn stamp(file: &File) -> Option<(u64, SystemTime)> {
    let metadata = file.metadata().ok()?;
    Some((metadata.len(), metadata.modified().ok()?))
}

impl Movie {
    /// A GIF if the path ends in `.gif`, else an MP4. `rate` is frames per second as a fraction. `sound` is the file
    /// whose sound an MP4 gets, and the second in it where that starts.
    pub fn create(path: &Path, size: (u32, u32), rate: (u32, u32), sound: Option<(File, f64)>) -> Result<Self, Error> {
        let sound = sound.map(|(file, from)| Sound { stamp: stamp(&file), file, from: from.max(0.0) });
        Self::start(path, size, rate, sound, false)
    }

    /// The movie of a camera. Once a frame is in, `finish` keeps what there is, whatever fails.
    pub fn record(path: &Path, size: (u32, u32), rate: (u32, u32)) -> Result<Self, Error> {
        Self::start(path, size, rate, None, true)
    }

    fn start(
        path: &Path,
        size: (u32, u32),
        rate: (u32, u32),
        sound: Option<Sound>,
        recording: bool,
    ) -> Result<Self, Error> {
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
            command.args(["-filter_complex", &graph, "-map", "[kept]", "-c:v", "utvideo"]);
            if recording {
                // Every second is on the disk, not in FFmpeg.
                command.args(["-cluster_time_limit", "1000", "-flush_packets", "1"]);
            }
            command.args(["-f", "matroska", "-y"]).arg(made.url());
            command.args(["-map", "[palette]", "-frames:v", "1", "-c:v", "png"]);
            command.args(["-f", "image2pipe", "pipe:1"]).stdout(Stdio::piped());
        } else {
            command.args(["-vf", &to_yuv(size)]);
            command.args(encoder());
            if recording {
                // In fragments of a second, each readable without what comes after it.
                command.args(["-movflags", "+empty_moov+default_base_moof", "-frag_duration", "1000000"]);
                command.args(["-flush_packets", "1"]);
            } else {
                command.args(["-movflags", "+faststart"]);
            }
            command.args(["-f", "mp4", "-y"]).arg(made.url()).stdout(Stdio::null());
        }
        command.stdin(Stdio::piped());
        let (process, pipe, palette) = Process::spawn(&mut command)?;
        let path = path.to_owned();
        let converter = ffmpeg;
        Ok(Self { process, pipe, palette, size, rate, frames: 0, sound, path, made, gif, recording, converter })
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
        let pipe = self.pipe.take();
        let mut cut = pipe.is_none();
        if self.frames == 0 || (cut && !self.recording) {
            return Err(unsaved("no frames, or writing had failed"));
        }
        drop(pipe);
        let mut palette = Vec::new();
        if let Some(mut out) = self.palette.take() {
            // A recording goes on: the palette can be made from its frames again.
            if let Err(e) = out.read_to_end(&mut palette)
                && !self.recording
            {
                return Err(unsaved(e));
            }
        }
        if let Err(e) = self.process.wait() {
            if !self.recording {
                return Err(unsaved(e));
            }
            cut = true;
        }
        if self.recording {
            return self.keep(if cut { &[] } else { &palette }, cut, canceller);
        }
        let other = if self.gif { Some(self.draw_gif(&palette, canceller)?) } else { self.add_sound(canceller)? };
        if canceller.cancelled() {
            return Ok(Saved::Cancelled);
        }
        // A GIF has no sound to miss.
        let silent = !self.gif && self.sound.is_some() && other.is_none();
        let file = other.unwrap_or(self.made);
        // The first FFmpeg's own file has had no look yet.
        if !has_a_picture(&file) {
            return Err(unsaved("FFmpeg made a file without a picture"));
        }
        file.replace(&self.path).map_err(unsaved)?;
        Ok(if silent { Saved::Silent } else { Saved::Whole })
    }

    /// The end of a recording: from here on whatever fails, what there is of it stays in a file.
    fn keep(self, palette: &[u8], cut: bool, canceller: &Canceller) -> Result<Saved, Error> {
        let pictures = has_pictures(ffmpeg(), &self.made);
        if pictures == Some(false) {
            return Err(unsaved("writing failed before a picture was on the disk"));
        }
        // One that couldn't be looked into stays as it is: nothing is made of it, and it goes over no file.
        let done = pictures
            .and_then(|_| if self.gif { self.draw_gif(palette, canceller) } else { self.remux(canceller) }.ok());
        let (file, target, over) = match done {
            Some(done) => (done, self.path.clone(), true),
            // What it was written to has all the pictures. Of a GIF that is a large video, not to be put over anything.
            None if self.gif => (self.made, self.path.with_extension("mkv"), false),
            None => (self.made, self.path.clone(), pictures.is_some()),
        };
        let at = file.keep(&target, over);
        Ok(match at {
            at if cut => Saved::Cut(at),
            at if at == self.path => Saved::Whole,
            at => Saved::Elsewhere(at),
        })
    }

    /// The MP4 in the usual layout, from the one in fragments that a recording is written as.
    fn remux(&self, canceller: &Canceller) -> Result<Temporary, Error> {
        let whole = Temporary::beside(&self.path).map_err(unsaved)?;
        let mut command = (self.converter)();
        command.args(["-protocol_whitelist", "file", "-f", "mp4", "-i"]).arg(self.made.url());
        command.args(["-map", "0:v:0", "-c", "copy", "-movflags", "+faststart", "-f", "mp4", "-y"]).arg(whole.url());
        let (output, _) = canceller.run(&mut command, &[])?.ok_or_else(|| unsaved("cancelled"))?;
        if !output.status.success() || !has_a_picture(&whole) {
            return Err(unsaved(format!("{}: {}", output.status, String::from_utf8_lossy(&output.stderr))));
        }
        Ok(whole)
    }

    /// The GIF, from the kept frames and the palette of them all.
    fn draw_gif(&self, palette: &[u8], canceller: &Canceller) -> Result<Temporary, Error> {
        let again;
        let palette = if palette.is_empty() {
            again = self.palette_again(canceller)?;
            &again
        } else {
            palette
        };
        let gif = Temporary::beside(&self.path).map_err(unsaved)?;
        let mut command = (self.converter)();
        command.args(["-protocol_whitelist", "file", "-f", "matroska", "-i"]).arg(self.made.url());
        command.args(["-protocol_whitelist", "pipe", "-f", "png_pipe", "-i", "pipe:0"]);
        // A faint, regular dither: noise would blur thin characters and make the file large.
        let graph = "paletteuse=dither=bayer:bayer_scale=5:diff_mode=rectangle";
        command.args(["-lavfi", graph, "-loop", "0", "-f", "gif", "-y"]).arg(gif.url());
        command.stdin(Stdio::piped());
        let (output, fed) = canceller.run(&mut command, palette)?.ok_or_else(|| unsaved("cancelled"))?;
        if !output.status.success() || !fed || !has_a_picture(&gif) {
            return Err(unsaved(format!("{}: {}", output.status, String::from_utf8_lossy(&output.stderr))));
        }
        Ok(gif)
    }

    /// The palette from the kept frames, for a recording whose FFmpeg ended before it gave one.
    fn palette_again(&self, canceller: &Canceller) -> Result<Vec<u8>, Error> {
        let palette = Temporary::beside(&self.path).map_err(unsaved)?;
        let mut command = ffmpeg();
        command.args(["-protocol_whitelist", "file", "-f", "matroska", "-i"]).arg(self.made.url());
        command.args(["-vf", "palettegen", "-frames:v", "1", "-c:v", "png", "-f", "image2pipe", "-y"]);
        command.arg(palette.url());
        canceller.run(&mut command, &[])?.ok_or_else(|| unsaved("cancelled"))?;
        std::fs::read(palette.path()).map_err(unsaved)
    }

    /// The MP4 again with the sound in it. `None` where there is no sound to be had: the movie is then silent.
    fn add_sound(&self, canceller: &Canceller) -> Result<Option<Temporary>, Error> {
        let Some(sound) = &self.sound else { return Ok(None) };
        // Every FFmpeg reads from the start: they share the place in the file.
        let file = || {
            let mut file = &sound.file;
            file.seek(SeekFrom::Start(0)).ok()?;
            file.try_clone().ok()
        };
        let Some(codec) = file().and_then(|file| sound_codec(file, canceller)) else { return Ok(None) };
        let seconds = self.frames as f64 * f64::from(self.rate.1) / f64::from(self.rate.0);
        // AAC and MP3 play everywhere and are copied; so would others be, but not every player knows them.
        let copy: &[&str] = &["-c:a", "copy"];
        // Not the coder FFmpeg 9.1 takes by itself (nmr): on some sounds it never ends.
        let encode: &[&str] = &["-c:a", "aac", "-aac_coder", "twoloop", "-b:a", "192k"];
        // Not from a place within: a copy takes sound from before it along, which not every player leaves out.
        let as_it_is = sound.from == 0.0 && matches!(codec.as_str(), "aac" | "mp3");
        let ways = if as_it_is { vec![copy, encode] } else { vec![encode] };
        for way in ways {
            let with = Temporary::beside(&self.path).map_err(unsaved)?;
            let Some(file) = file() else { break };
            let mut command = (self.converter)();
            command.args(["-protocol_whitelist", "file", "-f", "mp4", "-i"]).arg(self.made.url());
            command.args(["-ss", &format!("{:.6}", sound.from), "-t", &format!("{seconds:.6}")]);
            input(&mut command, file);
            command.args(["-map", "0:v:0", "-map", "1:a:0", "-c:v", "copy"]).args(way);
            command.args(["-movflags", "+faststart", "-f", "mp4", "-y"]).arg(with.url());
            let Some((output, _)) = canceller.run(&mut command, &[])? else { break };
            if output.status.success() && has_a_picture(&with) {
                // Written over in the meantime, it is not the sound of these pictures.
                return Ok((stamp(&sound.file) == sound.stamp).then_some(with));
            }
            let log = String::from_utf8_lossy(&output.stderr);
            if log.contains("No space left") {
                return Err(unsaved(log));
            }
        }
        Ok(None)
    }
}

/// What FFmpeg made takes the place of what it was made from only if this says so: ending well is no proof of it.
fn has_a_picture(made: &Temporary) -> bool {
    has_pictures(ffmpeg(), made) == Some(true)
}

/// Whether a file that FFmpeg wrote, whole or not, got as far as a picture. `None` where that couldn't be
/// found out: it is `Some(false)` only of an empty file, or one FFmpeg read without a complaint and found none in.
fn has_pictures(mut ffmpeg: Command, made: &Temporary) -> Option<bool> {
    if std::fs::metadata(made.path()).is_ok_and(|file| file.len() == 0) {
        return Some(false);
    }
    ffmpeg.args(["-protocol_whitelist", "file", "-i"]).arg(made.url()).stdin(Stdio::null());
    ffmpeg.args(["-map", "0:v:0", "-c", "copy", "-frames:v", "1", "-f", "framecrc", "pipe:1"]);
    let output = Cancellers::default().output(&mut ffmpeg).ok()?;
    let said = String::from_utf8_lossy(&output.stdout);
    let says = |start| said.lines().any(|line| line.starts_with(start));
    if says("0,") {
        return Some(true);
    }
    // FFmpeg describes the video it opened, packets or none. Another program may end well and say nothing.
    let looked = says("#tb 0:") && says("#codec_id 0:");
    (looked && output.status.success() && output.stderr.is_empty()).then_some(false)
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
    use crate::media::process::{Process, open};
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
            let mut movie = Movie::create(&path, size, (25, 1), Some((File::open(&source).unwrap(), 0.5))).unwrap();
            for number in 0..30 {
                movie.write(&flat(number, size)).unwrap();
            }
            assert_eq!(movie.finish().unwrap(), Saved::Whole);
            assert_eq!(check_colours(&path, (66, 50)), 30);
            let seconds = sound_seconds(&path);
            assert!((seconds - 1.2).abs() < 0.1, "{seconds} of {}", source.display());
        }
        assert_eq!(folder.names(), ["aac.m4a", "out %d.mp4", "vorbis.ogg"]);

        // A source that is no file of any kind, and one that is written over in the meantime, still give a movie.
        std::fs::write(folder.0.join("broken"), b"not sound").unwrap();
        for (source, written_over) in [("broken", false), ("aac.m4a", true)] {
            let source = folder.0.join(source);
            let path = folder.0.join("silent.mp4");
            let sound = (File::open(&source).unwrap(), 0.0);
            let mut movie = Movie::create(&path, (64, 48), (25, 1), Some(sound)).unwrap();
            movie.write(&flat(0, (64, 48))).unwrap();
            if written_over {
                File::options().append(true).open(&source).unwrap().write_all(b"other").unwrap();
            }
            assert_eq!(movie.finish().unwrap(), Saved::Silent);
            assert_eq!(read_picture(&path, 100).unwrap().width, 64);
            assert_eq!(sound_seconds(&path), 0.0);
        }
    }

    /// The second the first loud sample is at.
    fn beep(path: &Path, options: &[&str]) -> f64 {
        let mut command = ffmpeg();
        command.args(options).arg("-i").arg(path);
        command.args(["-map", "0:a:0", "-ac", "1", "-ar", "48000", "-af", "aresample=first_pts=0"]);
        let samples = command.args(["-f", "s16le", "pipe:1"]).output().unwrap().stdout;
        let loud = |sample: &[u8; 2]| i16::from_le_bytes(*sample).unsigned_abs() > 3000;
        samples.as_chunks().0.iter().position(loud).expect("a beep") as f64 / 48000.0
    }

    #[test]
    fn sound_and_pictures_of_a_marked_part_stay_together() {
        let folder = Folder::new("together");
        // A flash and a beep, both two seconds in. The mark at 1.5 s is on a frame, not on a packet of the sound.
        let flash = "color=black:s=64x48:r=30:d=4,drawbox=enable='between(t,2,2.1)':color=white:t=fill";
        let loud = "aevalsrc='if(between(t,2,2.1),0.8*sin(2*PI*1000*t),0)':s=48000:d=4";
        for (name, codec) in [("aac.mp4", "aac"), ("vorbis.mkv", "libvorbis")] {
            let inputs = ["-f", "lavfi", "-i", flash, "-f", "lavfi", "-i", loud, "-pix_fmt", "yuv420p"];
            let source = folder.make(name, &[&inputs[..], &["-c:v", "libx264", "-g", "90", "-c:a", codec]].concat());
            let Media::Video(clip) = probe(&source).unwrap() else { panic!("a video") };
            let mut video = Video::open(&clip, 1.5, 64).unwrap();
            let mut frame = Frame::default();
            let from = video.read(&mut frame).unwrap().unwrap();
            let path = folder.0.join("part.mp4");
            let sound = (File::open(&source).unwrap(), from);
            let mut movie = Movie::create(&path, (64, 48), clip.rate, Some(sound)).unwrap();
            movie.write(&frame).unwrap();
            while video.read(&mut frame).unwrap().is_some() {
                movie.write(&frame).unwrap();
            }
            assert_eq!(movie.finish().unwrap(), Saved::Whole);

            let Media::Video(part) = probe(&path).unwrap() else { panic!("a video") };
            let mut video = Video::open(&part, 0.0, 64).unwrap();
            let flashed = loop {
                let seconds = video.read(&mut frame).unwrap().expect("a flash");
                if frame.rgba[0] > 128 {
                    break seconds;
                }
            };
            assert!((flashed - 0.5).abs() < 0.001, "{name}: {flashed}");
            // Also for a player that does not leave out what a file says it should.
            for options in [&[][..], &["-ignore_editlist", "1"]] {
                let beeped = beep(&path, options);
                assert!((beeped - flashed).abs() < 0.025, "{name} {options:?}: beep at {beeped}, flash at {flashed}");
            }
        }
    }

    #[test]
    fn a_recording_that_cannot_take_its_place_is_kept_beside_it() {
        let folder = Folder::new("in-the-way");
        let path = folder.0.join("out.mp4");
        std::fs::create_dir(&path).unwrap();
        let mut movie = Movie::record(&path, (64, 48), (25, 1)).unwrap();
        for number in 0..30 {
            movie.write(&flat(number, (64, 48))).unwrap();
        }
        let beside = folder.0.join("out 2.mp4");
        assert_eq!(movie.finish().unwrap(), Saved::Elsewhere(beside.clone()));
        assert_eq!(check_colours(&beside, (64, 48)), 30);
        assert_eq!(folder.names(), ["out 2.mp4", "out.mp4"]);
    }

    #[test]
    fn a_recording_whose_ffmpeg_ends_keeps_what_there_was() {
        let folder = Folder::new("cut-off");
        let size = (160, 120);
        for name in ["cut.mp4", "cut.gif"] {
            let path = folder.0.join(name);
            std::fs::write(&path, b"old").unwrap();
            let mut movie = Movie::record(&path, size, (25, 1)).unwrap();
            for number in 0..400 {
                movie.write(&flat(number, size)).unwrap();
            }
            // Not a cancel: as if it had ended by itself.
            let ffmpeg = movie.canceller();
            ffmpeg.child().kill().unwrap();
            ffmpeg.child().wait().unwrap();
            assert!(movie.write(&flat(0, size)).is_err());
            assert_eq!(movie.finish().unwrap(), Saved::Cut(path.clone()), "{name}");
            let count = check_colours(&path, size);
            assert!((100..=400).contains(&count), "{name}: {count}");
        }
        assert_eq!(folder.names(), ["cut.gif", "cut.mp4"]);
    }

    #[test]
    fn a_recording_that_cannot_be_looked_into_is_kept_and_goes_over_nothing() {
        let folder = Folder::new("unreadable");
        for name in ["out.mp4", "out.gif", "out.mkv"] {
            std::fs::write(folder.0.join(name), b"old").unwrap();
        }
        for (name, kept) in [("out.mp4", "out 2.mp4"), ("out.gif", "out 2.mkv")] {
            let mut movie = Movie::record(&folder.0.join(name), (64, 48), (25, 1)).unwrap();
            movie.write(&flat(0, (64, 48))).unwrap();
            let ffmpeg = movie.canceller();
            ffmpeg.child().kill().unwrap();
            ffmpeg.child().wait().unwrap();
            assert!(movie.write(&flat(1, (64, 48))).is_err());
            // FFmpeg can't read this, so it can't tell that there is nothing in it.
            std::fs::write(movie.made.path(), b"footage").unwrap();
            let kept = folder.0.join(kept);
            assert_eq!(movie.finish().unwrap(), Saved::Cut(kept.clone()), "{name}");
            assert_eq!(std::fs::read(kept).unwrap(), b"footage", "{name}");
            assert_eq!(std::fs::read(folder.0.join(name)).unwrap(), b"old", "{name}");
        }
        assert_eq!(folder.names(), ["out 2.mkv", "out 2.mp4", "out.gif", "out.mkv", "out.mp4"]);
    }

    /// Ends well, whatever it is asked, and writes nothing.
    fn mute() -> Command {
        let mut command = Command::new("cmd");
        command.args(["/c", "rem"]);
        command
    }

    #[test]
    fn a_recording_whose_conversion_writes_nothing_stays_as_it_was_written() {
        let folder = Folder::new("mute-recording");
        std::fs::write(folder.0.join("out.gif"), b"old").unwrap();
        // What a GIF is made from is a large video, which goes over no file.
        let kept = [folder.0.join("out.mp4"), folder.0.join("out.mkv")];
        let saved = ["out.mp4", "out.gif"].map(|name| {
            let mut movie = Movie::record(&folder.0.join(name), (64, 48), (25, 1)).unwrap();
            for number in 0..30 {
                movie.write(&flat(number, (64, 48))).unwrap();
            }
            movie.converter = mute;
            movie.finish().unwrap()
        });
        assert_eq!(saved, [Saved::Whole, Saved::Elsewhere(kept[1].clone())]);
        for path in kept {
            assert_eq!(check_colours(&path, (64, 48)), 30, "{}", path.display());
        }
        assert_eq!(std::fs::read(folder.0.join("out.gif")).unwrap(), b"old");
        assert_eq!(folder.names(), ["out.gif", "out.mkv", "out.mp4"]);
    }

    #[test]
    fn a_file_without_a_picture_takes_no_ones_place() {
        let folder = Folder::new("mute-export");
        let sound = folder.make("sound.m4a", &["-f", "lavfi", "-i", "sine=d=1", "-c:a", "aac"]);
        for name in ["old.mp4", "old.gif"] {
            std::fs::write(folder.0.join(name), b"old").unwrap();
        }
        let before = folder.names();
        let framed = |mut movie: Movie| {
            movie.write(&flat(0, (64, 48))).unwrap();
            movie
        };
        let export = |name| framed(Movie::create(&folder.0.join(name), (64, 48), (25, 1), None).unwrap());

        // The first FFmpeg ends well and leaves its file empty.
        let record = |name| framed(Movie::record(&folder.0.join(name), (64, 48), (25, 1)).unwrap());
        for mut movie in [export("old.mp4"), record("old.mp4")] {
            movie.process = Process::spawn(&mut mute()).unwrap().0;
            std::fs::write(movie.made.path(), b"").unwrap();
            assert!(movie.finish().is_err());
        }

        let mut movie = export("old.gif");
        movie.converter = mute;
        assert!(movie.finish().is_err());
        assert_eq!(folder.names(), before);
        for name in ["old.mp4", "old.gif"] {
            assert_eq!(std::fs::read(folder.0.join(name)).unwrap(), b"old", "{name}");
        }

        // Where only adding the sound writes nothing, the movie is silent.
        let path = folder.0.join("old.mp4");
        let part = (File::open(&sound).unwrap(), 0.0);
        let mut movie = framed(Movie::create(&path, (64, 48), (25, 1), Some(part)).unwrap());
        movie.converter = mute;
        assert_eq!(movie.finish().unwrap(), Saved::Silent);
        assert_eq!(read_picture(&path, 100).unwrap().width, 64);
    }

    #[test]
    fn only_a_file_that_proves_empty_has_no_picture() {
        let folder = Folder::new("looked-into");
        let fragments = ["-movflags", "+empty_moov+default_base_moof", "-frag_duration", "1000000"];
        let source = ["-f", "lavfi", "-i", "testsrc2=s=64x48:d=1", "-pix_fmt", "yuv420p"];
        let whole = std::fs::read(folder.make("whole.mp4", &[&source[..], &fragments].concat())).unwrap();
        let first = whole.windows(4).position(|name| name == b"moof").unwrap() - 4;
        let made = Temporary::beside(&folder.0.join("part.mp4")).unwrap();
        let gone = || Command::new(folder.0.join("gone.exe"));
        let look = |bytes: &[u8], program: Command| {
            std::fs::write(made.path(), bytes).unwrap();
            has_pictures(program, &made)
        };
        assert_eq!(look(&whole, gone()), None, "FFmpeg can't be started");
        assert_eq!(look(b"footage", ffmpeg()), None, "a file FFmpeg can't read");
        assert_eq!(look(&whole[..first + 1000], ffmpeg()), None, "one it complains about");
        assert_eq!(look(&whole, ffmpeg()), Some(true));
        assert_eq!(look(&whole[..first], ffmpeg()), Some(false), "a header and nothing after it");
        assert_eq!(look(&whole[..first], mute()), None, "a program that ends well and says nothing");
        assert_eq!(look(b"", gone()), Some(false), "nothing at all");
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
                let part = (File::open(&sound).unwrap(), 0.0);
                let mut movie = Movie::create(&path, (64, 48), (25, 1), Some(part)).unwrap();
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
