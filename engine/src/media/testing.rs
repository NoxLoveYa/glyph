//! What the tests of the media parts share.

use std::path::PathBuf;
use std::process::Command;

use super::process::ffmpeg;

/// A folder of its own for one test, removed at the end.
pub struct Folder(pub PathBuf);

impl Folder {
    pub fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("glyph-test-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    /// Makes a file with FFmpeg: `arguments` is everything before its name.
    pub fn make(&self, name: &str, arguments: &[&str]) -> PathBuf {
        let path = self.0.join(name);
        // The FFmpeg that Glyph ships is tested with files it can't always write itself: GLYPH_TEST_MAKER names a full
        // one to make them.
        let mut command = match std::env::var_os("GLYPH_TEST_MAKER") {
            Some(maker) => {
                let mut command = Command::new(maker);
                command.args(["-hide_banner", "-loglevel", "error"]);
                command
            }
            None => ffmpeg(),
        };
        let status = command.args(arguments).arg(&path).status().unwrap();
        assert!(status.success(), "{name}");
        path
    }

    pub fn names(&self) -> Vec<String> {
        let entries = std::fs::read_dir(&self.0).unwrap();
        let mut names: Vec<_> = entries.map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
