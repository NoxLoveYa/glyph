//! Finding and running FFmpeg.

use std::fs::File;
use std::io::{ErrorKind, Read};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

use super::{MOST_PIXELS, NO_FFMPEG, NOT_STARTED, UNOPENABLE};
use crate::Error;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
const LOG_KEPT: usize = 8192;

/// `ffmpeg.exe` next to the app, else the one on PATH.
pub(super) fn ffmpeg() -> Command {
    let beside = std::env::current_exe().ok().map(|exe| exe.with_file_name("ffmpeg.exe"));
    let mut command = Command::new(beside.filter(|p| p.is_file()).unwrap_or_else(|| "ffmpeg.exe".into()));
    command.creation_flags(CREATE_NO_WINDOW).args(["-hide_banner", "-loglevel", "error"]);
    command
}

/// For long work that mustn't slow the window down.
pub(super) fn in_the_background(command: &mut Command) {
    command.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
}

pub(super) fn open(path: &Path) -> Result<File, Error> {
    File::open(path).map_err(|e| Error::new(UNOPENABLE, e))
}

/// Gives FFmpeg someone else's file: as an open file, never a name, and with no way from it to any other.
pub(super) fn input(command: &mut Command, file: File) {
    command.args(["-protocol_whitelist", "fd", "-max_pixels", &MOST_PIXELS.to_string(), "-i", "fd:"]).stdin(file);
}

pub(super) fn spawn_error(e: std::io::Error) -> Error {
    let message = if e.kind() == ErrorKind::NotFound { NO_FFMPEG } else { NOT_STARTED };
    Error::new(message, e)
}

/// Ends a reader's FFmpeg from any thread: a `read` that is waiting comes back with `None`.
#[derive(Clone)]
pub struct Canceller(Arc<Shared>);

struct Shared {
    cancelled: AtomicBool,
    child: Mutex<Child>,
}

impl Canceller {
    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::SeqCst);
        let mut child = self.child();
        let _ = child.kill();
        let _ = child.wait();
    }

    pub(super) fn cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::SeqCst)
    }

    pub(super) fn child(&self) -> MutexGuard<'_, Child> {
        self.0.child.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A running FFmpeg whose complaints are collected, so that it never waits for them to be read. Dropping it ends it.
pub(super) struct Process {
    canceller: Canceller,
    log: Option<JoinHandle<String>>,
}

impl Process {
    pub fn spawn(command: &mut Command) -> Result<(Self, Option<ChildStdin>, Option<ChildStdout>), Error> {
        let mut child = command.stderr(Stdio::piped()).spawn().map_err(spawn_error)?;
        let (stdin, stdout) = (child.stdin.take(), child.stdout.take());
        let stderr = child.stderr.take().expect("stderr is piped");
        let canceller = Canceller(Arc::new(Shared { cancelled: AtomicBool::new(false), child: Mutex::new(child) }));
        let log = Some(std::thread::spawn(move || tail(stderr)));
        Ok((Self { canceller, log }, stdin, stdout))
    }

    pub fn canceller(&self) -> Canceller {
        self.canceller.clone()
    }

    /// Waits for FFmpeg to end. The error is the technical side of what went wrong.
    pub fn wait(&mut self) -> Result<(), String> {
        let status = self.canceller.child().wait();
        let log = self.log.take().and_then(|log| log.join().ok()).unwrap_or_default();
        match status {
            Ok(status) if status.success() => Ok(()),
            Ok(status) => Err(format!("{status}: {log}")),
            Err(e) => Err(format!("{e}: {log}")),
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.canceller.cancel();
        let _ = self.log.take().map(JoinHandle::join);
    }
}

/// The end of what comes out of a pipe, read until it closes.
fn tail(mut from: impl Read) -> String {
    let (mut kept, mut chunk) = (Vec::new(), [0; 1024]);
    while let Ok(read @ 1..) = from.read(&mut chunk) {
        kept.extend_from_slice(&chunk[..read]);
        kept.drain(..kept.len().saturating_sub(LOG_KEPT));
    }
    String::from_utf8_lossy(&kept).into_owned()
}
