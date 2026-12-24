//! The file a new one is written to before it takes the old one's place.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// Writes a file. What is at `path` is replaced only once the new one is whole.
pub fn write_whole(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temporary = Temporary::beside(path)?;
    std::fs::write(temporary.path(), bytes)?;
    temporary.replace(path)
}

/// A new file beside the target, removed on drop unless it took the target's place.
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

    pub fn replace(self, target: &Path) -> io::Result<()> {
        OpenOptions::new().write(true).open(&self.0)?.sync_all()?;
        std::fs::rename(&self.0, target)
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
