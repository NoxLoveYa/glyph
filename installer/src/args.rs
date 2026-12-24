//! What the program is started with. The names are those of Inno Setup.

use std::path::PathBuf;

#[derive(Debug, Default, PartialEq)]
pub struct Args {
    /// `/SILENT`: no window, an exit code.
    pub silent: bool,
    /// `/REMOVE`
    pub remove: bool,
    /// `/DELETEDATA`
    pub delete_data: bool,
    /// `/TASKS=a,b`: the switches that are on. Without it they stay as they were.
    pub tasks: Option<String>,
    /// `/LOG=file`
    pub log: Option<PathBuf>,
    /// `/MOVED=8`: this is the copy that removes the app, with the handle that deletes it.
    pub moved: Option<usize>,
}

impl Args {
    /// The arguments without the name of the program; the one it does not know is the error.
    pub fn read(args: impl IntoIterator<Item = String>) -> Result<Self, String> {
        let mut read = Self::default();
        for arg in args {
            let (name, value) = match arg.split_once('=') {
                Some((name, value)) => (name, Some(value.trim_matches('"'))),
                None => (arg.as_str(), None),
            };
            match (name.to_ascii_uppercase().as_str(), value) {
                ("/SILENT" | "/VERYSILENT", None) => read.silent = true,
                ("/REMOVE", None) => read.remove = true,
                ("/DELETEDATA", None) => read.delete_data = true,
                ("/TASKS", Some(tasks)) => read.tasks = Some(tasks.to_owned()),
                ("/LOG", Some(file)) if !file.is_empty() => read.log = Some(file.into()),
                ("/MOVED", Some(handle)) => {
                    read.moved = Some(handle.parse().map_err(|_| arg.clone())?);
                }
                // True anyway. Scripts for programs made with Inno Setup pass them.
                ("/SUPPRESSMSGBOXES" | "/NORESTART" | "/CURRENTUSER" | "/SP-", None) => {}
                _ => return Err(arg),
            }
        }
        Ok(read)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(line: &str) -> Result<Args, String> {
        Args::read(line.split_whitespace().map(str::to_owned))
    }

    #[test]
    fn the_arguments_are_read_in_any_case() {
        let args = read(r#"/silent /Tasks=desktopicon /LOG="C:\a.log" /NORESTART"#).unwrap();
        assert!(args.silent && !args.remove);
        assert_eq!(args.tasks.as_deref(), Some("desktopicon"));
        assert_eq!(args.log, Some(r"C:\a.log".into()));
        assert_eq!(read("/TASKS=").unwrap().tasks.as_deref(), Some(""));
        assert_eq!(read("/MOVED=8").unwrap().moved, Some(8));
    }

    #[test]
    fn what_it_does_not_know_is_named() {
        for bad in ["/SILENTLY", "/LOG=", "/REMOVE=1", "/MOVED=x", "file.txt"] {
            assert_eq!(read(bad), Err(bad.to_owned()));
        }
    }
}
