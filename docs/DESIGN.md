# Glyph

A Windows app that shows pictures, videos and the webcam as characters, and saves what it shows. Rust, Slint 1.19, the
owner's kit `native-ui-kit` (its `docs/DESIGN.md` is the rule for the window), wgpu 30, and FFmpeg as a program of its own.

## Parts

| Path | Does |
|---|---|
| `engine/src/look.rs` | `Look`: every setting. Plain data |
| `engine/src/palettes.rs` | Named lists of colours to choose from |
| `engine/src/grid.rs` | `Grid`: columns, rows, whole pixels per cell, the cell's exact aspect |
| `engine/src/media.rs`, `engine/src/media/` | FFmpeg: pictures, videos and webcams to `Frame`s, `Frame`s to PNG, MP4 and GIF |
| `engine/src/font.rs` | The fonts there are, and `Atlas`: the characters of a `Look`'s font at one cell size, or the dots and blocks Glyph draws itself |
| `engine/src/render.rs`, `engine/src/render/`, `engine/src/shaders/` | `Renderer`: a `Frame`, an `Atlas` and a `Look` to a texture, a PNG's pixels, text or HTML |
| `app/` | The window. Only it knows Slint and the kit |
| `app/src/worker.rs` | The one thread that has the fonts and the `Renderer`: views, the cards of the looks, export, copy |
| `app/src/app.rs` | From the controls to a `View` for the worker, and back; zoom, looks, fonts, recent files, full screen, messages |
| `app/src/app/export.rs`, `app/src/export.rs` | The dialog that asks what to save; the formats, their sizes and the choices that are remembered |
| `app/src/app/crop.rs`, `app/src/crop.rs` | The frame that says what is kept; its edges and how they move |
| `app/src/app/video.rs` | The same for what moves: the timeline, the camera, saving and recording, closing meanwhile |
| `app/src/play.rs` | `Player`: the thread that reads a video by a clock, or a camera, and keeps the newest frame in a `Slot` |
| `app/src/save.rs` | A `Job`: a video saved or a camera recorded, with threads and a renderer of its own |
| `app/src/settings.rs` | `Settings` (a `Look`, and how the picture is cropped and turned) and `History`: undo and redo |
| `app/src/store.rs` | `settings.json` and `looks.json` in `%APPDATA%\Glyph` |
| `app/src/licences.rs` | `THIRD-PARTY.md`, built in, as lines for the settings |
| `app/build.rs`, `app/assets/` | The icon and the version information of the exe; `icon.py` draws `icon.ico` and `icon.png` |
| `app/src/looks.rs` | The looks that come with Glyph, and "Surprise me" |
| `app/src/shots.rs` | Debug builds: photographs the window from inside, by the script named in `GLYPH_SHOTS` |
| `app/ui/` | `start.slint` and `studio.slint` the screens, `stage.slint` the drawing, `compare.slint` and `crop.slint` what lies over it, `player.slint` the row under it for what moves, `looks.slint`, `fonts.slint` and `adjust.slint` the tabs at its right, `settings.slint` the settings and the licences, `state.slint` what both sides share |
| `docs/images/` | The pictures of the README, made with Glyph from public domain sources |
| `installer/` | The setup: the installer window of `native-ui-kit` around Inno Setup. `app.iss` holds what is Glyph's own. `test.ps1` installs and removes a copy of it for real |
| `ci/ffmpeg/`, `.github/workflows/ffmpeg.yml` | The `ffmpeg.exe` that ships: built from pinned sources, static, GPL-3.0 |
| `scripts/release.ps1`, `scripts/third-party.ps1` | The files of a release; `THIRD-PARTY.md` from `about.md`, `about.toml` and the crates' licence files |
| `scripts/crate-licences/` | By crate and version, the licence text of a crate whose package carries none, with where it is from |

## Contract

```rust
// media
pub struct Cancellers;                                  // Clone + Default: every FFmpeg of one piece of work
impl Cancellers { pub fn cancel(&self);                 // ends them all, and none is started after
                  pub fn cancelled(&self) -> bool;
                  pub fn add(&self, canceller: Canceller); }

pub fn read_picture(path: &Path, most: u32) -> Result<Frame, Error>;   // longest side at most `most`, upright
pub fn write_png(path: &Path, frame: &Frame) -> Result<(), Error>;
pub fn write_whole(path: &Path, bytes: &[u8]) -> io::Result<()>;        // beside, then renamed over what is there

pub enum Program { Beside, Installed }                  // the FFmpeg next to the exe, or one on the PATH
pub fn program() -> Option<(Program, Option<String>)>;  // and its version; starts it and waits 5 s at most, so
                                                        // not on the UI thread. All it started ends with the question

pub fn probe(path: &Path) -> Result<Media, Error>;       // by content; a file with one frame is a Picture
                                                        // `probe_with`, `read_picture_with`: with a `&Cancellers`
pub enum Media { Picture, Video(Clip) }                 // animated GIF, PNG and WebP are videos
pub struct Clip { pub width: u32, pub height: u32,      // upright, in square pixels
                  pub rate: (u32, u32),                 // frames per second as a fraction, 1..=60
                  pub duration: Option<f64>, pub sound: bool, /* private: path, how to seek */ }

pub struct Video;                                       // drop ends FFmpeg
impl Video { pub fn open(clip: &Clip, from_seconds: f64, most: u32) -> Result<Self, Error>;
             pub fn camera(camera: &Camera, most: u32, cancel: &Cancellers) -> Result<Self, Error>;
             pub fn read(&mut self, frame: &mut Frame) -> Result<Option<f64>, Error>;   // seconds; reuses the memory
             pub fn first(&mut self, frame: &mut Frame) -> Result<f64, Error>;  // of a source just opened: none is an error
             pub fn canceller(&self) -> Canceller; }
impl Canceller { pub fn cancel(&self);                  // Clone + Send; a waiting `read` gives None
                 pub fn cancelled(&self) -> bool; }
pub struct Camera { pub name: String, /* private: id */ }
impl Camera { pub fn id(&self) -> &str; }               // two of a name differ in it
pub fn cameras(cancel: &Cancellers) -> Result<Vec<Camera>, Error>;      // none is an empty list

pub struct Movie;                                       // nothing at `path` until `finish`; drop gives up
impl Movie { pub fn create(path: &Path, size: (u32, u32), rate: (u32, u32),
                           sound: Option<(File, f64)>) -> Result<Self, Error>;          // `.gif`: GIF, else MP4
             pub fn record(path: &Path, size: (u32, u32), rate: (u32, u32)) -> Result<Self, Error>;  // of a camera
             pub fn write(&mut self, frame: &Frame) -> Result<(), Error>;
             pub fn finish(self) -> Result<Saved, Error>;
             pub fn canceller(&self) -> Canceller; }
pub enum Saved { Whole,
                 Silent,                                // saved, the sound asked for couldn't be added
                 Elsewhere(PathBuf),                    // a recording that couldn't be put at its path
                 Cut(PathBuf),                          // a recording that ends where writing failed
                 Cancelled }

// look
pub struct Look { /* ... */ pub dithering: f32,         // 0..=1, 0.8 unless set
                  pub ink: Ink,
                  pub glow: f32, pub scanlines: f32, pub grain: f32, pub shift: f32 }    // effects, 0..=1, 0 unless set
impl Look { pub fn has_effects(&self) -> bool; pub fn without_effects(&self) -> Self; }
pub enum Style { Shading, Shape, Edges, Dots, Blocks }
impl Style { pub fn uses_font(self) -> bool; }          // whether font, line_height and characters change anything
pub enum Ink { Picture, One([u8; 3]),
               Scale(Vec<[u8; 3]>),                     // dark to light, by brightness, mixed between two
               Nearest(Vec<[u8; 3]>) }                  // only these, dithered between two
pub const MOST_COLOURS: usize = 16;                     // more are left out; none at all is `Picture`

// palettes: a look keeps the colours, not the name
pub const PALETTES: [Palette; 10];
pub struct Palette { pub name: &'static str, pub colours: &'static [[u8; 3]],
                     pub mixed: bool,                   // for `Scale`, else for `Nearest`
                     pub ground: [u8; 3],               // that goes with them
                     pub light: bool }                  // the ground is light: wants `Look::invert`
impl Palette { pub fn ink(&self) -> Ink; }

// grid: rows come from the exact aspect, not from the rounded cell
pub struct Grid { pub columns: u32, pub rows: u32, pub cell_width: u32, pub cell_height: u32, pub aspect: f32 }
impl Grid { pub fn new(picture: (u32, u32), columns: u32, aspect: f32, width: u32) -> Self;
            pub fn columns_for(picture: (u32, u32), columns: u32, aspect: f32) -> u32; }   // those `new` takes

// font
pub struct Fonts;                                       // bundled and installed
impl Fonts { pub fn load() -> Self; pub fn names(&self) -> Vec<String>; /* bundled first */
             pub fn aspect(&self, look: &Look) -> Result<f32, Error>;   // height by width of a cell; 2 without a font
             pub fn atlas(&self, look: &Look, cell: (u32, u32)) -> Result<Atlas, Error>; }
pub struct Atlas { pub cell: (u32, u32),
                   pub characters: Vec<char>,           // least ink first; a space is always there; at most 256.
                                                        // Dots and blocks: by their bits, the empty one first
                   pub ink: Vec<f32>,                   // 0..=1 for each, 1 is the fullest of them
                   pub shape: Vec<[f32; 6]>,            // ink in 2 columns x 3 rows, row by row, 1 is the fullest region
                   pub pixels: Vec<u8> }                // coverage, one cell under the other: cell.0 x cell.1 * len

// render
impl Renderer { pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self;
                pub fn set_picture(&mut self, frame: &Frame);
                pub fn set_atlas(&mut self, atlas: &Atlas);
                pub fn draw(&mut self, look: &Look, grid: Grid) -> wgpu::Texture;       // Rgba8Unorm, sRGB values
                pub fn draw_next(&mut self, look: &Look, grid: Grid) -> wgpu::Texture;  // the next frame of a video
                pub fn shown(&self, size: (u32, u32)) -> wgpu::Texture;     // the last drawing, smaller, for a look with effects
                pub fn original(&self, look: &Look, size: (u32, u32)) -> wgpu::Texture;  // the picture, on the ground colour
                pub fn read(&self) -> Frame;            // the last drawing, with its effects; the next three are without
                pub fn read_transparent(&self) -> Frame;                 // only the characters opaque, straight alpha
                pub fn text(&self) -> String;                            // the last drawing as lines of characters
                pub fn html(&self, look: &Look, grid: Grid) -> String; } // as a page of its own, look and grid as drawn
```

## Rules

- Preview and export are the same `draw` with another `Grid`. An export never waits for the window: Slint draws nothing
  while other windows cover it, and it drops redraws asked for during a draw.
- Video is drawn with `draw_next`: a cell keeps its character until another is nearer by 0.02 of the ink range (measured:
  at least 99 % fewer changes on a noisy still scene, ink off by at most 0.005 more in a moving one), and a line of Edges
  stays on two votes where it takes three to appear. Colour always follows the frame. `draw`, another grid, atlas or look
  starts afresh.
- Programs mix alpha in sRGB and the drawing mixes light, which differs visibly: the alpha of `read_transparent` is not
  the coverage but what gives the drawing's pixel over the ground, so soft edges over another ground keep a tint of this
  one (most with coloured ink on a light ground).
- `text()` is the same whatever the cell's size in pixels: an atlas's characters, ink and shape are measured in a cell
  32 pixels wide, the shader takes directions from `Grid::aspect`, and only `paint` uses the whole pixels. The texture limit
  in pixels cuts the drawing, not the characters. Tiny cells are stretched a little by the rounding.
- The renderer uses no compute: the limits of the device Slint makes have none.
- Shape: where a cell is flat its ink alone decides, as in Shading; the more contrast in it, the more the place of the ink.
- Dithering is ordered: each cell (each dot, of Dots) has its own threshold from a 64 x 64 table of blue noise that never
  moves, so video holds still. In a flat part a cell asks for ink up to half the way to the next characters away, at least
  0.035: so few characters mix evenly, and of many those of like ink mix instead of making a band each. None of it at
  edges, nor where the picture is as good as black or white. At 0 each cell has the nearest.
- Dots and blocks are atlases like any other (`font/drawn.rs`), drawn by Glyph because most fonts lack them or leave gaps:
  the place in the atlas is the bits that are lit. Blocks have ░▒▓ after the sixteen quarters, as even greys mixed in sRGB.
  Their pattern has one sample for a dot or a quarter, made clearer against what is around it (`detail`); each dot has its
  own hold for `draw_next`. In a dark plain area a dot takes more light, or the grain of a photo throws lone specks into it.
- With the colours of the picture a dot has its colour, and a block the one that looks like the picture's over the ground.
  A colour of `Nearest` is one of the two whose mix comes nearest in Oklab, where a coarse mix counts against them; it
  holds in `draw_next` as characters do.
- Effects are laid over the finished drawing by one pass (`finish`) that takes the place of `paint`; with all four at 0
  `paint` runs as if there were none. They never change which characters are chosen, and moving one lets go of no character
  that `draw_next` holds. Text, web page and transparent PNG are saved without them, and the dialog says so.
- Effects are sized by the cell or the picture, never by pixels, so an export looks like the preview. A cell has a whole
  number of scanlines, or they would beat with the rows; they fade out below 4 pixels for a line and are gone at 2.4. What is
  shown smaller than it is drawn has its effects made at the shown size (`shown`), or shrinking would give stripes.
- Glow is light added in linear light, blurred at a reduced size, near and wide; bright cells shed far more than dark ones. On
  a light ground there is hardly any. The last step of `finish` is a little noise against bands.
- Grain has another pattern for each `set_picture`: it moves in a video, and a still picture or a paused video holds still.
- The page of `html` has dots and blocks in Cascadia Mono (in Windows 11), each a little over the next: at any zoom soft
  edges would leave lines between them. In a font without them their widths differ, and lines go ragged.
- The controls hold all of a look but its font, which is in `State::font`. Colours that are in no palette are shown as
  "Its own colours".
- A palette brings its ground and whether light and dark are swapped. Those from before it come back with another ink
  (`State::other_ground`).
- Fit shows the whole picture with the largest whole-pixel cells; if they leave more than a tenth of the stage empty, with
  cells a pixel larger, shown smaller. `Look::columns` 0 means that Glyph chooses: 40 to 200, in cells of at least 4 pixels.
  Full screen keeps the columns. A reset of Detail asks for a number again, and `columns` is 0 again for undo.
- A grid can be drawn as it is, on any graphics card and in a video: at most 1365 rows (the samples of all cells lie in
  one texture of 8192) and no taller than 3840 with cells a pixel wide. A very narrow picture gets fewer columns than
  asked for (`Grid::columns_for`), whatever the size of a cell; Detail shows how many and says why. The look keeps what
  was chosen.
- A look is everything but the picture. How the picture is cropped and turned (`Turn`) belongs to the picture: it can be
  undone, but no look has it, and another file forgets it. The crop is kept as parts of the untouched file and cut before
  the turning, so everything after `turned` and `Turn::size` only knows the cropped picture.
- While it is cropped the worker shows the whole original, so nothing may copy, save or record then; a running recording
  allows no cropping.
- Closing waits for a still that is being written (`Studio.exporting`), and the window stays if it could not be. Whatever
  is asked to export is answered with `Event::Exported`, or the window would stay busy.
- An export has the characters of the preview whatever its size: `export::grid` only changes the cell. The dialog shows
  `export::pixels` of the same grid. Medium is the width of the source, or 8 pixels for a character if that is more.
- To compare, the worker draws the original of the same frame as a second texture; moving the line draws nothing anew.
- wgpu ends the app if other threads hand in work while a window's surface gets another size (Slint configures it):
  `render::SUBMITTING` is held from a resize to the next draw, for 50 ms at most. Work for the GPU outside `Renderer` must
  hold it for reading.
- An undo step ends where a control is let go. Every change of a setting ends in `App::settled`.
- The cards of the looks are drawn by the worker one at a time, after a drawing or while nothing waits. Of a video they show
  the frame it was opened or paused at.
- A clock says which frame of a video is due. One that comes too late is skipped; from the reading to the window there is
  room for one frame at each step (`Slot`, `Showing`) and a newer one takes its place, so nothing queues. The worker draws
  after each frame: frames that come quicker than it draws must not keep it from drawing.
- While the timeline is held, a seek on its way may land, so that there is always something to see; one that is let go ends
  it. The end of the marked part is the first second no longer in it.
- A video is read at 4 pixels for each column of the cropped part, at least 1280 on its longest side (`play::most`), and
  saved from the same size: the same pixels give the same characters. Its grid comes from its own size.
- All renderers share the one device Slint gives; several made side by side can hang while the drivers load. That goes for
  tests too.
- A camera is only switched on by a click, and off when anything else opens. What is still being opened has a
  `Cancellers`, cancelled when something else is opened and on close, also a close that has to wait: after that no camera
  is switched on for it. A camera that sends nothing for 15 s is given up on.
- A camera is chosen and remembered by its id; two of one name are shown as "name" and "name (2)".
- A recording is never lost: whatever ends it, it is saved, and it can't be cancelled. It keeps the size, crop and turn of
  the view there was when Record was pressed, and undo and redo don't go to a step with others; the look may change until
  it is stopped, and only changes how it is drawn. A look that can't be drawn is passed over.
- A recording is written so that what is on the disk can be read when cut off (MP4 in fragments of a second; a GIF's
  frames in Matroska), and made into the usual file at the end. If that fails or the path can't be written, what there is
  stays: at the path, beside it under a free name, or in the videos folder.
- What FFmpeg made takes the place of what it was made from, or of an old file, only if a picture is found in it: an
  exit code of 0 is no proof. Without one a recording stays as it was written, a movie whose sound was being added is
  saved silent, and an export fails.
- What a recording was written to is removed only if it proves to hold no picture: it is empty, or FFmpeg reads it
  without a complaint and finds none. One that can't be looked into (no FFmpeg, a file it can't read) is kept as it is,
  under a free name in those places, over no file, and said.
- `GLYPH_CAMERA` gives debug builds video files for cameras, with a `;` between them. Tests never open a real one.
- What the user made is never lost: files are written beside and renamed, exports too; one that can't be parsed is renamed
  to `.bak` (then `.1.bak`) and said; one that can't be opened is not written. A new field needs a default
  (`#[serde(default)]`).
- Several windows share the files. Reading, changing, writing and putting aside happen under one lock (`lock` beside them,
  `store::change`), waited for 300 ms at most; then nothing is written, and it is said. A change to `looks.json` starts
  from what the file has. Of `settings.json` the recent files and the font files do too, with what this window did to them
  since it last wrote (`store::Listed`), so nothing removed comes back; of all else the last window wins.
- A file another window holds at the start is not one that can't be opened. Such settings are read at the first save that
  gets them: the window takes and shows all it still has as a default, and writes only then (`Left::late`). Undo then starts anew.
  The window takes the stored place only if it is still where it opened, and is never moved while it closes (also while a
  confirmed close waits for what is being saved), is minimised or fills the screen; once none of these, it gets the place at
  the next save. With no stored place, a window that is maximised keeps as its normal one that where it opened. Looks that
  were read at the start are not read again.
- The user can take any time over a dialog, and the settings and the cards can change meanwhile: what was confirmed is taken
  before the dialog for a file opens (`export::Chosen`), and a look is remembered by its id, not by its card.
- The engine writes a GIF or an MP4 by the name's ending, and the save dialog keeps a typed ending that Windows knows. So a
  name that does not end as the chosen format does saves nothing, and Glyph says so; a recording takes `.mp4` or `.gif`.
  Glyph adds no ending itself: Windows has not asked about a file of that name.
- Tests and photographs set `GLYPH_FOLDER`; they never touch the real folder.
- The settings hold the theme and what Glyph is, nothing else. The theme is set before the first frame. Slint's
  Royalty-free licence 2.0 asks for its mark (`AboutSlint`, there) or for its badge on a public page (in the README);
  Glyph has both.
- A held key shows the original until it is let go, or a dialog, a menu or another window takes the keys.
- The licences have thousands of lines: they are broken into lines when first opened, and only those in view exist.
- The window gets its icon by hand (`show_icon`), in the exact sizes of the title and the taskbar.
- Light is mixed in linear light: a cell's brightness is the mean of its linear pixels.
- Reading, atlases and saving run off the UI thread. An older result never replaces a newer one. A drawing, or the failure
  of one, names its source and the number of its view: what is from before another file, a turn or the crop frame is
  dropped, and so is a failure of a font that is no longer chosen. Drawings on the way during a drag are shown.
- Files other people made are untrusted: sizes are checked before memory is taken, a name is an argument, never a shell line.
  FFmpeg gets them as an open file with `-protocol_whitelist fd`; only Glyph's own temporary files go by name, as `file:`.
- `Video::open` starts with the frame on show at `from_seconds`, or with the first one where the pictures start later. The
  time of the first frame read is what `Movie::create` wants for the sound. A marked part whose first picture comes at or
  after its end has no pictures.
- Sound is copied only from the start of a file; from a mark it is encoded again, as a copy keeps sound from before it.
  The file it comes from is held open from the start, and written over meanwhile the video is saved without sound.
- `probe`, `cameras`, `open`, `read`, `write` and `finish` wait for FFmpeg; `finish` of a long GIF takes a while.
- A cancelled `Movie` is no error: `write` drops the frame (ask `cancelled` whether to go on), `finish` says
  `Saved::Cancelled` and the file at the path stays as it was.
- A camera's frames come when they come, timed from the start; a `Movie` has a constant rate.
- "Delete my data" deletes only the files named in `installer/app.iss` and what is left beside them, never a folder's
  content: somebody may have saved a picture there. A new file in `%APPDATA%\Glyph` goes on that list.
- The setup replaces or removes a shortcut, on the desktop or in the Start menu, only if it leads to the installed
  `glyph.exe`. Where another one has the name, it stays and Glyph gets none there.
- A folder of the app below `{app}` that has become a junction or a link is unlinked before an update or an uninstall
  touches a file: the link goes, what it leads to stays, and where it can't be removed the setup stops. It goes on only
  where such a folder is surely absent or surely a plain folder: a look Windows refuses, or a file there, stops it too.
  A data folder that can't be looked at stays, like one that is a link. `build.ps1` takes these folders from the stage.
  `{app}` itself, or a folder above it, may be a link as far as this check goes; but Inno Setup's RedirectionGuard, which
  stays on, follows no junction made without administrator rights (Windows 10 22H2 and later): there the setup stops.

## Steps

1. Pictures: open or drop, style live, save as PNG, copy as text.
2. Video and webcam: play, scrub, loop, save as MP4 with its sound or as GIF. Characters hold steady between frames.
3. Effects, more styles and colours, saved looks as cards.
4. Settings, FFmpeg in the package, licences, the setup and the zip: 0.1.0.

## FFmpeg

- `ci/ffmpeg/versions.env` pins every source and tool; the workflow `ffmpeg` builds them and gives `ffmpeg.exe`, its
  sources as one archive, `BUILD-INFO.txt` and the licence texts. All of FFmpeg's own decoders, demuxers, parsers and
  filters are in it, with x264, dav1d and zlib, dshow and Media Foundation; no network, nothing from the build machine.
- The workflow runs `build.sh --download`: the sources are fetched and checked, never taken from a folder. Without it,
  in the unpacked sources archive, `build.sh` builds the sources that lie there.
- It is a program of its own beside `glyph.exe` and is never linked, so Glyph stays MIT or Apache 2.0. Whoever gets the
  exe must be able to get its sources: the archive is published with every release.
- To test it: put it beside the test program as `target\debug\deps\ffmpeg.exe`, set `GLYPH_TEST_MAKER` to the full path
  of a full FFmpeg, which makes the files it can't write, and run `cargo test -p engine media::`. Remove the copy after.

## Making a release

1. The version is in `Cargo.toml` (`[workspace.package]`) and `installer/app.iss`; say in `CHANGELOG.md` what changed.
2. After a change to the dependencies run `scripts\third-party.ps1` and commit `THIRD-PARTY.md`. It fails on a crate
   without a licence text for its version: keep the one of its source repository in `scripts\crate-licences`, as said at
   the top of the script.
3. In a checkout without changes, with `gh` logged in: `scripts\release.ps1`. It takes FFmpeg from the newest run of the
   workflow `ffmpeg` that built it with the same `ci/ffmpeg` and workflow (`-Run <id>` names one;
   `gh workflow run ffmpeg --ref main` starts one, and a run keeps its files for 90 days). It leaves the setup, the zip,
   the FFmpeg sources and `SHA256SUMS` in `target\dist\<version>`, and fails if a program holds a path of the PC that
   built it.
4. Publish them by hand as the release `v<version>`. The script publishes nothing.
