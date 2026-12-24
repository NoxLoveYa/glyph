# Glyph

A Windows app that shows pictures, videos and the webcam as characters, and saves what it shows. Rust, Slint 1.19, the
owner's kit `native-ui-kit` (its `docs/DESIGN.md` is the rule for the window), wgpu 30, and FFmpeg as a program of its own.

## Parts

| Path | Does |
|---|---|
| `engine/src/look.rs` | `Look`: every setting. Plain data |
| `engine/src/grid.rs` | `Grid`: columns, rows, whole pixels per cell, the cell's exact aspect |
| `engine/src/media.rs` | FFmpeg: a file to a `Frame`, a `Frame` to a file |
| `engine/src/font.rs` | The fonts there are, and `Atlas`: the characters of a `Look`'s font at one cell size |
| `engine/src/render.rs`, `engine/src/shaders/` | `Renderer`: a `Frame`, an `Atlas` and a `Look` to a texture |
| `app/` | The window. Only it knows Slint and the kit |
| `app/src/worker.rs` | The one thread that has the fonts and the `Renderer`: views, export, copy |
| `app/src/app.rs` | From the controls to a `View` for the worker, and back; zoom, fonts, messages |
| `app/src/shots.rs` | Debug builds: photographs the window from inside, by the script named in `GLYPH_SHOTS` |
| `app/ui/` | `studio.slint` the screen, `stage.slint` the drawing, `state.slint` what both sides share |

## Contract

```rust
// media
pub fn read_picture(path: &Path, most: u32) -> Result<Frame, Error>;   // longest side at most `most`, upright
pub fn write_png(path: &Path, frame: &Frame) -> Result<(), Error>;

// grid: rows come from the exact aspect, not from the rounded cell
pub struct Grid { pub columns: u32, pub rows: u32, pub cell_width: u32, pub cell_height: u32, pub aspect: f32 }
impl Grid { pub fn new(picture: (u32, u32), columns: u32, aspect: f32, width: u32) -> Self; }

// font
pub struct Fonts;                                       // bundled and installed
impl Fonts { pub fn load() -> Self; pub fn names(&self) -> Vec<String>; /* bundled first */
             pub fn aspect(&self, font: &Font, line_height: f32) -> Result<f32, Error>;   // height by width of a cell
             pub fn atlas(&self, look: &Look, cell: (u32, u32)) -> Result<Atlas, Error>; }
pub struct Atlas { pub cell: (u32, u32),
                   pub characters: Vec<char>,           // least ink first; a space is always there; at most 256
                   pub ink: Vec<f32>,                   // 0..=1 for each, 1 is the fullest of them
                   pub shape: Vec<[f32; 6]>,            // ink in 2 columns x 3 rows, row by row, 1 is the fullest region
                   pub pixels: Vec<u8> }                // coverage, one cell under the other: cell.0 x cell.1 * len

// render
impl Renderer { pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self;
                pub fn set_picture(&mut self, frame: &Frame);
                pub fn set_atlas(&mut self, atlas: &Atlas);
                pub fn draw(&mut self, look: &Look, grid: Grid) -> wgpu::Texture;       // Rgba8Unorm, sRGB values
                pub fn original(&self, look: &Look, size: (u32, u32)) -> wgpu::Texture;  // the picture, on the ground colour
                pub fn read(&self) -> Frame;            // the last drawing
                pub fn text(&self) -> String; }         // the last drawing as lines of characters
```

## Rules

- Preview and export are the same `draw` with another `Grid`. An export never waits for the window: Slint draws nothing
  while other windows cover it, and it drops redraws asked for during a draw.
- `text()` is the same whatever the cell's size in pixels: an atlas's characters, ink and shape are measured in a cell
  32 pixels wide, the shader takes directions from `Grid::aspect`, and only `paint` uses the whole pixels. The texture limit
  in pixels cuts the drawing, not the characters. Tiny cells are stretched a little by the rounding.
- The renderer uses no compute: the limits of the device Slint makes have none.
- Shape: where a cell is flat its ink alone decides, as in Shading; the more contrast in it, the more the place of the ink.
- Fit shows the whole picture with the largest whole-pixel cells. Until the slider is touched, the columns are the most
  (40 to 160) that keep cells of 4 pixels.
- Light is mixed in linear light: a cell's brightness is the mean of its linear pixels.
- Reading, atlases and saving run off the UI thread. An older result never replaces a newer one.
- Files other people made are untrusted: sizes are checked before memory is taken, a name is an argument, never a shell line.

## Steps

1. Pictures: open or drop, style live, save as PNG, copy as text.
2. Video and webcam: play, scrub, loop, save as MP4 with its sound or as GIF. Characters hold steady between frames.
3. Effects, more styles and colours, saved looks as cards.
4. Settings, FFmpeg in the package, licences.
