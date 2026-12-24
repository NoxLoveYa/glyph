//! The window people see when they install or remove the app. Inno Setup does the work behind it: this exe carries its
//! setup and runs it silently. Without one it is the `uninstall.exe` in the folder of the app. README.md, "An
//! installer", says how an app uses it.

// No console window behind it in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{
    env,
    process::exit,
    sync::mpsc::{Sender, channel},
    thread,
};

use nuk_desktop::{
    single_instance::{self, Instance},
    window::focus_process_window,
};
use slint::ComponentHandle;
use windows_sys::Win32::{
    System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories},
    UI::HiDpi::GetDpiForSystem,
};

mod app;
mod args;
mod engine;
mod icon;
mod installed;
mod private;
#[cfg(test)]
mod tests;
mod window;
mod words;

use args::Args;
use engine::{Job, News};
use installed::Installed;
use window::{About, Ui};

slint::include_modules!();
nuk::glue!(SetupWindow);

/// What the program returns; README.md lists them for scripts.
mod code {
    pub const DONE: i32 = 0;
    pub const FAILED: i32 = 1;
    pub const UNKNOWN_ARGUMENT: i32 = 2;
    /// The window for this app is open already.
    pub const BUSY: i32 = 3;
    /// Removed, but some of the data is still there.
    pub const DATA_LEFT: i32 = 4;
}

fn main() {
    // What is loaded from here on comes from System32 only; build.rs says the same for what came before.
    // SAFETY: changes only where this process looks for libraries.
    unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) };
    let given: Vec<String> = env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let args = Args::read(given.clone()).unwrap_or_else(|unknown| {
        eprintln!("{unknown} is not an argument of this program");
        exit(code::UNKNOWN_ARGUMENT);
    });
    exit(run(given, args));
}

fn run(given: Vec<String>, args: Args) -> i32 {
    let remove = args.remove || private::package().is_none();
    let installed = installed::find();
    // In the folder that is to go, however that is written: with other capitals or a short name.
    let inside = installed.as_ref().is_some_and(|there| {
        let own = env::current_exe().and_then(|exe| exe.canonicalize());
        let folder = there.dir.canonicalize();
        own.is_ok_and(|exe| folder.is_ok_and(|folder| exe.parent() == Some(&folder)))
    });
    if inside && private::start_copy(given).is_ok() {
        return code::DONE;
    }
    let moved = args.moved;
    moved.inspect(|handle| private::keep(*handle));
    let code = if args.silent {
        silent(remove, args, installed)
    } else if let Err(error) = open(remove, args, installed) {
        eprintln!("{error}");
        code::FAILED
    } else {
        code::DONE
    };
    moved.inspect(|handle| private::delete_copy(*handle));
    code
}

/// One window for an app, whether it installs or removes.
fn id() -> String {
    format!("{}.setup", app::APP_ID)
}

fn silent(remove: bool, args: Args, installed: Option<Installed>) -> i32 {
    let Ok(Instance::First(_guard)) = single_instance::acquire(&id()) else {
        return code::BUSY;
    };
    let job = if remove {
        Job::Remove {
            delete_data: args.delete_data,
        }
    } else {
        let on = app::SWITCHES.iter().filter(|switch| switch.on);
        let wanted = || on.map(|switch| switch.task).collect::<Vec<_>>().join(",");
        let as_before = installed.map(|there| there.tasks.join(","));
        Job::Install {
            tasks: args.tasks.or(as_before).unwrap_or_else(wanted),
        }
    };
    match engine::run(&job, args.log.as_deref(), &mut |_| {}) {
        Ok(()) if remove && args.delete_data && installed::data().is_some() => code::DATA_LEFT,
        Ok(()) => code::DONE,
        Err(failure) => {
            eprintln!("{failure:?}");
            code::FAILED
        }
    }
}

fn open(
    remove: bool,
    args: Args,
    installed: Option<Installed>,
) -> Result<(), Box<dyn std::error::Error>> {
    let Instance::First(_guard) = single_instance::acquire_with_signal(&id(), || {
        focus_process_window(std::process::id());
    })?
    else {
        return Ok(()); // The one that is open comes to the front.
    };
    nuk::install_backend();
    let about = About {
        remove,
        installed,
        bytes: private::bytes(),
        tasks: args.tasks,
        data: installed::data(),
        delete_data: args.delete_data,
    };
    let data = about.data.clone().filter(|_| remove);
    let log = args.log;
    let work = move |job: Job, tell: Sender<News>| {
        let log = log.clone();
        thread::spawn(move || {
            // The window is there until the end is told.
            let mut say = |news| drop(tell.send(news));
            let end = engine::run(&job, log.as_deref(), &mut say);
            say(News::End(end));
        });
    };
    let ui = Ui::new(SetupWindow::new()?, about, Box::new(work));
    if let Some(data) = data {
        let (tell, size) = channel();
        thread::spawn(move || tell.send(installed::size(&data)));
        ui.count_data(size);
    }

    // SAFETY: only reads.
    let dpi = unsafe { GetDpiForSystem() };
    set_icon(&ui.window, f64::from(dpi) / 96.0);
    let weak = ui.window.as_weak();
    ui.kit.on_window_event(move |event| {
        if let nuk::WindowEvent::ScaleFactorChanged { scale_factor, .. } = event
            && let Some(window) = weak.upgrade()
        {
            set_icon(&window, *scale_factor);
        }
    });
    ui.window.run()?;
    Ok(())
}

/// Made for this scale, so that it is sharp.
fn set_icon(window: &SetupWindow, scale: f64) {
    let setup = window.global::<Setup>();
    let size = f64::from(setup.get_icon_size()) * scale;
    setup.set_icon(icon::load(size.round() as u32));
}
