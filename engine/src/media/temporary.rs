//! The file a new one is written to before it takes the old one's place.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// Writes a file. What is at `path` is replaced only once the new one is whole.
pub fn write_whole(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temporary = Temporary::beside(path)?;
    std::fs::write(temporary.path(), bytes)?;
    temporary.replace(path)
}

/// A new file beside the target, removed on drop unless it took the target's place or was kept.
pub(super) struct Temporary(PathBuf);

impl Temporary {
    pub fn beside(target: &Path) -> io::Result<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let mut path = target.as_os_str().to_owned();
        path.push(format!(".{}-{}.part", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let path = PathBuf::from(path);
        File::create_new(&path)?;
        Ok(Self(path))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// The name for FFmpeg: with the protocol said, nothing in it is taken for an option or another protocol.
    pub fn url(&self) -> OsString {
        let mut url = OsString::from("file:");
        url.push(&self.0);
        url
    }

    pub fn replace(&self, target: &Path) -> io::Result<()> {
        OpenOptions::new().write(true).open(&self.0)?.sync_all()?;
        std::fs::rename(&self.0, target)
    }

    /// For what can't be made again. It goes to `target`, over what is there only if `over`. Where that can't be, it
    /// gets a free name beside it or in the videos folder, and where not even that can be, it stays where it is.
    pub fn keep(mut self, target: &Path, over: bool) -> PathBuf {
        if over && self.replace(target).is_ok() {
            return target.to_owned();
        }
        let videos = std::env::var_os("USERPROFILE").map(|home| Path::new(&home).join("Videos"));
        let folders = [target.parent(), videos.as_deref()];
        let there = folders.into_iter().flatten().find_map(|folder| self.move_into(folder, target));
        // An empty name is nothing to remove.
        there.unwrap_or_else(|| std::mem::take(&mut self.0))
    }

    /// To the target's name in `folder`, or the first "name 2" that is free.
    fn move_into(&self, folder: &Path, target: &Path) -> Option<PathBuf> {
        let stem = target.file_stem()?.to_string_lossy();
        let end = target.extension()?.to_string_lossy();
        for number in 1..1000 {
            let name = if number == 1 { format!("{stem}.{end}") } else { format!("{stem} {number}.{end}") };
            let path = folder.join(name);
            if path.exists() {
                continue;
            }
            match File::create_new(&path) {
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                Err(_) => return None,
            }
            // shortcut: to another drive this is a copy, which needs the room twice; fine for what a webcam records.
            if std::fs::rename(&self.0, &path).is_ok() || std::fs::copy(&self.0, &path).is_ok() {
                return Some(path);
            }
            let _ = std::fs::remove_file(&path);
            return None;
        }
        None
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
