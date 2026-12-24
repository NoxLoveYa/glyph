//! Reading and writing files with FFmpeg.
//!
//! FFmpeg only ever sees pipes and an open file, never a name: nothing in a name can be taken for an option, a
//! protocol or a pattern, and nothing inside a file can make FFmpeg open another one.

use std::fs::File;
use std::io::{ErrorKind, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

use crate::{Error, Frame};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const MOST_PIXELS: u64 = 100_000_000;

const UNREADABLE: &str = "Glyph can't read this file. Try a PNG, JPG or WebP.";
const UNOPENABLE: &str = "Glyph can't open this file. Check that it's still there and that you're allowed to read it.";
const TOO_LARGE: &str = "This picture is larger than 100 megapixels. Make it smaller, then try again.";
const UNSAVED: &str = "Glyph couldn't save the picture. Check that the disk has space, or choose another folder.";
const NO_FFMPEG: &str = "Glyph can't find FFmpeg. Put ffmpeg.exe next to the app, then try again.";
const NOT_STARTED: &str = "Glyph couldn't run FFmpeg. Restart the app and try again.";

/// The first picture in a file, upright, its longest side at most `most` pixels.
// shortcut: AVIF transparency is a second stream and is lost; merge it in when someone needs it.
pub fn read_picture(path: &Path, most: u32) -> Result<Frame, Error> {
    let file = File::open(path).map_err(|e| Error::new(UNOPENABLE, e))?;
    let most = most.max(1);
    let fit = |side| format!("'max(1,round({side}*min(1,{most}/max(iw,ih))))'");
    let scale = format!("scale=w={}:h={}:flags=lanczos+accurate_rnd+full_chroma_int", fit("iw"), fit("ih"));

    let mut command = ffmpeg();
    command.args(["-protocol_whitelist", "fd", "-max_pixels", &MOST_PIXELS.to_string(), "-i", "fd:"]);
    command.args(["-frames:v", "1", "-vf", &scale, "-pix_fmt", "rgba", "-c:v", "pam", "-f", "image2pipe", "pipe:1"]);
    let output = command.stdin(file).output().map_err(spawn_error)?;

    let log = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        let message = if too_large(&log) { TOO_LARGE } else { UNREADABLE };
        return Err(Error::new(message, format!("{}: {log}", output.status)));
    }
    parse_pam(output.stdout)
}

/// Whether FFmpeg refused a size: `Picture size 20000x20000 ...`.
fn too_large(log: &str) -> bool {
    log.split("Picture size ").skip(1).any(|rest| {
        let size = rest.split_whitespace().next().and_then(|s| s.split_once('x'));
        let side = |s: &str| s.parse::<u64>().unwrap_or(0);
        size.is_some_and(|(w, h)| side(w).saturating_mul(side(h)) > MOST_PIXELS)
    })
}

/// FFmpeg's PAM: a text header with the size, then the pixels.
fn parse_pam(mut bytes: Vec<u8>) -> Result<Frame, Error> {
    const END: &[u8] = b"ENDHDR\n";
    let bad = || Error::new(UNREADABLE, "FFmpeg sent no whole picture");
    let start = bytes.windows(END.len()).take(256).position(|w| w == END).ok_or_else(bad)? + END.len();
    let header = String::from_utf8_lossy(&bytes[..start]);
    let field = |name| {
        let line = header.lines().find_map(|l| l.strip_prefix(name));
        line.and_then(|v| v.trim().parse::<u32>().ok()).ok_or_else(bad)
    };
    let (width, height) = (field("WIDTH ")?, field("HEIGHT ")?);
    let pixels = u64::from(width) * u64::from(height);
    if pixels > MOST_PIXELS {
        return Err(Error::new(TOO_LARGE, format!("{width}x{height}")));
    }
    bytes.drain(..start);
    if pixels == 0 || bytes.len() as u64 != pixels * 4 {
        return Err(bad());
    }
    Ok(Frame { width, height, rgba: bytes })
}

/// Writes the frame as a PNG. The file at `path` is replaced only once the new one is whole.
pub fn write_png(path: &Path, frame: &Frame) -> Result<(), Error> {
    let size = u64::from(frame.width) * u64::from(frame.height);
    if size == 0 || size.checked_mul(4) != Some(frame.rgba.len() as u64) {
        let detail = format!("{}x{} with {} bytes", frame.width, frame.height, frame.rgba.len());
        return Err(Error::new(UNSAVED, detail));
    }
    let png = encode_png(frame)?;

    static NEXT: AtomicU32 = AtomicU32::new(0);
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(format!(".{}-{}.part", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let temporary = PathBuf::from(temporary);
    let mut file = File::create_new(&temporary).map_err(|e| Error::new(UNSAVED, e))?;
    let written = file.write_all(&png).and_then(|()| file.sync_all());
    drop(file);
    written.and_then(|()| std::fs::rename(&temporary, path)).map_err(|e| {
        let _ = std::fs::remove_file(&temporary);
        Error::new(UNSAVED, e)
    })
}

fn encode_png(frame: &Frame) -> Result<Vec<u8>, Error> {
    let mut command = ffmpeg();
    command.args(["-f", "rawvideo", "-pix_fmt", "rgba", "-video_size", &format!("{}x{}", frame.width, frame.height)]);
    command.args(["-i", "pipe:0", "-frames:v", "1", "-c:v", "png", "-pred", "mixed", "-pix_fmt", "rgba"]);
    command.args(["-f", "image2pipe", "pipe:1"]);
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(spawn_error)?;
    let mut stdin = child.stdin.take().expect("stdin is piped");
    // The pixels go in on their own thread: FFmpeg may fill its output pipes before it has taken them all.
    let (fed, output) = std::thread::scope(|scope| {
        let fed = scope.spawn(move || stdin.write_all(&frame.rgba));
        let output = child.wait_with_output();
        (fed.join().expect("writing to a pipe doesn't panic"), output)
    });
    let output = output.map_err(|e| Error::new(NOT_STARTED, e))?;
    if !output.status.success() || fed.is_err() || output.stdout.is_empty() {
        let detail = format!("{}: {}", output.status, String::from_utf8_lossy(&output.stderr));
        return Err(Error::new(UNSAVED, detail));
    }
    Ok(output.stdout)
}

/// `ffmpeg.exe` next to the app, else the one on PATH.
fn ffmpeg() -> Command {
    let beside = std::env::current_exe().ok().map(|exe| exe.with_file_name("ffmpeg.exe"));
    let mut command = Command::new(beside.filter(|p| p.is_file()).unwrap_or_else(|| "ffmpeg.exe".into()));
    command.creation_flags(CREATE_NO_WINDOW).args(["-hide_banner", "-loglevel", "error"]);
    command
}

fn spawn_error(e: std::io::Error) -> Error {
    let message = if e.kind() == ErrorKind::NotFound { NO_FFMPEG } else { NOT_STARTED };
    Error::new(message, e)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own for one test, removed at the end.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("glyph-test-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Red on the left, half transparent blue on the right.
    fn halves(width: u32, height: u32) -> Frame {
        let pixel = |x| if x < width / 2 { [255, 0, 0, 255] } else { [0, 0, 255, 128] };
        let rgba = (0..height).flat_map(|_| (0..width).flat_map(pixel)).collect();
        Frame { width, height, rgba }
    }

    #[test]
    fn a_png_comes_back_as_it_was_whatever_its_name() {
        let folder = Folder::new("round");
        // A name FFmpeg would take for a pattern, over a file that is already there.
        let path = folder.0.join("-concat%d.png");
        std::fs::write(&path, b"old").unwrap();
        let frame = halves(16, 8);
        write_png(&path, &frame).unwrap();
        assert_eq!(read_picture(&path, 4000).unwrap(), frame);
        assert_eq!(std::fs::read_dir(&folder.0).unwrap().count(), 1, "no temporary file left");
    }

    #[test]
    fn most_shrinks_and_keeps_the_proportions() {
        let folder = Folder::new("most");
        let path = folder.0.join("a.png");
        write_png(&path, &halves(400, 2)).unwrap();
        let small = read_picture(&path, 100).unwrap();
        assert_eq!((small.width, small.height), (100, 1), "a side never vanishes");
        write_png(&path, &halves(40, 80)).unwrap();
        let small = read_picture(&path, 20).unwrap();
        assert_eq!((small.width, small.height), (10, 20));
    }

    #[test]
    fn a_rotated_jpg_comes_out_upright() {
        let folder = Folder::new("turn");
        let (png, jpg) = (folder.0.join("a.png"), folder.0.join("a.jpg"));
        write_png(&png, &halves(32, 16)).unwrap();
        let mut command = ffmpeg();
        command.arg("-i").arg(&png).args(["-q:v", "2", "-update", "1"]).arg(&jpg);
        assert!(command.status().unwrap().success());
        // EXIF orientation 6, "turn a quarter clockwise to show", put in after the start-of-image marker.
        let exif = b"\xff\xe1\0\x22Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
        let mut bytes = std::fs::read(&jpg).unwrap();
        bytes.splice(2..2, exif.iter().copied());
        std::fs::write(&jpg, bytes).unwrap();

        let turned = read_picture(&jpg, 4000).unwrap();
        assert_eq!((turned.width, turned.height), (16, 32));
        let (top, bottom) = (&turned.rgba[..4], &turned.rgba[turned.rgba.len() - 4..]);
        assert!(top[0] > 200 && bottom[2] > 100 && bottom[0] < 60, "the left side is now on top: {top:?} {bottom:?}");
    }

    #[test]
    fn bad_files_give_a_sentence_for_a_person() {
        let folder = Folder::new("bad");
        let path = folder.0.join("a.png");
        std::fs::write(&path, b"not a picture at all, only words").unwrap();
        assert_eq!(read_picture(&path, 100).unwrap_err().to_string(), UNREADABLE);
        assert_eq!(read_picture(&folder.0.join("none.png"), 100).unwrap_err().message, UNOPENABLE);
        // A PNG header claiming a huge picture is refused by its size, before anything is decoded.
        for side in [12_000u32, 100_000] {
            let size = side.to_be_bytes();
            let header: [&[u8]; 4] = [b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR", &size, &size, b"\x08\x06\0\0\0\0\0\0\0"];
            let rest = b"\0\0\0\x01IDAT\0\0\0\0\0\0\0\0\0IEND\xae\x42\x60\x82";
            std::fs::write(&path, [header.concat().as_slice(), rest].concat()).unwrap();
            assert_eq!(read_picture(&path, 100).unwrap_err().message, TOO_LARGE, "{side}");
        }
    }
}
