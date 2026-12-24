// No console window behind the app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{path::PathBuf, sync::Arc};

use slint::{CloseRequestResponse, ComponentHandle, GraphicsAPI, RenderingState, wgpu_30::WGPUConfiguration};

use app::App;

mod app;
mod looks;
mod settings;
#[cfg(debug_assertions)]
mod shots;
mod store;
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
    let app = App::new(&window, &kit);

    let gpu = app.clone();
    window.window().set_rendering_notifier(move |state, api| {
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
    let (to, over) = (app.clone(), window.as_weak());
    studio.on_name_look(move |name| {
        let Some(window) = over.upgrade() else { return };
        // -1 for a new one is beyond every card.
        to.name_look(window.global::<Studio>().get_named() as usize, &name);
    });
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
        // Two rows and a heading come before them.
        _ => to.open_recent(i as usize - 3),
    });
    let to = app.clone();
    window.on_save(move || to.save());
    let to = app.clone();
    window.global::<Shell>().on_escape(move || to.set_full(false));
    let to = app.clone();
    window.window().on_close_requested(move || {
        to.save();
        CloseRequestResponse::HideWindow
    });

    let (to, over) = (app.clone(), window.as_weak());
    studio.on_pick_file(move || {
        let folder = to.folder();
        let dialog = |d: rfd::AsyncFileDialog| {
            let d = d.add_filter("Pictures", PICTURES).add_filter("All files", &["*"]);
            if let Some(folder) = folder { d.set_directory(folder) } else { d }
        };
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
            nuk::WindowEvent::Moved(_) | nuk::WindowEvent::Resized(_) => to.save_soon(),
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
