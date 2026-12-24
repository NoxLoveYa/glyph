// No console window behind the app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    sync::{Arc, PoisonError, RwLockWriteGuard},
    time::Duration,
};

use engine::render::SUBMITTING;
use slint::{
    CloseRequestResponse, ComponentHandle, GraphicsAPI, RenderingState,
    wgpu_30::WGPUConfiguration,
    winit_030::{
        WinitWindowAccessor,
        winit::{
            dpi::LogicalSize,
            platform::windows::{IconExtWindows, WindowExtWindows},
            window::Icon,
        },
    },
};

use app::App;

mod app;
mod crop;
mod export;
mod licences;
mod looks;
mod play;
mod save;
mod settings;
#[cfg(debug_assertions)]
mod shots;
mod store;
mod worker;

slint::include_modules!();
nuk::glue!(MainWindow);

const FILES: &[&str] = &[
    "png", "jpg", "jpeg", "webp", "bmp", "gif", "tif", "tiff", "avif", "apng", "mp4", "mov", "mkv", "webm", "avi",
    "m4v", "wmv", "mpg", "mpeg", "ts", "mts", "flv", "ogv", "3gp",
];

thread_local! {
    static RESIZING: RefCell<Option<RwLockWriteGuard<'static, ()>>> = const { RefCell::new(None) };
    static RESIZES: Cell<u32> = const { Cell::new(0) };
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if !nuk::install_backend_with(|s| s.require_wgpu_30(WGPUConfiguration::default())) {
        return Err("Glyph needs a graphics card with DirectX 12 or Vulkan.".into());
    }
    let window = MainWindow::new()?;
    let kit = nuk::attach(&window);
    let app = App::new(&window, &kit);
    show_icon(&window);

    let gpu = app.clone();
    window.window().set_rendering_notifier(move |state, api| {
        if let RenderingState::BeforeRendering = state {
            RESIZING.take();
        }
        if let (RenderingState::RenderingSetup, GraphicsAPI::WGPU30 { device, queue, .. }) = (state, api) {
            gpu.gpu(device, queue);
        }
    })?;

    let studio = window.global::<Studio>();
    let to = app.clone();
    studio.on_edited(move || to.edited());
    let to = app.clone();
    studio.on_zoom(move |step, x, y| to.zoom(step, x, y));
    let to = app.clone();
    studio.on_settled(move |control| to.settled(&control));
    let to = app.clone();
    studio.on_twice(move |slider| to.twice(slider));
    let to = app.clone();
    studio.on_pick_ink(move |kind| to.pick_ink(kind));
    let to = app.clone();
    studio.on_pick_palette(move |i| to.pick_palette(i as usize));
    let to = app.clone();
    studio.on_undo(move || to.undo());
    let to = app.clone();
    studio.on_redo(move || to.redo());
    let to = app.clone();
    studio.on_set_full(move |full| to.set_full(full));
    let to = app.clone();
    studio.on_turn(move |how| to.turn(how));
    let to = app.clone();
    studio.on_apply_look(move |i| to.apply_look(i as usize));
    let to = app.clone();
    studio.on_surprise(move || to.surprise());
    let to = app.clone();
    // -1 for a new one is beyond every card.
    studio.on_name_asked(move |card| to.ask_name(card as usize));
    let to = app.clone();
    studio.on_name_look(move |name| to.name_look(&name));
    let to = app.clone();
    studio.on_delete_look(move |i| to.delete_look(i as usize));
    let to = app.clone();
    studio.on_cards_sized(move |width, height| to.cards_sized(width, height));
    let to = app.clone();
    studio.on_copy_text(move || to.copy_text());
    let to = app.clone();
    studio.on_copy_picture(move || to.copy_picture());
    let to = app.clone();
    studio.on_paste(move || to.paste());
    let to = app.clone();
    studio.on_open_recent(move |i| to.open_recent(i as usize));
    let to = app.clone();
    studio.on_search_fonts(move || to.list_fonts());
    let to = app.clone();
    studio.on_pick_font(move |i| to.pick_font(i as usize));
    let (to, over) = (app.clone(), window.as_weak());
    window.on_file_picked(move |i| match i {
        0 => over.unwrap().global::<Studio>().invoke_pick_file(),
        1 => to.paste(),
        2 => to.open_camera(),
        // Three rows and a heading come before them.
        _ => to.open_recent(i as usize - 4),
    });
    let to = app.clone();
    window.on_save(move || to.save(false));
    let (to, over) = (app.clone(), window.as_weak());
    window.global::<Shell>().on_escape(move || {
        if over.unwrap().global::<Studio>().get_cropping() { to.end_crop(false) } else { to.set_full(false) }
    });
    let to = app.clone();
    studio.on_start_crop(move || to.start_crop());
    let to = app.clone();
    studio.on_end_crop(move |apply| to.end_crop(apply));
    let to = app.clone();
    studio.on_grab_crop(move || to.grab_crop());
    let to = app.clone();
    studio.on_drag_crop(move |at_x, at_y, x, y| to.drag_crop((at_x, at_y), (x, y)));
    let to = app.clone();
    studio.on_shape_crop(move |i| to.shape_crop(i));
    let to = app.clone();
    studio.on_reset_crop(move || to.reset_crop());
    let to = app.clone();
    window.window().on_close_requested(move || {
        if !to.may_close() {
            return CloseRequestResponse::KeepWindowShown;
        }
        to.save(true);
        CloseRequestResponse::HideWindow
    });
    let to = app.clone();
    kit.on_visible(move |visible| to.hide(!visible));
    connect_video(&window, &app);
    connect_settings(&window, &app);

    let (to, over) = (app.clone(), window.as_weak());
    studio.on_pick_file(move || {
        let folder = to.folder();
        let dialog = |d: rfd::AsyncFileDialog| {
            let d = d.add_filter("Pictures and videos", FILES).add_filter("All files", &["*"]);
            if let Some(folder) = folder { d.set_directory(folder) } else { d }
        };
        ask(&over, &to, dialog, Asked::Open, App::open);
    });
    let (to, over) = (app.clone(), window.as_weak());
    studio.on_pick_font_file(move || {
        let dialog = |d: rfd::AsyncFileDialog| d.add_filter("Fonts", &["ttf", "otf", "ttc", "otc"]);
        ask(&over, &to, dialog, Asked::Open, |app, path| app.open_font(path));
    });
    let to = app.clone();
    studio.on_ask_export(move || to.ask_export());
    let to = app.clone();
    window.global::<Shell>().on_save(move || to.ask_export());
    let to = app.clone();
    studio.on_pick_format(move |i| to.pick_format(i as usize));
    let to = app.clone();
    studio.on_pick_export_size(move |i| to.pick_size(i as usize));
    let to = app.clone();
    studio.on_set_export_transparent(move |on| to.set_transparent(on));
    let (to, over) = (app.clone(), window.as_weak());
    studio.on_export(move || {
        let Some((folder, name, chosen)) = to.export_name() else { return };
        let dialog = |d| to_save(d, chosen.format.end(), &folder, &name);
        ask(&over, &to, dialog, Asked::Save, move |app, path| app.export(path, chosen));
    });

    let (to, over) = (app.clone(), window.as_weak());
    kit.on_window_event(move |event| {
        let Some(window) = over.upgrade() else { return };
        let studio = window.global::<Studio>();
        match event {
            nuk::WindowEvent::HoveredFile(_) => studio.set_dragging(true),
            nuk::WindowEvent::HoveredFileCancelled => studio.set_dragging(false),
            nuk::WindowEvent::DroppedFile(path) => {
                studio.set_dragging(false);
                to.open(path.clone());
            }
            // Another window has the keys, and with them the release of a held one.
            nuk::WindowEvent::Focused(false) => studio.invoke_end_peek(),
            nuk::WindowEvent::Moved(_) => to.save_soon(),
            nuk::WindowEvent::Resized(_) => {
                resizing();
                to.save_soon();
            }
            _ => {}
        }
    });
    if let Some(path) = std::env::args_os().nth(1) {
        app.open(path.into());
    }
    #[cfg(debug_assertions)]
    let photographed = shots::start(&window, &kit, &app);
    #[cfg(not(debug_assertions))]
    let photographed = false;
    if !photographed {
        app.place_window();
    }

    window.run()?;
    Ok(())
}

/// Slint is about to give its surface another size: until it draws again nobody else hands work to the GPU.
fn resizing() {
    RESIZING.with_borrow_mut(|held| {
        held.get_or_insert_with(|| SUBMITTING.write().unwrap_or_else(PoisonError::into_inner));
    });
    // A covered window is not drawn. Only the last resize lets go, or one before would while this one is not drawn yet.
    let last = RESIZES.get().wrapping_add(1);
    RESIZES.set(last);
    slint::Timer::single_shot(Duration::from_millis(50), move || {
        if RESIZES.get() == last {
            RESIZING.take();
        }
    });
}

/// The window does not take the icon of the exe by itself. In the sizes the title and the taskbar have, so that no pixel
/// is blurred.
fn show_icon(window: &MainWindow) {
    let over = window.as_weak();
    let shown = async move {
        let Some(window) = over.upgrade() else { return };
        let Ok(os) = window.window().winit_window().await else { return };
        let icon =
            |side: f64| Icon::from_resource(1, Some(LogicalSize::new(side, side).to_physical(os.scale_factor()))).ok();
        os.set_window_icon(icon(16.0));
        os.set_taskbar_icon(icon(24.0));
    };
    slint::spawn_local(shown).expect("the window's thread");
}

fn connect_settings(window: &MainWindow, app: &Arc<App>) {
    let studio = window.global::<Studio>();
    let to = app.clone();
    studio.on_pick_theme(move |i| to.pick_theme(i));
    let to = app.clone();
    studio.on_ask_ffmpeg(move || to.ask_ffmpeg());
    let to = app.clone();
    studio.on_read_notices(move || to.read_notices());
}

/// The timeline, the camera, and saving what moves.
fn connect_video(window: &MainWindow, app: &Arc<App>) {
    let studio = window.global::<Studio>();
    studio.on_time(|seconds, whole| play::time(seconds.into(), whole.into()).into());
    let to = app.clone();
    studio.on_toggle_playing(move || to.toggle_playing());
    let to = app.clone();
    studio.on_seek(move |at, held| to.seek(at, held));
    let to = app.clone();
    studio.on_step(move |by, seconds| to.step(by, seconds));
    let to = app.clone();
    studio.on_mark(move |end, at, held| to.mark(end, at, held));
    let to = app.clone();
    studio.on_mark_here(move |end| to.mark_here(end));
    let to = app.clone();
    studio.on_set_looping(move |on| to.set_looping(on));
    let to = app.clone();
    studio.on_open_camera(move || to.open_camera());
    let to = app.clone();
    studio.on_pick_camera(move |i| to.pick_camera(i as usize));
    let to = app.clone();
    studio.on_take_picture(move || to.take_picture());
    let to = app.clone();
    studio.on_stop_recording(move || to.stop_recording());
    let to = app.clone();
    studio.on_cancel_saving(move || to.cancel_job());
    let to = app.clone();
    studio.on_close_anyway(move || to.close_anyway());
    let (to, over) = (app.clone(), window.as_weak());
    studio.on_record(move |end| {
        let Some((folder, name)) = to.recording_name(&end) else { return };
        ask(&over, &to, |d| to_save(d, &end, &folder, &name), Asked::Save, |app, path| app.record(path));
    });
}

fn to_save(dialog: rfd::AsyncFileDialog, end: &str, folder: &Path, name: &str) -> rfd::AsyncFileDialog {
    let kind = match end {
        "mp4" => "MP4 video",
        "gif" => "GIF",
        "html" => "Web page",
        "txt" => "Text file",
        _ => "PNG picture",
    };
    dialog.add_filter(kind, &[end]).set_directory(folder).set_file_name(name)
}

enum Asked {
    Open,
    Save,
}

/// The system's dialog for a file, over the window, which it blocks.
fn ask(
    window: &slint::Weak<MainWindow>,
    app: &Arc<App>,
    dialog: impl FnOnce(rfd::AsyncFileDialog) -> rfd::AsyncFileDialog,
    asked: Asked,
    then: impl FnOnce(&Arc<App>, PathBuf) + 'static,
) {
    let Some(window) = window.upgrade() else { return };
    let dialog = dialog(rfd::AsyncFileDialog::new().set_parent(&window.window().window_handle()));
    let app = app.clone();
    let answer = async move {
        let file = match asked {
            Asked::Open => dialog.pick_file().await,
            Asked::Save => dialog.save_file().await,
        };
        if let Some(file) = file {
            then(&app, file.path().to_path_buf());
        }
    };
    slint::spawn_local(answer).expect("the event loop runs");
}
