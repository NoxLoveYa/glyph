//! The files Glyph remembers things in: JSON in `%APPDATA%\Glyph`.

use std::{
    ffi::OsString,
    fs::File,
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
};

use engine::look::Look;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{export::Choices, settings::Settings};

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
    /// The name of the camera used last.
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

/// What the file says, if there is one.
pub fn load<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, Trouble> {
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
pub fn save<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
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
        save(&path, &left).unwrap();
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
}
