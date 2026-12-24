// No console window behind the app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{path::PathBuf, sync::Arc};

use slint::{ComponentHandle, GraphicsAPI, RenderingState, wgpu_30::WGPUConfiguration};

use app::App;

mod app;
#[cfg(debug_assertions)]
mod shots;
mod worker;

slint::include_modules!();
nuk::glue!(MainWindow);

const PICTURES: &[&str] = &["png", "jpg", "jpeg", "webp", "bmp", "gif", "tif", "tiff", "avif"];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if !nuk::install_backend_with(|s| s.require_wgpu_30(WGPUConfiguration::default())) {
        return Err("Glyph needs a graphics card with DirectX 12 or Vulkan.".into());
    }
    let window = MainWindow::new()?;
    let kit = nuk::attach(&window);
    let app = App::new(&window);

    let gpu = app.clone();
    window.window().set_rendering_notifier(move |state, api| {
        if let (RenderingState::RenderingSetup, GraphicsAPI::WGPU30 { device, queue, .. }) = (state, api) {
            gpu.gpu(device, queue);
        }
    })?;

    let studio = window.global::<Studio>();
    let to = kit.clone();
    studio.on_say(move |text| to.toast(&text));
    let to = kit.clone();
    studio.on_fail(move |text| to.error(&text));
    let to = app.clone();
    studio.on_edited(move || to.edited());
    let to = app.clone();
    studio.on_zoom(move |step, x, y| to.zoom(step, x, y));
    let to = app.clone();
    studio.on_copy_text(move || to.copy());
    let to = app.clone();
    studio.on_pick_font(move |i| to.pick_font(i as usize));

    let (to, over) = (app.clone(), window.as_weak());
    studio.on_pick_file(move || {
        let dialog = |d: rfd::AsyncFileDialog| d.add_filter("Pictures", PICTURES).add_filter("All files", &["*"]);
        ask(&over, &to, dialog, Asked::Open, App::open);
    });
    let (to, over) = (app.clone(), window.as_weak());
    studio.on_pick_font_file(move || {
        let dialog = |d: rfd::AsyncFileDialog| d.add_filter("Fonts", &["ttf", "otf", "ttc", "otc"]);
        ask(&over, &to, dialog, Asked::Open, |app, path| app.open_font(path));
    });
    let (to, over) = (app.clone(), window.as_weak());
    let export = move || {
        let Some((folder, name)) = to.export_name() else { return };
        let dialog =
            |d: rfd::AsyncFileDialog| d.add_filter("PNG picture", &["png"]).set_directory(folder).set_file_name(name);
        ask(&over, &to, dialog, Asked::Save, |app, path| app.export(path));
    };
    studio.on_export_picture(export.clone());
    window.global::<Shell>().on_save(export);

    let to = app.clone();
    kit.on_window_event(move |event| {
        if let nuk::WindowEvent::DroppedFile(path) = event {
            to.open(path.clone());
        }
    });
    if let Some(path) = std::env::args_os().nth(1) {
        app.open(path.into());
    }
    #[cfg(debug_assertions)]
    shots::start(&window, &kit, &app);

    window.run()?;
    Ok(())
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
