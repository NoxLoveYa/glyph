//! Finding and running FFmpeg.

use std::fs::File;
use std::io::{ErrorKind, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Output, Stdio};
#[cfg(test)]
use std::sync::atomic::AtomicU32;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::job::Job;
use super::{MOST_PIXELS, NO_FFMPEG, NOT_STARTED, UNOPENABLE};
use crate::Error;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const LOG_KEPT: usize = 8192;
/// How long `program` waits for FFmpeg to answer.
const PATIENCE: Duration = Duration::from_secs(5);

/// `ffmpeg.exe` next to the app, else the one on PATH.
pub(super) fn ffmpeg() -> Command {
    let beside = std::env::current_exe().ok().map(|exe| exe.with_file_name("ffmpeg.exe"));
    let mut command = Command::new(beside.filter(|p| p.is_file()).unwrap_or_else(|| "ffmpeg.exe".into()));
    command.creation_flags(CREATE_NO_WINDOW).args(["-hide_banner", "-loglevel", "error"]);
    command
}

/// The FFmpeg that Glyph runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Program {
    /// The one next to the app.
    Beside,
    /// The one on PATH.
    Installed,
}

/// Which FFmpeg there is, if one runs, and the version it gives itself. Starts it, so not on the window's thread.
pub fn program() -> Option<(Program, Option<String>)> {
    let mut command = ffmpeg();
    let beside = Path::new(command.get_program()).is_absolute();
    let said = answer(command.arg("-version"), PATIENCE)?;
    let version = said.strip_prefix("ffmpeg version ").and_then(|rest| rest.split_whitespace().next());
    Some((if beside { Program::Beside } else { Program::Installed }, version.map(str::to_owned)))
}

/// What the program prints, if within `patience` it ends well and its pipe closes, which what it starts itself may hold
/// open. What is left of it then, or of all that, is ended.
fn answer(command: &mut Command, patience: Duration) -> Option<String> {
    let until = Instant::now() + patience;
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    // Without a job only the program itself can be ended; the wait is no longer for that.
    let _job = Job::of(&child);
    let stdout = child.stdout.take().expect("stdout is piped");
    // Read meanwhile: with a full pipe it would never end.
    let (send, read) = channel();
    std::thread::spawn(move || send.send(tail(stdout)));
    let said = read.recv_timeout(until.saturating_duration_since(Instant::now())).ok();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return said.filter(|_| status.success()),
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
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

/// Ends a reader's or a movie's FFmpeg from any thread: a `read` that is waiting comes back with `None`, a `finish`
/// with `Saved::Cancelled`.
#[derive(Clone)]
pub struct Canceller(Arc<Shared>);

struct Shared {
    cancelled: AtomicBool,
    child: Mutex<Child>,
    /// Cancels as soon as the FFmpeg with this number has been started by `run`.
    #[cfg(test)]
    stop_at: AtomicU32,
}

impl Canceller {
    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::SeqCst);
        self.end();
    }

    /// Whether `cancel` has been called.
    pub fn cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::SeqCst)
    }

    fn end(&self) {
        let mut child = self.child();
        let _ = child.kill();
        let _ = child.wait();
    }

    /// Runs another FFmpeg to its end in the place of the one before, where a cancel reaches it too. `feed` goes to its
    /// stdin if that is a pipe. Gives what it said on stderr and whether all of `feed` went in; `None` after a cancel.
    pub(super) fn run(&self, command: &mut Command, feed: &[u8]) -> Result<Option<(Output, bool)>, Error> {
        let (stdin, mut stderr) = {
            // Looked at with the child in hand: a cancel either comes first and is seen, or ends the new one.
            let mut current = self.child();
            if self.cancelled() {
                return Ok(None);
            }
            let mut child = command.stdout(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(spawn_error)?;
            let pipes = (child.stdin.take(), child.stderr.take().expect("stderr is piped"));
            *current = child;
            pipes
        };
        #[cfg(test)]
        if self.0.stop_at.fetch_sub(1, Ordering::SeqCst) == 1 {
            self.cancel();
        }
        let fed = stdin.is_none_or(|mut stdin| stdin.write_all(feed).is_ok());
        let mut log = Vec::new();
        let _ = stderr.read_to_end(&mut log);
        let status = self.child().wait().map_err(|e| Error::new(NOT_STARTED, e))?;
        Ok((!self.cancelled()).then_some((Output { status, stdout: Vec::new(), stderr: log }, fed)))
    }

    #[cfg(test)]
    pub(super) fn stop_at(&self, number: u32) {
        self.0.stop_at.store(number, Ordering::SeqCst);
    }

    pub(super) fn child(&self) -> MutexGuard<'_, Child> {
        self.0.child.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn new(child: Child) -> Self {
        Self(Arc::new(Shared {
            cancelled: AtomicBool::new(false),
            child: Mutex::new(child),
            #[cfg(test)]
            stop_at: AtomicU32::new(0),
        }))
    }
}

/// Every FFmpeg of one piece of work, so that giving it up ends them all, and starts none that had yet to be.
#[derive(Clone, Default)]
pub struct Cancellers(Arc<Mutex<(bool, Vec<Canceller>)>>);

impl Cancellers {
    pub fn cancel(&self) {
        let mut all = self.all();
        all.0 = true;
        all.1.drain(..).for_each(|canceller| canceller.cancel());
    }

    pub fn cancelled(&self) -> bool {
        self.all().0
    }

    /// Takes in one that runs already.
    pub fn add(&self, canceller: Canceller) {
        let mut all = self.all();
        if all.0 {
            canceller.cancel();
        } else {
            all.1.push(canceller);
        }
    }

    /// `Process::spawn`, but nothing is started after a cancel. Under one lock, so that none comes in between.
    pub(super) fn spawn(
        &self,
        command: &mut Command,
    ) -> Result<(Process, Option<ChildStdin>, Option<ChildStdout>), Error> {
        let mut all = self.all();
        if all.0 {
            return Err(given_up());
        }
        let spawned = Process::spawn(command)?;
        all.1.push(spawned.0.canceller());
        Ok(spawned)
    }

    /// `Command::output`, which a cancel ends. All that FFmpeg says is kept; a pipe that can't be read is an error.
    pub(super) fn output(&self, command: &mut Command) -> Result<Output, Error> {
        let (canceller, mut stdout, mut stderr) = {
            let mut all = self.all();
            if all.0 {
                return Err(given_up());
            }
            let mut child = command.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(spawn_error)?;
            let stdout = child.stdout.take().expect("stdout is piped");
            let stderr = child.stderr.take().expect("stderr is piped");
            let canceller = Canceller::new(child);
            all.1.push(canceller.clone());
            (canceller, stdout, stderr)
        };
        // Both at once: FFmpeg may fill the one while the other is waited for.
        let said = std::thread::spawn(move || {
            let mut said = Vec::new();
            stderr.read_to_end(&mut said).map(|_| said)
        });
        let mut made = Vec::new();
        let read = stdout.read_to_end(&mut made);
        // Closed before the wait: after a failed read FFmpeg could be waiting for ever to write more.
        drop(stdout);
        let said = said.join().unwrap_or_else(|_| Err(std::io::Error::other("the reading of stderr panicked")));
        let status = canceller.child().wait().map_err(|e| Error::new(NOT_STARTED, e))?;
        match read.and(said) {
            Ok(said) => Ok(Output { status, stdout: made, stderr: said }),
            Err(_) if canceller.cancelled() => Err(given_up()),
            Err(e) => Err(Error::new(NOT_STARTED, e)),
        }
    }

    fn all(&self) -> MutexGuard<'_, (bool, Vec<Canceller>)> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What was asked for is not wanted any more: nobody is told.
fn given_up() -> Error {
    Error::new(NOT_STARTED, "given up on")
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
        let canceller = Canceller::new(child);
        let log = Some(std::thread::spawn(move || tail(stderr)));
        Ok((Self { canceller, log }, stdin, stdout))
    }

    pub fn canceller(&self) -> Canceller {
        self.canceller.clone()
    }

    /// Waits for FFmpeg to end. The error is the technical side of what went wrong.
    pub fn wait(&mut self) -> Result<(), String> {
        // The log first: it ends when FFmpeg does, and until then the child is free for a cancel.
        let log = self.log.take().and_then(|log| log.join().ok()).unwrap_or_default();
        let status = self.canceller.child().wait();
        match status {
            Ok(status) if status.success() => Ok(()),
            Ok(status) => Err(format!("{status}: {log}")),
            Err(e) => Err(format!("{e}: {log}")),
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // Not a cancel: who holds a canceller must not be told of one they didn't ask for.
        self.canceller.end();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_that_gives_no_answer_is_ended() {
        // Runs for about a minute.
        let mut ping = Command::new("ping");
        ping.args(["-n", "60", "127.0.0.1"]);
        let asked = Instant::now();
        assert_eq!(answer(&mut ping, Duration::from_millis(200)), None);
        assert!(asked.elapsed() < Duration::from_secs(30));
        let mut echo = Command::new("cmd");
        echo.args(["/c", "echo", "said"]);
        assert_eq!(answer(&mut echo, Duration::from_secs(30)).as_deref(), Some("said\r\n"));
    }

    #[test]
    fn a_launcher_whose_child_keeps_the_pipe_is_waited_for_no_longer() {
        let folder = std::env::temp_dir().join(format!("glyph-launcher-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        // It ends well at once. What it started runs on for about a minute, with the pipe, and holds a file.
        let mut launcher = Command::new("cmd");
        launcher.raw_arg(r#"/c start /b cmd /c "ping -n 60 127.0.0.1 2>held""#).current_dir(&folder);
        let asked = Instant::now();
        assert_eq!(answer(&mut launcher, Duration::from_secs(3)), None);
        assert!(asked.elapsed() < Duration::from_secs(30));
        // A file that a program holds can't be removed: it can once that one is ended.
        let until = Instant::now() + Duration::from_secs(20);
        while std::fs::remove_file(folder.join("held")).is_err() {
            assert!(Instant::now() < until, "what the launcher started still runs");
            std::thread::sleep(Duration::from_millis(10));
        }
        std::fs::remove_dir(&folder).unwrap();
    }

    #[test]
    fn a_cancel_reaches_an_ffmpeg_that_is_being_waited_for() {
        // Frames that never come.
        let mut command = ffmpeg();
        command.args(["-f", "rawvideo", "-pix_fmt", "rgba", "-video_size", "8x8", "-i", "pipe:0", "-f", "null", "-"]);
        let (mut process, stdin, _) = Process::spawn(command.stdin(Stdio::piped())).unwrap();
        let canceller = process.canceller();
        let (send, done) = channel();
        let waiting = std::thread::spawn(move || send.send(process.wait().is_err()));
        // On a thread of its own: a cancel that is kept waiting fails the test instead of hanging it.
        let cancelling = std::thread::spawn(move || canceller.cancel());
        assert_eq!(done.recv_timeout(Duration::from_secs(60)), Ok(true));
        waiting.join().unwrap().unwrap();
        cancelling.join().unwrap();
        drop(stdin);
    }
}
