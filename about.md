# Third-party software in Glyph

Glyph is built on the work of others. Glyph itself is MIT or Apache 2.0, at your choice.

## FFmpeg

Glyph reads and writes files with FFmpeg, which comes beside it as a program of its own, `ffmpeg.exe`. It is under the
GNU GPL version 3 and contains:

- FFmpeg @FFMPEG@, GNU GPL version 3 (as built here), https://ffmpeg.org
- x264, GNU GPL version 2 or later, https://www.videolan.org/developers/x264.html
- dav1d, BSD 2-Clause, https://code.videolan.org/videolan/dav1d
- zlib, zlib licence, https://zlib.net
- The C runtime of mingw-w64, https://www.mingw-w64.org

Their licence texts are in the folder `ffmpeg-licences` beside the program. The exact sources of `ffmpeg.exe` are in
`ffmpeg-sources-@FFMPEG@.tar.xz`, on the page where Glyph is downloaded.

## Slint

The window is made with Slint (https://slint.dev), under the Slint Royalty-free Desktop, Mobile, and Web Applications
License 2.0. Its text is below, with the Slint libraries.

## Fonts

All are under the SIL Open Font License 1.1. Their texts are below.

- IBM Plex Mono
- JetBrains Mono
- Press Start 2P
- Space Mono
- VT323
- Hanken Grotesk, the font of the window

## Other parts

- The window's widgets and the setup are native-ui-kit by NoxLoveYa, MIT or Apache 2.0,
  https://github.com/NoxLoveYa/native-ui-kit. Its MIT notice is below.
- The setup is made with Inno Setup by Jordan Russell and Martijn Laan, https://jrsoftware.org/isinfo.php
- The Rust standard library, MIT or Apache 2.0, https://www.rust-lang.org

## Rust libraries

The libraries that are in `glyph.exe` and in the setup, grouped by their licence texts, as their packages or, where
those carry none, their source repositories have them. Where a library offers several licences, the one in the heading
is taken. The source of each version is at https://crates.io/crates/NAME/VERSION.
