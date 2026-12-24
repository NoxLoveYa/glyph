# Glyph

Shows pictures, videos and your webcam as characters, and saves what you see. For Windows.

![A video shown as characters in Glyph](docs/images/glyph.gif)

![The window with a picture open and its controls](docs/images/studio.png)

## Download

From the [releases page](https://github.com/NoxLoveYa/glyph/releases), one of:

- `glyph-<version>-windows-x64-setup.exe` installs Glyph for you alone, without administrator rights.
- `glyph-<version>-windows-x64.zip` needs no installation: unzip it and run `glyph.exe`.

Glyph is not signed, so Windows may say "Windows protected your PC" when you start the download. Choose **More info**,
then **Run anyway**. To check that your download is the one that was published, compare
`Get-FileHash <file>` in PowerShell with `SHA256SUMS`.

You need Windows 10 (version 1809 or later) or 11, 64-bit, and a graphics card with DirectX 12 or Vulkan. FFmpeg comes with Glyph.

## What it does

Open a file, drop it on the window, paste it, or start the webcam. Choose a look, change it as you like, and save.

![Some of the looks that come with Glyph](docs/images/looks.png)

**Opens:** PNG, JPEG, WebP, BMP, GIF, TIFF and AVIF pictures; MP4, MOV, MKV, WebM, AVI, WMV, MPEG and other videos;
animated GIF, PNG and WebP.

**Saves:**

- from a picture: PNG (also with a transparent background), a web page, or a text file;
- from a video: MP4, which keeps the video's sound, GIF, or the frame you see as PNG;
- from the webcam: MP4 or GIF, or a picture taken with it.

The characters can also be copied as text or as a picture.

**Styles:** Shape, Shading, Edges, Dots (braille) and Blocks.

**Colours:** those of the picture, one colour, or a palette: Sunset, Ice, Heat, Forest, Neon, Green handheld, Home
computer in 8 or 16 colours, and more. You choose the background too.

**Fonts:** five come with Glyph. You can also use an installed font or open a font file.

**Effects:** glow, scanlines, film grain and colour shift.

A look holds all of these. Glyph comes with a set of them, keeps the ones you save, and can make one up.

## Keys

`F1` shows them in the app.

| Key | Does |
|---|---|
| `Ctrl+O` | Open a file |
| `Ctrl+V` | Paste a picture or a file |
| `Ctrl+S` | Export |
| `Ctrl+C`, `Ctrl+Shift+C` | Copy as text, as a picture |
| `Ctrl+Z`, `Ctrl+Y` | Undo, redo |
| `Space` | Picture: show the original while held. Video: play or pause |
| `B` | Video: show the original while held |
| `Left`, `Right` | Video: one frame back or on; with `Shift` a second |
| `I`, `O` | Video: the part to save starts or ends here |
| `D` | Compare with the original |
| `C` | Crop; `Enter` applies it |
| `F11` | Full screen; `Esc` leaves it |
| `Ctrl+,` | Settings: theme and licences |

The mouse wheel over the drawing brings it closer. A double click sets a slider back.

## Your files

Glyph keeps your settings and saved looks in `%APPDATA%\Glyph`, also when run from the zip. Removing the installed app
keeps that folder unless you tick the box to delete it.

Glyph does its work on your PC: your pictures, videos and camera are not uploaded anywhere, and no usage data is
sent. Links in Glyph open in your browser. The FFmpeg that comes with it is built without any network code.

## Known limits

- Videos play in the window without sound. A saved MP4 keeps the video's sound; if that can't be added, Glyph saves it
  without and says so.
- Webcam recordings have no sound.
- A GIF has no sound and at most 25 frames a second.
- A video is shown and saved at 60 frames a second at most.
- Pictures larger than 100 megapixels are not opened.
- HEIC photos, as an iPhone takes them, don't open.
- An animated AVIF opens as a still picture.
- A text file or web page keeps the characters, not the effects.
- There is no automatic update.

## Building from source

With a recent stable [Rust](https://rustup.rs) and `ffmpeg.exe` on your `PATH`:

```
cargo run --release -p glyph
```

`cargo test` needs a full FFmpeg build (for example `winget install Gyan.FFmpeg`). How a release is made is in
[docs/DESIGN.md](docs/DESIGN.md).

## Licence

Glyph is licensed under [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), at your choice. What you give to the project
is licensed the same way.

The `ffmpeg.exe` that comes with it is a separate program under the GNU GPL version 3. Its exact sources are on the
releases page. Everything else Glyph is made of is listed in [THIRD-PARTY.md](THIRD-PARTY.md).

[![Made with Slint](https://raw.githubusercontent.com/slint-ui/slint/v1.19.1/logo/MadeWithSlint-logo-whitebg.png)](https://slint.dev)
