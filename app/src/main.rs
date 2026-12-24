// No console window behind the app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use slint::{ComponentHandle, wgpu_30::WGPUConfiguration};

slint::include_modules!();
nuk::glue!(MainWindow);

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if !nuk::install_backend_with(|s| s.require_wgpu_30(WGPUConfiguration::default())) {
        return Err("Glyph needs a graphics card with DirectX 12 or Vulkan.".into());
    }
    let window = MainWindow::new()?;
    nuk::attach(&window);
    window.run()?;
    Ok(())
}
