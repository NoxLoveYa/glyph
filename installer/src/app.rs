//! What `app.iss` says about the app; `build.rs` writes the constants.

use std::path::PathBuf;

/// A choice of the app before the installation.
pub struct Switch {
    /// Its name in the `[Tasks]` of Inno Setup.
    pub task: &'static str,
    /// At the first installation.
    pub on: bool,
    pub text: &'static str,
}

include!(concat!(env!("OUT_DIR"), "/app.rs"));

/// A folder of `app.iss` on this PC.
pub fn folder(of: &str) -> PathBuf {
    for (name, variable) in [
        ("{localappdata}", "LOCALAPPDATA"),
        ("{userappdata}", "APPDATA"),
    ] {
        if let (Some(rest), Some(base)) = (of.strip_prefix(name), std::env::var_os(variable)) {
            return PathBuf::from(base).join(rest.trim_start_matches('\\'));
        }
    }
    of.into()
}
