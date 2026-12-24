//! Still pictures: a file to a `Frame`, a `Frame` to a PNG.

use std::io::Write;
use std::path::Path;
use std::process::Stdio;

use super::process::{Cancellers, ffmpeg, input, open, spawn_error};
use super::temporary::write_whole;
use super::{MOST_PIXELS, NOT_STARTED, TOO_LARGE, UNREADABLE, UNSAVED, pam};
use crate::{Error, Frame};

/// The first picture in a file, upright, its longest side at most `most` pixels.
// shortcut: AVIF transparency is a second stream and is lost; merge it in when someone needs it.
pub fn read_picture(path: &Path, most: u32) -> Result<Frame, Error> {
    read_picture_with(path, most, &Cancellers::default())
}

/// `read_picture`, which a cancel of `cancel` ends with an error.
pub fn read_picture_with(path: &Path, most: u32, cancel: &Cancellers) -> Result<Frame, Error> {
    let file = open(path)?;
    let mut command = ffmpeg();
    input(&mut command, file);
    command.args(["-frames:v", "1", "-vf", &scale_to_fit(most), "-pix_fmt", "rgba"]);
    command.args(["-c:v", "pam", "-f", "image2pipe", "pipe:1"]);
    let output = cancel.output(&mut command)?;

    let log = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        return Err(unreadable(format!("{}: {log}", output.status)));
    }
    let mut frame = Frame::default();
    if !pam::read(&mut output.stdout.as_slice(), &mut frame)? {
        return Err(Error::new(UNREADABLE, "FFmpeg sent no picture"));
    }
    Ok(frame)
}

/// The scaling that makes the longest side at most `most`, whatever comes in.
pub(super) fn scale_to_fit(most: u32) -> String {
    let most = most.max(1);
    let fit = |side| format!("'max(1,round({side}*min(1,{most}/max(iw,ih))))'");
    format!("scale=w={}:h={}:flags=lanczos+accurate_rnd+full_chroma_int", fit("iw"), fit("ih"))
}

/// The error for a file FFmpeg didn't read, from what it said about it.
pub(super) fn unreadable(detail: String) -> Error {
    // FFmpeg's words when it refuses a size: `Picture size 20000x20000 ...`.
    let too_large = detail.split("Picture size ").skip(1).any(|rest| {
        let size = rest.split_whitespace().next().and_then(|s| s.split_once('x'));
        let side = |s: &str| s.parse::<u64>().unwrap_or(0);
        size.is_some_and(|(w, h)| side(w).saturating_mul(side(h)) > MOST_PIXELS)
    });
    Error::new(if too_large { TOO_LARGE } else { UNREADABLE }, detail)
}

/// Writes the frame as a PNG. The file at `path` is replaced only once the new one is whole.
pub fn write_png(path: &Path, frame: &Frame) -> Result<(), Error> {
    let size = u64::from(frame.width) * u64::from(frame.height);
    if size == 0 || size.checked_mul(4) != Some(frame.rgba.len() as u64) {
        let detail = format!("{}x{} with {} bytes", frame.width, frame.height, frame.rgba.len());
        return Err(Error::new(UNSAVED, detail));
    }
    write_whole(path, &encode_png(frame)?).map_err(|e| Error::new(UNSAVED, e))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::testing::Folder;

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
        assert_eq!(folder.names(), ["-concat%d.png"], "no temporary file left");
    }

    #[cfg(windows)]
    #[test]
    fn the_old_file_survives_a_write_that_fails() {
        use std::os::windows::fs::OpenOptionsExt;

        let folder = Folder::new("kept");
        let path = folder.0.join("a.txt");
        std::fs::write(&path, b"old").unwrap();
        // Another program has it open and lets others read and write it, but not put another in its place: writing
        // into it would work, and leave it half done if the disk were full.
        let held = std::fs::OpenOptions::new().read(true).share_mode(1 | 2).open(&path).unwrap();
        assert!(write_whole(&path, b"new").is_err());
        drop(held);
        assert_eq!(std::fs::read(&path).unwrap(), b"old");
        assert_eq!(folder.names(), ["a.txt"], "no temporary file left");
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
        let none = read_picture(&folder.0.join("none.png"), 100).unwrap_err();
        assert_eq!(none.message, crate::media::UNOPENABLE);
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
