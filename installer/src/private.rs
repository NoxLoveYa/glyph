//! What only this program may touch: a temporary folder nobody can guess or write to, and the package in the exe.

use std::{
    env, fs, io,
    ops::Deref,
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    ptr, slice, thread,
    time::Duration,
};

use windows_sys::{
    Win32::{
        Foundation::{HANDLE, HANDLE_FLAG_INHERIT, LocalFree, SetHandleInformation},
        Security::{
            Authorization::{
                ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
            },
            Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom},
            SECURITY_ATTRIBUTES,
        },
        Storage::FileSystem::{CreateDirectoryW, DELETE, FILE_FLAG_DELETE_ON_CLOSE},
        System::LibraryLoader::{FindResourceW, LoadResource, LockResource, SizeofResource},
    },
    w,
};

use crate::installed::SHARE_ALL;

/// The ids build.ps1 gives them.
const PACKAGE: usize = 1;
const BYTES: usize = 2;

/// A path for Windows, with the 0 at its end.
pub fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

/// A new folder that is deleted with everything in it when this is dropped.
pub struct PrivateDir(PathBuf);

impl PrivateDir {
    /// Of the owner and the system only.
    pub fn new() -> io::Result<Self> {
        let path = env::temp_dir().join(random()?);
        let mut rights = ptr::null_mut();
        // SAFETY: the text gives all rights to owner and system and inherits none; what it becomes is freed below.
        let made = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                w!("D:P(A;OICI;FA;;;OW)(A;OICI;FA;;;SY)"),
                SDDL_REVISION_1,
                &mut rights,
                ptr::null_mut(),
            )
        };
        if made == 0 {
            return Err(io::Error::last_os_error());
        }
        let security = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: rights,
            bInheritHandle: 0,
        };
        // SAFETY: the path ends in 0 and `security` lives through the call, which refuses a folder that exists.
        let made = unsafe { CreateDirectoryW(wide(&path).as_ptr(), &security) };
        let error = io::Error::last_os_error();
        // SAFETY: made by the call above and not used any more.
        unsafe { LocalFree(rights) };
        if made == 0 {
            return Err(error);
        }
        Ok(Self(path))
    }
}

impl Deref for PrivateDir {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for PrivateDir {
    fn drop(&mut self) {
        // A program that has just ended, or a virus scanner, may hold a file for a moment.
        for _ in 0..30 {
            if fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() {
                return;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
}

/// The setup made with Inno Setup in this exe. The one in the folder of the app has none.
pub fn package() -> Option<&'static [u8]> {
    resource(PACKAGE)
}

/// What the app takes on the disk.
pub fn bytes() -> u64 {
    let bytes = resource(BYTES).and_then(|bytes| bytes.try_into().ok());
    bytes.map_or(0, u64::from_le_bytes)
}

fn resource(id: usize) -> Option<&'static [u8]> {
    const RCDATA: usize = 10;
    // SAFETY: small numbers stand for ids; the resource is a part of the exe and stays as long as the program.
    unsafe {
        let found = FindResourceW(ptr::null_mut(), id as _, RCDATA as _);
        if found.is_null() {
            return None;
        }
        let data = LockResource(LoadResource(ptr::null_mut(), found));
        let len = SizeofResource(ptr::null_mut(), found) as usize;
        (!data.is_null()).then(|| slice::from_raw_parts(data.cast(), len))
    }
}

/// Starts a copy of this program from the temporary folder, so that its own can be deleted. The copy gets the handle
/// that deletes it, for `delete_copy`.
pub fn start_copy(args: impl IntoIterator<Item = String>) -> io::Result<()> {
    let exe = env::temp_dir().join(format!("{}.exe", random()?));
    fs::copy(env::current_exe()?, &exe)?;
    let deletes = fs::OpenOptions::new()
        .access_mode(DELETE)
        .share_mode(SHARE_ALL)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .open(&exe)?;
    let handle = deletes.as_raw_handle();
    inherit(handle, true);
    nuk_desktop::window::allow_any_foreground();
    Command::new(&exe)
        .args(args)
        .arg(format!("/MOVED={}", handle as usize))
        .current_dir(env::temp_dir())
        .spawn()
        .map(drop)
}

/// In the copy, first: what it starts must not hold the handle too.
pub fn keep(handle: usize) {
    inherit(handle as HANDLE, false);
}

/// In the copy, last. Windows deletes no program that runs, not even when its last handle closes. So a program of
/// Windows that ends two seconds later gets the handle.
pub fn delete_copy(handle: usize) {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    inherit(handle as HANDLE, true);
    let _ = Command::new(system_folder().join(r"System32\ping.exe"))
        .args(["-n", "3", "127.0.0.1"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

/// `C:\Windows`
pub fn system_folder() -> PathBuf {
    let folder = env::var_os("SystemRoot");
    folder.unwrap_or_else(|| r"C:\Windows".into()).into()
}

fn inherit(handle: HANDLE, on: bool) {
    let flag = if on { HANDLE_FLAG_INHERIT } else { 0 };
    // SAFETY: changes a flag; a number that is no handle is refused.
    unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, flag) };
}

/// A name nobody can guess.
fn random() -> io::Result<String> {
    let mut random = [0u8; 16];
    // SAFETY: fills the buffer of the length given.
    let failed = unsafe {
        BCryptGenRandom(
            ptr::null_mut(),
            random.as_mut_ptr(),
            random.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if failed != 0 {
        return Err(io::Error::other("Windows gave no random number."));
    }
    Ok(format!("{:032x}", u128::from_ne_bytes(random)))
}
