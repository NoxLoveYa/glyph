//! The app as it is on this PC, from its uninstall entry.

use std::{
    fs,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

use windows_registry::CURRENT_USER;
use windows_sys::Win32::{
    Foundation::ERROR_SHARING_VIOLATION,
    Storage::FileSystem::{
        DELETE, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_WRITE_DATA,
    },
};

use crate::app;

pub const SHARE_ALL: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Installed {
    pub version: String,
    pub dir: PathBuf,
    /// The switches that were on.
    pub tasks: Vec<String>,
    /// The program of Inno Setup that removes it.
    pub uninstaller: PathBuf,
}

/// What is installed, or `None`.
pub fn find() -> Option<Installed> {
    let key = CURRENT_USER
        .open(format!(
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{}_is1",
            app::APP_ID
        ))
        .ok()?;
    let text = |name: &str| key.get_string(name).unwrap_or_default();
    // `"C:\...\unins000.exe" /VERYSILENT`: the other command starts this program.
    let command = text("QuietUninstallString");
    let uninstaller = command.strip_prefix('"')?.split('"').next()?;
    Some(Installed {
        version: text("DisplayVersion"),
        dir: text("InstallLocation").trim_end_matches('\\').into(),
        tasks: text("Inno Setup: Selected Tasks")
            .split(',')
            .filter(|task| !task.is_empty())
            .map(str::to_owned)
            .collect(),
        uninstaller: uninstaller.into(),
    })
}

impl Installed {
    pub fn exe(&self) -> PathBuf {
        self.dir.join(app::APP_EXE)
    }
}

/// A program that runs, or a file another program holds: Windows would not let it be replaced.
pub fn in_use(file: &Path) -> bool {
    let opened = fs::OpenOptions::new()
        .access_mode(DELETE | FILE_WRITE_DATA)
        .share_mode(SHARE_ALL)
        .open(file);
    opened.is_err_and(|e| e.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32))
}

/// The folder the app writes to, when there is one.
pub fn data() -> Option<PathBuf> {
    let folder = app::folder(app::DATA_DIR);
    (!app::DATA_DIR.is_empty() && folder.is_dir()).then_some(folder)
}

/// The bytes in a folder. Links are not followed.
pub fn size(folder: &Path) -> u64 {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .filter_map(|entry| Some((entry.path(), entry.metadata().ok()?)))
        .map(|(path, about)| {
            if about.is_dir() {
                size(&path)
            } else if about.is_file() {
                about.len()
            } else {
                0
            }
        })
        .sum()
}
