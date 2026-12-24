//! Reading and writing files with FFmpeg.
//!
//! FFmpeg gets the files of others as an open file, never a name: nothing in a name can be taken for an option, a
//! protocol or a pattern, and nothing inside a file can make FFmpeg open another one.

mod camera;
mod job;
mod movie;
mod pam;
mod picture;
mod probe;
mod process;
mod temporary;
#[cfg(test)]
mod testing;
mod video;

pub use camera::{Camera, cameras};
pub use movie::{Movie, Saved};
pub use picture::{read_picture, read_picture_with, write_png};
pub use probe::{Clip, Media, probe, probe_with};
pub use process::{Canceller, Cancellers, Program, program};
pub use temporary::write_whole;
pub use video::Video;

const MOST_PIXELS: u64 = 100_000_000;

const UNREADABLE: &str = "Glyph can't read this file. Try a PNG, JPG, WebP, GIF or MP4.";
const UNOPENABLE: &str = "Glyph can't open this file. Check that it's still there and that you're allowed to read it.";
const TOO_LARGE: &str = "This picture is larger than 100 megapixels. Make it smaller, then try again.";
const UNSAVED: &str = "Glyph couldn't save the picture. Check that the disk has space, or choose another folder.";
const NO_FFMPEG: &str = "Glyph can't find FFmpeg. Put ffmpeg.exe next to the app, then try again.";
const NOT_STARTED: &str = "Glyph couldn't run FFmpeg. Restart the app and try again.";
const UNSAVED_VIDEO: &str = "Glyph couldn't save the video. Check that the disk has space, or choose another folder.";
const BROKEN: &str = "Glyph couldn't read the rest of this video. The file may be damaged; try another copy.";
const NO_CAMERA: &str =
    "Glyph can't use this camera. Check that it's plugged in and that no other app is using it, then try again.";
const NO_PICTURE: &str = "The camera sends no picture. Check that no other app is using it, then try again.";
