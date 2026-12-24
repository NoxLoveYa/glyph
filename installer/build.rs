//! The window, what `app.iss` says about the app, and the manifest, version and icon of the exe.

use std::{env, fmt::Write as _, fs, path::PathBuf};

/// Every line `app.iss` must have, but the switches: the constant in `src/app.rs` has the same name in capitals.
const TEXTS: [&str; 14] = [
    "AppName",
    "AppVersion",
    "AppPublisher",
    "AppId",
    "AppExe",
    "AppDir",
    "DataDir",
    "DataFile1",
    "DataFile2",
    "LockFile",
    "WaitText",
    "DoneText",
    "KeepText",
    "DeleteText",
];

fn main() {
    nuk_build::compile("ui/main.slint");

    // build.ps1 sets them; without it, the app beside this file.
    let given = |name: &str| {
        println!("cargo::rerun-if-env-changed={name}");
        env::var(name).ok().filter(|value| !value.is_empty())
    };
    let app = given("SETUP_APP").unwrap_or_else(|| "app.iss".into());
    println!("cargo::rerun-if-changed={app}");
    let source = fs::read_to_string(&app).unwrap_or_else(|error| panic!("{app}: {error}"));
    let overrides = [
        ("AppVersion", given("SETUP_VERSION")),
        ("AppIcon", given("SETUP_ICON")),
    ];
    let text = |name: &str| -> String {
        let given = overrides
            .iter()
            .find(|(of, _)| *of == name)
            .and_then(|(_, value)| value.clone());
        given
            .or_else(|| define(&source, name))
            .unwrap_or_else(|| panic!("{app} has no line `#define {name} \"...\"`"))
    };

    let mut out = String::new();
    for name in TEXTS {
        writeln!(
            out,
            "pub const {}: &str = {:?};",
            constant(name),
            text(name)
        )
        .unwrap();
    }
    let switches: Vec<String> = ["Switch1", "Switch2"]
        .iter()
        .map(|name| text(name))
        .filter(|line| !line.is_empty())
        .collect();
    writeln!(out, "pub const SWITCHES: &[Switch] = &[").unwrap();
    for line in &switches {
        let parts: Vec<&str> = line.split('|').map(str::trim).collect();
        let [task, on @ ("on" | "off"), words] = parts[..] else {
            panic!("{app}: a switch is \"task | on or off | words\", not {line:?}");
        };
        let on = on == "on";
        writeln!(
            out,
            "    Switch {{ task: {task:?}, on: {on}, text: {words:?} }},"
        )
        .unwrap();
    }
    writeln!(out, "];").unwrap();
    for name in ["AppDir", "DataDir"] {
        let folder = text(name);
        let known = ["{localappdata}\\", "{userappdata}\\"];
        let full = folder.get(1..3) == Some(":\\");
        assert!(
            folder.is_empty() || full || known.iter().any(|start| folder.starts_with(start)),
            "{app}: {name} begins with {{localappdata}}\\ or {{userappdata}}\\, or is a full path"
        );
    }
    let dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(dir.join("app.rs"), out).unwrap();

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let icon = text("AppIcon");
    println!("cargo::rerun-if-changed={icon}");
    println!("cargo::rerun-if-changed=setup.manifest");
    let name = format!("{} Setup", text("AppName"));
    let mut resource = winresource::WindowsResource::new();
    resource
        .set_icon(&icon)
        .set_manifest_file("setup.manifest")
        .set("ProductName", &name)
        .set("FileDescription", &name)
        .set("CompanyName", &text("AppPublisher"))
        .set("ProductVersion", &text("AppVersion"))
        .set("FileVersion", &text("AppVersion"));
    resource.compile().expect("the resources are compiled");
    // The program is started from a folder of downloads: what it needs before `main` comes from System32 alone, never
    // from beside it. `main` does the same for what is loaded later.
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo::rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    }
}

/// The text of `#define name "text"`; Inno Setup writes a quote in it twice.
fn define(source: &str, name: &str) -> Option<String> {
    source.lines().find_map(|line| {
        // The first line of a file of Inno Setup may begin with the mark of UTF-8.
        let line = line.trim_start_matches('\u{feff}').trim();
        let rest = line.strip_prefix("#define ")?.strip_prefix(name)?;
        let text = rest.strip_prefix(' ')?.trim();
        let text = text.strip_prefix('"')?.strip_suffix('"')?;
        Some(text.replace("\"\"", "\""))
    })
}

/// `AppName` is `APP_NAME`.
fn constant(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_uppercase() && !out.is_empty() {
            out.push('_');
        }
        out.extend(c.to_uppercase());
    }
    out
}
