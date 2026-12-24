# Glyph

A Windows app that shows pictures, videos and the webcam as characters, and saves what it shows. Rust, Slint 1.19, the
owner's kit `native-ui-kit` (its `docs/DESIGN.md` is the rule for the window), wgpu 30, and FFmpeg as a program of its own.

## Parts

| Path | Does |
|---|---|
| `engine/src/look.rs` | `Look`: every setting. Plain data |
| `engine/src/grid.rs` | `Grid`: columns, rows, whole pixels per cell |
| `engine/src/media.rs` | FFmpeg: a file to a `Frame`, a `Frame` to a file |
| `engine/src/font.rs` | The fonts there are, and `Atlas`: the characters of one font at one cell size |
| `engine/src/render.rs`, `engine/src/shaders/` | `Renderer`: a `Frame`, an `Atlas` and a `Look` to a texture |
| `app/` | The window. Only it knows Slint and the kit |

## Contract

```rust
// media
pub fn read_picture(path: &Path, most: u32) -> Result<Frame, Error>;   // longest side at most `most`, upright
pub fn write_png(path: &Path, frame: &Frame) -> Result<(), Error>;

// font
pub struct Fonts;                                       // bundled and installed
impl Fonts { pub fn load() -> Self; pub fn names(&self) -> Vec<String>; /* bundled first */
             pub fn aspect(&self, font: &Font, line_height: f32) -> Result<f32, Error>;   // height by width of a cell
             pub fn atlas(&self, font: &Font, characters: &str, cell: (u32, u32)) -> Result<Atlas, Error>; }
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
                pub fn read(&self) -> Frame;            // the last drawing
                pub fn text(&self) -> String; }         // the last drawing as lines of characters
```

## Rules

- Preview and export are the same `draw` with another `Grid`. An export never waits for the window: Slint draws nothing
  while other windows cover it, and it drops redraws asked for during a draw.
- Light is mixed in linear light: a cell's brightness is the mean of its linear pixels.
- Reading, atlases and saving run off the UI thread. An older result never replaces a newer one.
- Files other people made are untrusted: sizes are checked before memory is taken, a name is an argument, never a shell line.

## Steps

1. Pictures: open or drop, style live, save as PNG, copy as text.
2. Video and webcam: play, scrub, loop, save as MP4 with its sound or as GIF. Characters hold steady between frames.
3. Effects, more styles and colours, saved looks as cards.
4. Settings, FFmpeg in the package, licences.
