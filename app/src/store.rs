//! The files Glyph remembers things in: JSON in `%APPDATA%\Glyph`.

use std::{
    ffi::OsString,
    fs::{File, TryLockError},
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use engine::look::Look;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{export::Choices, settings::Settings};

pub const MOST_RECENT: usize = 10;
/// How long a window waits for another one that reads or writes, which takes a moment. It may be the window's thread
/// that waits.
const PATIENCE: Duration = Duration::from_millis(300);

/// `settings.json`: how the window was left.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Left {
    pub theme: Theme,
    pub settings: Settings,
    pub font_files: Vec<PathBuf>,
    /// Newest first.
    pub recent: Vec<PathBuf>,
    /// Where the last picture was opened.
    pub folder: Option<PathBuf>,
    pub window: Option<Place>,
    /// Videos stop at their end instead of starting again.
    pub play_once: bool,
    /// The id of the camera used last. Settings from before have its name.
    pub camera: Option<String>,
    pub export: Choices,
}

/// The kit's own can't be saved. In the order of the choices in the settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Theme {
    #[default]
    System,
    Dark,
    Light,
}

/// What a window did to one of the two lists that all of them add to.
#[derive(Clone, Debug)]
pub enum Listed {
    /// A file was opened.
    Recent(PathBuf),
    FontFile(PathBuf),
    /// Nothing can be drawn with it.
    NoFontFile(PathBuf),
}

impl Left {
    pub fn list(&mut self, listed: &Listed) {
        match listed {
            Listed::Recent(path) => {
                self.recent.retain(|other| other != path);
                self.recent.insert(0, path.clone());
                self.recent.truncate(MOST_RECENT);
            }
            Listed::FontFile(path) => {
                if !self.font_files.contains(path) {
                    self.font_files.insert(0, path.clone());
                }
            }
            Listed::NoFontFile(path) => self.font_files.retain(|other| other != path),
        }
    }

    /// What is to be written over `now`, what the file has: all as this window has it, but the two lists as they are
    /// there, with what this window did to them since it last wrote. So another window's files stay, and what one of
    /// them removed does not come back.
    pub fn merged(&self, now: Option<Self>, since: &[Listed]) -> Self {
        let mut left = self.clone();
        if let Some(now) = now {
            (left.recent, left.font_files) = (now.recent, now.font_files);
            since.iter().for_each(|listed| left.list(listed));
        }
        left
    }

    /// `merged` for a window that could not read the file at its start and so started with the defaults: where it still
    /// has a default, what the file has stays.
    // shortcut: what was put back to its default meanwhile counts as unchanged; note each change if that matters.
    pub fn late(&self, now: Self, since: &[Listed]) -> Self {
        fn keep<T: PartialEq>(ours: &mut T, start: &T, theirs: T) {
            if ours == start {
                *ours = theirs;
            }
        }
        // The same for a struct, field by field.
        fn keep_fields<T: Serialize + DeserializeOwned>(ours: &mut T, start: &T, theirs: &T) {
            let fields = |value: &T| serde_json::to_value(value).unwrap_or_default();
            let (mut mixed, start, theirs) = (fields(ours), fields(start), fields(theirs));
            for (name, value) in mixed.as_object_mut().into_iter().flatten() {
                keep(value, &start[name], theirs[name].clone());
            }
            if let Ok(mixed) = serde_json::from_value(mixed) {
                *ours = mixed;
            }
        }
        let start = Self::default();
        let mut left = self.merged(Some(now.clone()), since);
        keep(&mut left.theme, &start.theme, now.theme);
        keep_fields(&mut left.settings.look, &start.settings.look, &now.settings.look);
        keep(&mut left.folder, &start.folder, now.folder);
        keep(&mut left.window, &start.window, now.window);
        keep(&mut left.play_once, &start.play_once, now.play_once);
        keep(&mut left.camera, &start.camera, now.camera);
        keep_fields(&mut left.export, &start.export, &now.export);
        left
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    /// Pixels of the screen.
    pub x: i32,
    pub y: i32,
    /// Logical pixels, when it is not maximised.
    pub width: f32,
    pub height: f32,
    pub maximised: bool,
}

/// `looks.json` has a list of these.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Named {
    /// 0 for one that comes with Glyph.
    pub id: u64,
    pub name: String,
    pub look: Look,
}

#[derive(Debug)]
pub enum Trouble {
    /// It made no sense and is kept under this name.
    Broken(PathBuf),
    /// It is there but could not be read or put aside: writing it would lose what is in it.
    Shut(io::Error),
}

/// The folder for the files. Photographs have one of their own, tests none.
pub fn folder() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    if cfg!(debug_assertions) {
        if let Some(folder) = std::env::var_os("GLYPH_FOLDER") {
            return Some(folder.into());
        }
        if std::env::var_os("GLYPH_SHOTS").is_some() {
            return None;
        }
    }
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Glyph"))
}

/// What the file says, if there is one. `Shut` with `WouldBlock` is only for now: another window holds the files.
pub fn load<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, Trouble> {
    let _lock = lock(path, PATIENCE).map_err(Trouble::Shut)?;
    read(path)
}

/// Makes of what the file has now what it is to have, and writes that, while no other window of Glyph reads or writes.
/// Gives what was written, and where a file that made no sense was put.
pub fn change<T: Serialize + DeserializeOwned>(
    path: &Path,
    change: impl FnOnce(Option<T>) -> T,
) -> io::Result<(T, Option<PathBuf>)> {
    change_within(PATIENCE, path, change)
}

fn change_within<T: Serialize + DeserializeOwned>(
    patience: Duration,
    path: &Path,
    change: impl FnOnce(Option<T>) -> T,
) -> io::Result<(T, Option<PathBuf>)> {
    let _lock = lock(path, patience)?;
    let (now, aside) = match read(path) {
        Ok(now) => (now, None),
        Err(Trouble::Broken(aside)) => (None, Some(aside)),
        Err(Trouble::Shut(e)) => return Err(e),
    };
    let new = change(now);
    write(path, &new)?;
    Ok((new, aside))
}

/// Held by one window at a time, until dropped, for the files beside `path`. `WouldBlock` if another one holds it for
/// longer than `patience`.
fn lock(path: &Path, patience: Duration) -> io::Result<File> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let file = File::options().write(true).create(true).truncate(false).open(path.with_file_name("lock"))?;
    let since = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(TryLockError::Error(e)) => return Err(e),
            Err(TryLockError::WouldBlock) if since.elapsed() >= patience => return Err(ErrorKind::WouldBlock.into()),
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
}

fn read<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, Trouble> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Trouble::Shut(e)),
    };
    serde_json::from_slice(&bytes).map(Some).map_err(|_| {
        let aside = |n: u32| beside(path, &if n == 0 { ".bak".into() } else { format!(".{n}.bak") });
        let free = (0..).map(aside).find(|aside| !aside.exists()).expect("numbers don't end");
        match std::fs::rename(path, &free) {
            Ok(()) => Trouble::Broken(free),
            Err(e) => Trouble::Shut(e),
        }
    })
}

/// The old file is replaced only once the new one is whole.
fn write<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let temporary = beside(path, &format!(".{}.part", std::process::id()));
    let mut file = File::create(&temporary)?;
    let written = file.write_all(&serde_json::to_vec_pretty(value)?).and_then(|()| file.sync_all());
    drop(file);
    written.and_then(|()| std::fs::rename(&temporary, path)).inspect_err(|_| {
        let _ = std::fs::remove_file(&temporary);
    })
}

fn beside(path: &Path, end: &str) -> PathBuf {
    let mut name = OsString::from(path);
    name.push(end);
    name.into()
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;

    use engine::look::{Font, Ink, Style};

    use super::*;

    #[test]
    fn what_is_saved_comes_back_and_nothing_is_lost() {
        let folder = std::env::temp_dir().join(format!("glyph-store-{}", std::process::id()));
        let path = folder.join("settings.json");
        assert_eq!(load::<Left>(&path).unwrap(), None, "no file yet");

        let mut left = Left { recent: vec!["C:\\été\\a b.png".into()], ..Left::default() };
        left.theme = Theme::Light;
        left.window = Some(Place { x: -5, y: 7, width: 900.5, height: 600.0, maximised: true });
        left.settings.look = Look {
            style: Style::Edges,
            font: Font::File("C:\\fonts\\ü.ttf".into()),
            ink: Ink::Nearest(vec![[1, 2, 3], [250, 0, 9]]),
            dithering: 0.35,
            gamma: 0.7,
            ..Look::default()
        };
        change(&path, |_| left.clone()).unwrap();
        assert_eq!(load(&path).unwrap(), Some(left));

        std::fs::write(&path, r#"{ "settings": { "look": { "contrast": 0.5 } }, "export": { "transparent": true } }"#)
            .unwrap();
        let older: Left = load(&path).unwrap().unwrap();
        assert_eq!(older.settings.look, Look { contrast: 0.5, ..Look::default() }, "missing fields have defaults");
        assert_eq!(older.export, Choices { transparent: true, ..Choices::default() });
        assert_eq!(older.theme, Theme::System, "from before there was one");
        let before_dithering = r#"{ "columns": 80, "style": "Edges", "font": { "Named": "VT323" }, "characters": " .#",
            "line_height": 0.8, "exposure": 0.0, "contrast": 0.0, "gamma": 1.0, "invert": true, "ink": { "One": [1, 2, 3] },
            "ground": [4, 5, 6] }"#;
        let look: Look = serde_json::from_str(before_dithering).unwrap();
        assert_eq!(
            (look.style, &look.ink, look.dithering, look.has_effects()),
            (Style::Edges, &Ink::One([1, 2, 3]), Look::default().dithering, false)
        );
        assert_eq!(
            serde_json::from_str::<Left>("{}").unwrap().export,
            Choices::default(),
            "from before there were any"
        );

        for (broken, kept) in [("{ \"settings\": ", "settings.json.bak"), ("[1]", "settings.json.1.bak")] {
            std::fs::write(&path, broken).unwrap();
            let Err(Trouble::Broken(aside)) = load::<Left>(&path) else { panic!("{broken} was read") };
            assert_eq!(aside, folder.join(kept));
            assert_eq!(std::fs::read_to_string(aside).unwrap(), broken);
            assert_eq!(load::<Left>(&path).unwrap(), None);
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn two_windows_lose_nothing_of_each_other() {
        let folder = std::env::temp_dir().join(format!("glyph-store-two-{}", std::process::id()));
        let path = folder.join("settings.json");
        let patient = Duration::from_secs(30);
        // Both windows started with this.
        let start = Left { font_files: vec!["bad.ttf".into()], ..Left::default() };
        change(&path, |_| start.clone()).unwrap();
        // One finds that its font can't be drawn with, the other opens a font.
        let window = |play_once, did: [Listed; 2]| {
            let mut left = Left { play_once, ..start.clone() };
            did.iter().for_each(|listed| left.list(listed));
            (left, did)
        };
        let first = window(false, [Listed::Recent("a.png".into()), Listed::NoFontFile("bad.ttf".into())]);
        let second = window(true, [Listed::Recent("b.png".into()), Listed::FontFile("good.ttf".into())]);

        let (came, come) = channel();
        let (release, held) = channel::<()>();
        std::thread::scope(|scope| {
            // Gone with this closure if an assert fails, which lets the held thread go.
            let release = release;
            let (path, came_too) = (&path, came.clone());
            scope.spawn(move || {
                change_within(patient, path, |now| {
                    came.send(()).unwrap();
                    let _ = held.recv();
                    first.0.merged(now, &first.1)
                })
                .unwrap();
            });
            come.recv().unwrap();
            scope.spawn(move || {
                change_within(patient, path, |now| {
                    came_too.send(()).unwrap();
                    second.0.merged(now, &second.1)
                })
                .unwrap();
            });
            // The first is held just before its change: the second may not get as far as its own meanwhile.
            assert!(come.recv_timeout(Duration::from_millis(100)).is_err(), "both are changing the file");
            release.send(()).unwrap();
        });

        let kept: Left = load(&path).unwrap().unwrap();
        assert_eq!(kept.recent, [PathBuf::from("b.png"), "a.png".into()]);
        assert_eq!(kept.font_files, [PathBuf::from("good.ttf")], "what one removed stays removed");
        assert!(kept.play_once, "of the rest the last one wins");

        // Another program or window that does not let go is not waited for long, and nothing is written.
        let other = lock(&path, patient).unwrap();
        let refused = change_within(Duration::ZERO, &path, |_: Option<Left>| Left::default()).unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::WouldBlock);
        drop(other);
        assert_eq!(load(&path).unwrap(), Some(kept));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
