//! The dialog that asks what to save, and the saving.

use super::*;
use crate::{
    Kind,
    export::{self, Chosen, Format, Size},
    worker::Export,
};

// What the worker was asked to export last, for the test.
#[cfg(test)]
thread_local! {
    pub static ORDERED: std::cell::Cell<Option<(Format, Size, bool)>> = const { std::cell::Cell::new(None) };
}

impl App {
    /// Opens the dialog, if there is something to save now.
    pub fn ask_export(&self) {
        self.with(|studio| {
            let busy = studio.get_exporting()
                || studio.get_saving()
                || studio.get_cropping()
                || studio.get_kind() == Kind::Camera;
            if studio.get_open() && !busy {
                // Or "This frame" would be another one by the time it is saved.
                if studio.get_kind() == Kind::Video && studio.get_playing() {
                    self.toggle_playing();
                }
                self.say_export(studio);
                studio.set_asking_export(true);
            }
        });
    }

    pub fn pick_format(&self, i: usize) {
        self.choose_export(|state, video| {
            let formats = if video { Format::VIDEO } else { Format::PICTURE };
            *(if video { &mut state.left.export.video } else { &mut state.left.export.picture }) = formats[i];
        });
    }

    pub fn pick_size(&self, i: usize) {
        self.choose_export(|state, video| {
            let export = &mut state.left.export;
            if let Some(size) = export.size(export.format(video)) {
                *size = Size::ALL[i];
            }
        });
    }

    pub fn set_transparent(&self, on: bool) {
        self.choose_export(|state, _| state.left.export.transparent = on);
    }

    fn choose_export(&self, choose: impl FnOnce(&mut State, bool)) {
        self.with(|studio| {
            choose(&mut self.state(), studio.get_kind() == Kind::Video);
            self.say_export(studio);
        });
        self.save_soon();
    }

    /// Shows what is chosen and what that gives.
    pub(super) fn say_export(&self, studio: &Studio) {
        let sound = self.has_sound();
        let state = self.state();
        let video = studio.get_kind() == Kind::Video;
        let mut export = state.left.export;
        let format = export.format(video);
        let formats = if video { Format::VIDEO } else { Format::PICTURE };
        studio.set_export_format(row(formats.iter().position(|other| *other == format)));
        studio.set_export_transparent(export.transparent);
        let size = export.size(format).copied();
        studio.set_export_size(row(size.and_then(|size| Size::ALL.iter().position(|other| *other == size))));
        let Some(shown) = state.grid else { return };
        studio.set_export_pixels(match size {
            Some(size) => {
                let picture = state.turn.size(state.size);
                let grid = export::grid(format, size, picture, shown.columns, shown.aspect);
                let (width, height) = export::pixels(format, grid);
                format!("{width} by {height} pixels").into()
            }
            None => studio.get_line(),
        });
        let effects = studio.get_effects();
        studio.set_export_note(
            match format {
                Format::Png => "",
                Format::Html if effects => {
                    "Opens in any browser, without the effects. Another computer may show another font."
                }
                Format::Text if effects => {
                    "Only the characters, no colours or effects. They line up in a font for code."
                }
                Format::Html => "Opens in any browser. Another computer may show another font.",
                Format::Text => "Only the characters, no colours. They line up in a font for code.",
                Format::Mp4 if sound => "Plays everywhere, with its sound.",
                Format::Mp4 => "Plays everywhere.",
                Format::Gif if size == Some(Size::Large) => {
                    "Without sound. At this size every second takes long and makes the file big."
                }
                Format::Gif => "Without sound. Long ones get slow and big.",
            }
            .into(),
        );
    }

    /// The folder and the name to propose, and what to save: taken now, as the settings may be read anew while the dialog
    /// for the file is open.
    pub fn export_name(&self) -> Option<(PathBuf, String, Chosen)> {
        let window = self.window.upgrade()?;
        let video = Studio::get(&window).get_kind() == Kind::Video;
        let state = self.state();
        let chosen = state.left.export.chosen(video);
        let end = chosen.format.end();
        let stem = state.file.file_stem()?.to_string_lossy().into_owned();
        Some(match state.file.parent().filter(|folder| !folder.as_os_str().is_empty()) {
            Some(folder) => (folder.into(), format!("{stem} glyph.{end}"), chosen),
            None => {
                let folder = state.left.folder.clone().unwrap_or_default();
                let name = save::free(&folder, &format!("{stem} glyph"), end);
                (folder, name, chosen)
            }
        })
    }

    pub fn export(&self, path: PathBuf, Chosen { format, size, transparent }: Chosen) {
        // Windows keeps a typed ending it knows, whatever the dialog was opened for.
        if !ends_in(&path, format) {
            let chosen = match format {
                Format::Png => "PNG",
                Format::Html => "a web page (.html)",
                Format::Text => "a text file (.txt)",
                Format::Mp4 => "MP4",
                Format::Gif => "GIF",
            };
            let text = format!("{}, but you chose {chosen}. Nothing was saved.", ending(&path));
            return kit(|kit| kit.error(&text));
        }
        self.with(|studio| {
            if matches!(format, Format::Mp4 | Format::Gif) {
                return self.save_video(path, size);
            }
            studio.set_exporting(true);
            #[cfg(test)]
            ORDERED.set(Some((format, size, transparent)));
            self.send(Command::Export(Export { path, format, size, transparent }));
        });
    }
}

/// Whether the name ends as a file of this format does, read as the engine reads it.
pub(super) fn ends_in(path: &Path, format: Format) -> bool {
    path.extension().is_some_and(|end| end.eq_ignore_ascii_case(format.end()))
}

/// How a message about a name with the wrong ending starts.
pub(super) fn ending(path: &Path) -> String {
    match path.extension() {
        Some(end) => format!("The name ends in .{}", end.to_string_lossy()),
        None => "The name has no ending".into(),
    }
}
