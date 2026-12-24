//! FFmpeg's PAM pictures, as they come through a pipe: a text header with the size, then the pixels.

use std::io::{BufRead, Read};

use super::{MOST_PIXELS, TOO_LARGE, UNREADABLE};
use crate::{Error, Frame};

/// Reads the next picture into `frame`, keeping its memory. `false` at the end of the pipe.
pub(super) fn read(from: &mut impl BufRead, frame: &mut Frame) -> Result<bool, Error> {
    let bad = || Error::new(UNREADABLE, "FFmpeg sent no whole picture");
    let (mut width, mut height) = (0u32, 0u32);
    let mut line = Vec::new();
    for number in 0.. {
        line.clear();
        (&mut *from).take(64).read_until(b'\n', &mut line).map_err(|e| Error::new(UNREADABLE, e))?;
        if number == 0 && line.is_empty() {
            return Ok(false);
        }
        let text = line.strip_suffix(b"\n").and_then(|l| std::str::from_utf8(l).ok()).ok_or_else(bad)?;
        match text.split_once(' ') {
            Some(("WIDTH", value)) => width = value.parse().map_err(|_| bad())?,
            Some(("HEIGHT", value)) => height = value.parse().map_err(|_| bad())?,
            _ if text == "ENDHDR" => break,
            _ if number > 8 => return Err(bad()),
            _ => {}
        }
    }
    let pixels = u64::from(width) * u64::from(height);
    if pixels > MOST_PIXELS {
        return Err(Error::new(TOO_LARGE, format!("{width}x{height}")));
    }
    if pixels == 0 {
        return Err(bad());
    }
    (frame.width, frame.height) = (width, height);
    frame.rgba.resize(pixels as usize * 4, 0);
    from.read_exact(&mut frame.rgba).map_err(|e| Error::new(UNREADABLE, e))?;
    Ok(true)
}
