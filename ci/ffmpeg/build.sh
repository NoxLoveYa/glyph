#!/usr/bin/env bash
# Cross-compiles the ffmpeg.exe that Glyph ships (Windows x64, static, GPL-3.0) from the pinned sources in
# versions.env, and packs exactly those sources with the licence texts of everything linked in.
#
#   bash ci/ffmpeg/build.sh --download     on Ubuntu 24.04 with the packages of APT_PACKAGES
#   bash build-scripts/build.sh            in the unpacked sources archive: builds the sources beside it
#
# Writes to $OUT (default ./ffmpeg-out, empty or not there yet): ffmpeg.exe, ffmpeg-sources-<version>.tar.xz,
# BUILD-INFO.txt, licenses/.
# $WORK (default /tmp/glyph-ffmpeg) is scratch space, and its path ends up in the configure line that ffmpeg.exe
# prints: leave it, and the same inputs give the same exe on any machine.
set -euo pipefail

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
# shellcheck source=versions.env
. "$HERE/versions.env"

WORK=${WORK:-/tmp/glyph-ffmpeg}
OUT=${OUT:-$PWD/ffmpeg-out}
JOBS=${JOBS:-$(nproc)}
TRIPLE=x86_64-w64-mingw32
DL=$WORK/dl STAGE=$WORK/stage BUILD=$WORK/build PREFIX=$WORK/prefix
export SOURCE_DATE_EPOCH TZ=UTC LC_ALL=C

die() { echo "error: $*" >&2; exit 1; }
step() { echo; echo "=== $*"; }

case "$*" in '' | --download) ;; *) die "usage: build.sh [--download]" ;; esac

# Nothing in OUT is removed: it could be anything of anyone's.
[ ! -e "$OUT" ] || [ -z "$(ls -A "$OUT")" ] || die "$OUT is not empty"
# The path of $WORK is fixed (above), so a second build would write over the first.
mkdir -p "$WORK"
exec 9> "$WORK/lock"
flock -n 9 || die "another build is running in $WORK"

rm -rf "$STAGE" "$BUILD" "$PREFIX"
mkdir -p "$DL" "$STAGE" "$BUILD" "$PREFIX/lib/pkgconfig" "$OUT/licenses"
OUT=$(cd "$OUT" && pwd)

# The sources stay in $STAGE as they were downloaded; everything is built in copies of them.
fetch_tar() { # <folder in the archive> <url> <sha256>
    local file="$DL/$(basename "$2")"
    [ -f "$file" ] || curl -fsSL --retry 5 --retry-all-errors -o "$file" "$2"
    echo "$3  $file" | sha256sum -c - || die "wrong SHA-256 for $2"
    tar -xf "$file" -C "$STAGE"
    [ -d "$STAGE/$1" ] || die "$file does not contain $1/"
}

fetch_git() { # <folder name> <url> <commit>
    local tmp="$WORK/git"
    rm -rf "$tmp"
    git init -q "$tmp"
    git -C "$tmp" fetch -q --depth 1 "$2" "$3"
    [ "$(git -C "$tmp" rev-parse FETCH_HEAD)" = "$3" ] || die "$2 did not give commit $3"
    git -C "$tmp" archive --format=tar --prefix="$1/" "$3" | tar -x -C "$STAGE"
    rm -rf "$tmp"
}

FFMPEG_DIR=ffmpeg-$FFMPEG_VERSION
X264_DIR=x264-${X264_COMMIT:0:12}
DAV1D_DIR=dav1d-$DAV1D_VERSION
ZLIB_DIR=zlib-$ZLIB_VERSION
SOURCES=("$FFMPEG_DIR" "$X264_DIR" "$DAV1D_DIR" "$ZLIB_DIR")
# In the sources archive they lie beside this script's folder, and those are built: the archive is for whoever wants to
# change them. --download, which the workflow gives, never looks at a folder: what ships is built only from downloads
# that are checked, whatever lies beside this script's folder.
if [ "$*" != --download ] && [ -d "$HERE/../sources" ]; then
    step "Take the sources of the archive"
    for d in "${SOURCES[@]}"; do cp -a "$HERE/../sources/$d" "$STAGE/$d"; done
else
    step "Fetch and check the sources"
    fetch_tar "$FFMPEG_DIR" "$FFMPEG_URL" "$FFMPEG_SHA256"
    fetch_tar "$DAV1D_DIR" "$DAV1D_URL" "$DAV1D_SHA256"
    fetch_tar "$ZLIB_DIR" "$ZLIB_URL" "$ZLIB_SHA256"
    fetch_git "$X264_DIR" "$X264_GIT" "$X264_COMMIT"
fi
for d in "${SOURCES[@]}"; do cp -a "$STAGE/$d" "$BUILD/$d"; done

MAP="-ffile-prefix-map=$BUILD=/build -ffile-prefix-map=$PREFIX=/prefix"
export PKG_CONFIG_LIBDIR="$PREFIX/lib/pkgconfig" PKG_CONFIG_PATH=

step "zlib $ZLIB_VERSION"
(
    cd "$BUILD/$ZLIB_DIR"
    CHOST=$TRIPLE CFLAGS="-O3 $MAP" ./configure --static --prefix="$PREFIX"
    make -j"$JOBS"
    make install
)

step "x264 ${X264_COMMIT:0:12}"
X264_ARGS=(
    --host=$TRIPLE --cross-prefix=$TRIPLE- --prefix="$PREFIX" --enable-static --disable-cli --disable-opencl
    --disable-avs --disable-swscale --disable-lavf --disable-ffms --disable-gpac --disable-lsmash
    --disable-bashcompletion --bit-depth=8 --extra-cflags="$MAP"
)
(
    cd "$BUILD/$X264_DIR"
    ./configure "${X264_ARGS[@]}"
    make -j"$JOBS"
    make install
)

step "dav1d $DAV1D_VERSION"
cat > "$WORK/cross.ini" <<EOF
[binaries]
c = '$TRIPLE-gcc'
ar = '$TRIPLE-ar'
strip = '$TRIPLE-strip'
windres = '$TRIPLE-windres'
[host_machine]
system = 'windows'
cpu_family = 'x86_64'
cpu = 'x86_64'
endian = 'little'
EOF
DAV1D_ARGS=(
    --cross-file "$WORK/cross.ini" --prefix="$PREFIX" --libdir=lib --buildtype=release --default-library=static
    -Denable_tools=false -Denable_tests=false "-Dc_args=$MAP"
)
meson setup "$BUILD/dav1d-build" "$BUILD/$DAV1D_DIR" "${DAV1D_ARGS[@]}"
ninja -C "$BUILD/dav1d-build" -j"$JOBS" install

# All of FFmpeg's own parts, and from outside only what is named here: nothing is picked up from the build machine.
FFMPEG_ARGS=(
    --prefix=/ffmpeg --arch=x86_64 --target-os=mingw32 --cross-prefix=$TRIPLE-
    --pkg-config=pkg-config --pkg-config-flags=--static
    --enable-gpl --enable-version3 --enable-static --disable-shared
    --disable-autodetect --disable-network --disable-doc --disable-debug --disable-ffplay --disable-ffprobe
    # Windows' cameras, and FFmpeg's own test sources. No screen or other capture.
    --disable-indevs --disable-outdevs --enable-indev=dshow,lavfi
    --enable-w32threads --enable-mediafoundation --enable-zlib --enable-libx264 --enable-libdav1d
    --extra-cflags="-I$PREFIX/include $MAP"
    --extra-ldflags="-L$PREFIX/lib -static -Wl,--no-insert-timestamp"
)

step "FFmpeg $FFMPEG_VERSION"
(
    cd "$BUILD/$FFMPEG_DIR"
    ./configure "${FFMPEG_ARGS[@]}" || { tail -n 80 ffbuild/config.log; exit 1; }
    make -j"$JOBS" ffmpeg.exe
)
cp "$BUILD/$FFMPEG_DIR/ffmpeg.exe" "$OUT/ffmpeg.exe"
$TRIPLE-strip --strip-all "$OUT/ffmpeg.exe"

step "Check the exe"
# What Glyph relies on must be in it: configure leaves a part out without a word when something for it is missing.
# The calls are in engine/src/media/, and what it opens is what the README says.
PARTS=(
    # Cameras, and the ways in and out.
    DSHOW_INDEV LAVFI_INDEV FD_PROTOCOL FILE_PROTOCOL PIPE_PROTOCOL
    # Between Glyph and FFmpeg: raw frames go in, PAM pictures and framecrc come out.
    RAWVIDEO_DEMUXER RAWVIDEO_DECODER RAWVIDEO_ENCODER PAM_ENCODER IMAGE2PIPE_MUXER FRAMECRC_MUXER
    # Saving: PNG; MP4 with its sound; GIF, by way of UT Video in Matroska and a palette in a PNG.
    PNG_ENCODER LIBX264_ENCODER H264_MF_ENCODER AAC_ENCODER MP4_MUXER
    UTVIDEO_ENCODER UTVIDEO_DECODER MATROSKA_MUXER IMAGE_PNG_PIPE_DEMUXER GIF_ENCODER GIF_MUXER
    # Filters, with those FFmpeg puts in by itself to turn a picture upright and to cut and convert sound.
    SCALE_FILTER FORMAT_FILTER FPS_FILTER TRIM_FILTER PAD_FILTER FILLBORDERS_FILTER SETPARAMS_FILTER
    SPLIT_FILTER PALETTEGEN_FILTER PALETTEUSE_FILTER TRANSPOSE_FILTER HFLIP_FILTER VFLIP_FILTER ROTATE_FILTER
    ATRIM_FILTER AFORMAT_FILTER ARESAMPLE_FILTER
    # Pictures and animations it opens.
    PNG_DECODER APNG_DEMUXER APNG_DECODER IMAGE_JPEG_PIPE_DEMUXER MJPEG_DECODER
    IMAGE_WEBP_PIPE_DEMUXER WEBP_DECODER WEBP_ANIM_DEMUXER WEBP_ANIM_DECODER IMAGE_BMP_PIPE_DEMUXER BMP_DECODER
    GIF_DEMUXER GIF_DECODER IMAGE_TIFF_PIPE_DEMUXER TIFF_DECODER
    # Videos it opens (AVIF is read like MP4), and their sound.
    MOV_DEMUXER MATROSKA_DEMUXER AVI_DEMUXER ASF_DEMUXER MPEGPS_DEMUXER MPEGTS_DEMUXER MPEGVIDEO_DEMUXER
    LIBDAV1D_DECODER H264_DECODER HEVC_DECODER MPEG4_DECODER VP8_DECODER VP9_DECODER MPEG1VIDEO_DECODER
    MPEG2VIDEO_DECODER WMV3_DECODER VC1_DECODER FLV_DEMUXER FLV_DECODER VP6F_DECODER H263_DECODER OGG_DEMUXER
    THEORA_DECODER
    AAC_DECODER MP3FLOAT_DECODER OPUS_DECODER VORBIS_DECODER AC3_DECODER FLAC_DECODER PCM_S16LE_DECODER WMAV2_DECODER
    AMRNB_DECODER
)
for part in "${PARTS[@]}"; do
    grep -qx "#define CONFIG_$part 1" "$BUILD/$FFMPEG_DIR/config_components.h" || die "no $part"
done
grep -qx "#define HAVE_W32THREADS 1" "$BUILD/$FFMPEG_DIR/config.h" || die "no threads"
# Only DLLs that are part of Windows.
DLLS=$($TRIPLE-objdump -p "$OUT/ffmpeg.exe" | awk '/DLL Name:/ {print tolower($3)}' | sort -u)
echo "$DLLS"
WINDOWS='kernel32|msvcrt|user32|gdi32|advapi32|shell32|shlwapi|ole32|oleaut32|bcrypt|psapi|avicap32'
if echo "$DLLS" | grep -Evx "($WINDOWS)\.dll|api-ms-win-[a-z0-9-]+\.dll"; then
    die "ffmpeg.exe imports a DLL that is not known to be part of Windows"
fi

step "Licences, BUILD-INFO.txt and the sources"
cp "$STAGE/$FFMPEG_DIR/COPYING.GPLv3" "$OUT/licenses/ffmpeg-GPL-3.0.txt"
cp "$STAGE/$FFMPEG_DIR/LICENSE.md" "$OUT/licenses/ffmpeg-LICENSE.md"
cp "$STAGE/$X264_DIR/COPYING" "$OUT/licenses/x264-GPL-2.0.txt"
cp "$STAGE/$DAV1D_DIR/COPYING" "$OUT/licenses/dav1d-BSD-2-Clause.txt"
cp "$STAGE/$ZLIB_DIR/LICENSE" "$OUT/licenses/zlib.txt"
# The C runtime of mingw-w64 is linked into the exe.
cp /usr/share/doc/mingw-w64-common/copyright "$OUT/licenses/mingw-w64-runtime.txt"

{
    cat <<EOF
The ffmpeg.exe of Glyph
=======================

The exact sources of the ffmpeg.exe that comes with Glyph, and how it was built. It is licensed under the GNU GPL
version 3 (licenses/). Glyph runs it as a program of its own and does not link it.

ffmpeg.exe sha256: $(sha256sum "$OUT/ffmpeg.exe" | cut -d' ' -f1)

Sources, in sources/ as they were downloaded
--------------------------------------------
FFmpeg $FFMPEG_VERSION  $FFMPEG_URL
  sha256 $FFMPEG_SHA256
x264   $X264_GIT
  commit $X264_COMMIT
dav1d  $DAV1D_VERSION  $DAV1D_URL
  sha256 $DAV1D_SHA256
zlib   $ZLIB_VERSION  $ZLIB_URL
  sha256 $ZLIB_SHA256

Tools (Ubuntu packages)
-----------------------
$(for package in $APT_PACKAGES; do dpkg-query -W -f='${Package} ${Version}\n' "${package%%=*}"; done)

Configure lines
---------------
zlib:   CHOST=$TRIPLE CFLAGS="-O3 $MAP" ./configure --static --prefix=$PREFIX
x264:   ./configure$(printf ' %q' "${X264_ARGS[@]}")
dav1d:  meson setup build$(printf ' %q' "${DAV1D_ARGS[@]}")
ffmpeg: ./configure$(printf ' %q' "${FFMPEG_ARGS[@]}")

To build it again
-----------------
On Ubuntu 24.04 install build-essential, xz-utils and the tools above, unpack this archive and run, in its folder:
bash build-scripts/build.sh
It builds the sources in sources/, changed or not, and downloads nothing. The exe goes to ./ffmpeg-out.
EOF
} > "$OUT/BUILD-INFO.txt"

NAME=ffmpeg-sources-$FFMPEG_VERSION
PACK=$WORK/pack
rm -rf "$PACK"
mkdir -p "$PACK/$NAME/build-scripts" "$PACK/$NAME/sources"
cp "$HERE/build.sh" "$HERE/versions.env" "$PACK/$NAME/build-scripts/"
cp "$OUT/BUILD-INFO.txt" "$PACK/$NAME/"
cp -a "$OUT/licenses" "$PACK/$NAME/licenses"
for d in "${SOURCES[@]}"; do cp -a "$STAGE/$d" "$PACK/$NAME/sources/$d"; done
tar --sort=name --mtime="@$SOURCE_DATE_EPOCH" --owner=0 --group=0 --numeric-owner -C "$PACK" -cf - "$NAME" |
    xz -T1 -9e > "$OUT/$NAME.tar.xz"
rm -rf "$PACK"

ls -l "$OUT" "$OUT/licenses"
