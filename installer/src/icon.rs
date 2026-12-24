//! The icon of the exe as a picture for the window.

use std::ptr;

use slint::{Image, Rgba8Pixel, SharedPixelBuffer};
use windows_sys::Win32::{
    Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
        DeleteObject, GetDIBits,
    },
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, ICONINFO, IMAGE_ICON, LoadImageW},
};

/// `size` in pixels. Empty when the exe has no icon.
pub fn load(size: u32) -> Image {
    // SAFETY: small numbers stand for ids, and build.rs gives the icon this one. It is destroyed below.
    let icon = unsafe {
        let exe = GetModuleHandleW(ptr::null());
        LoadImageW(exe, 1 as _, IMAGE_ICON, size as i32, size as i32, 0)
    };
    if icon.is_null() {
        return Image::default();
    }
    let mut parts = ICONINFO::default();
    let mut pixels = SharedPixelBuffer::<Rgba8Pixel>::new(size, size);
    let mut about = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size as i32,
            biHeight: -(size as i32), // From the top.
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: the buffer has room for `size` rows of `size` pixels of 32 bits; everything made here is freed here.
    unsafe {
        if GetIconInfo(icon, &mut parts) != 0 {
            let screen = CreateCompatibleDC(ptr::null_mut());
            GetDIBits(
                screen,
                parts.hbmColor,
                0,
                size,
                pixels.make_mut_bytes().as_mut_ptr().cast(),
                &mut about,
                DIB_RGB_COLORS,
            );
            DeleteDC(screen);
            DeleteObject(parts.hbmColor);
            DeleteObject(parts.hbmMask);
        }
        DestroyIcon(icon);
    }
    // Windows has blue first.
    for pixel in pixels.make_mut_slice() {
        std::mem::swap(&mut pixel.r, &mut pixel.b);
    }
    Image::from_rgba8(pixels)
}
