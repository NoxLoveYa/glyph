fn main() {
    nuk_build::compile("ui/main.slint");

    // The icon is number 1, where `main.rs` finds it. The versions come from Cargo.toml.
    println!("cargo:rerun-if-changed=assets/icon.ico");
    winresource::WindowsResource::new()
        .set_icon("assets/icon.ico")
        .set("ProductName", "Glyph")
        .set("FileDescription", "Glyph")
        .set("LegalCopyright", "NoxLoveYa")
        .compile()
        .expect("rc.exe of the Windows SDK");
}
