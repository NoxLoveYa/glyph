//! Every sentence of the window, but those of the app in `app.iss`.

use std::{cmp::Ordering, path::Path};

use crate::{
    ChoiceCard, Page, Screen,
    app::{APP_NAME, APP_PUBLISHER, APP_VERSION, DELETE_TEXT, DONE_TEXT, KEEP_TEXT, WAIT_TEXT},
    engine::{Failure, Step, Why, reason},
    installed::Installed,
};

/// What the window is about.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Task {
    Install,
    Update,
    Remove,
}

pub fn bar(remove: bool) -> String {
    let word = if remove { "Removal" } else { "Setup" };
    format!("{APP_NAME} {word}")
}

pub fn install(installed: Option<&Installed>, running: bool, bytes: u64) -> Screen {
    let was = installed.map(|installed| installed.version.as_str());
    let (text, main) = match was.map(|was| (was, by_number(was, APP_VERSION))) {
        None => (
            format!(
                "Only for you. No administrator rights needed. {}.",
                size(bytes)
            ),
            "Install",
        ),
        Some((was, Ordering::Less)) => (
            format!("Version {was} is installed. This updates it to {APP_VERSION}."),
            "Update",
        ),
        Some((was, Ordering::Equal)) => (
            format!("Version {was} is installed. This puts its files in place again."),
            "Install again",
        ),
        Some((was, Ordering::Greater)) => (
            format!("The newer version {was} is installed. This puts {APP_VERSION} in its place."),
            "Install the older one",
        ),
    };
    Screen {
        page: Page::Ask,
        title: APP_NAME.into(),
        text: text.into(),
        note: if running {
            format!("{APP_NAME} is open. Close it first.").into()
        } else if was.is_some() {
            format!("By {APP_PUBLISHER}").into()
        } else {
            format!("Version {APP_VERSION} by {APP_PUBLISHER}").into()
        },
        main: main.into(),
        ..Default::default()
    }
}

/// `asks`: there is data to keep or to delete.
pub fn remove(asks: bool, deletes: bool, running: bool) -> Screen {
    let text = match (running, asks) {
        (true, _) => format!("{APP_NAME} is open. Close it first."),
        (false, true) => "What should happen to your data?".into(),
        (false, false) => "This takes the program and its shortcuts off this PC.".into(),
    };
    Screen {
        page: Page::Ask,
        title: format!("Remove {APP_NAME}?").into(),
        text: text.into(),
        main: if deletes {
            "Remove and delete"
        } else {
            "Remove"
        }
        .into(),
        other: "Cancel".into(),
        ..Default::default()
    }
}

/// Keep the data or delete it. `bytes` is `None` until they are counted.
pub fn choices(bytes: Option<u64>) -> [ChoiceCard; 2] {
    let size = |does: &str| {
        bytes.map_or(String::new(), |bytes| {
            format!(" It {does} {}.", size(bytes))
        })
    };
    let card = |title: &str, text: String| ChoiceCard {
        title: title.into(),
        text: text.into(),
        ..Default::default()
    };
    [
        card("Keep my data", format!("{KEEP_TEXT}{}", size("takes"))),
        card("Delete my data", format!("{DELETE_TEXT}{}", size("frees"))),
    ]
}

/// `closing`: the close button or Esc was pressed meanwhile.
pub fn working(task: Task, step: Step, closing: bool) -> Screen {
    let doing = match task {
        Task::Install => "Installing",
        Task::Update => "Updating",
        Task::Remove => "Removing",
    };
    Screen {
        page: Page::Work,
        title: format!("{doing} {APP_NAME}").into(),
        text: match (step, task) {
            (Step::Wait, _) => WAIT_TEXT,
            _ if !closing => "",
            (Step::Prepare, _) => "It has begun, so this window stays until the end.",
            (_, Task::Remove) => "Files are being removed, so this window stays until the end.",
            _ => "Files are being copied, so this window stays until the end.",
        }
        .into(),
        note: if closing && step == Step::Wait {
            "This window stays until the end."
        } else {
            ""
        }
        .into(),
        ..Default::default()
    }
}

/// What stands over the bar.
pub fn step(step: Step) -> String {
    match step {
        Step::Prepare => "Getting ready".into(),
        Step::Wait => format!("Waiting for {APP_NAME} to close"),
        Step::Copy => "Copying files".into(),
        Step::Finish => "Finishing".into(),
        Step::Remove => "Removing files".into(),
        Step::Data => "Deleting your data".into(),
    }
}

pub fn installed(task: Task) -> Screen {
    Screen {
        page: Page::Done,
        title: match task {
            Task::Update => format!("{APP_NAME} is up to date"),
            _ => format!("{APP_NAME} is installed"),
        }
        .into(),
        text: DONE_TEXT.into(),
        main: format!("Start {APP_NAME}").into(),
        other: "Close".into(),
        ..Default::default()
    }
}

pub fn not_started(error: &std::io::Error) -> String {
    format!("{APP_NAME} did not start: {}", reason(error))
}

/// `data` is the folder of the app if it is still there, `asked` that it was to go.
pub fn removed(data: Option<&Path>, asked: bool) -> Screen {
    let text = match data {
        Some(data) if asked => {
            format!("Some of your data could not be deleted: {}", data.display())
        }
        Some(data) => format!("Your data is still in {}", data.display()),
        None if asked => "Your data is deleted too.".into(),
        None => String::new(),
    };
    Screen {
        page: Page::Done,
        title: format!("{APP_NAME} is removed").into(),
        text: text.into(),
        main: "Close".into(),
        ..Default::default()
    }
}

pub fn failed(task: Task, failure: &Failure) -> Screen {
    let done = match task {
        Task::Install => "installed",
        Task::Update => "updated",
        Task::Remove => "removed",
    };
    let text = match &failure.why {
        Why::Open => format!("{APP_NAME} is still open. Close it, then try again."),
        Why::Held(file) => {
            let name = Path::new(file).file_name().unwrap_or_default();
            format!(
                "Another program uses the file {}. Close that program, then try again.",
                name.to_string_lossy()
            )
        }
        Why::Said(sentence) => sentence.clone(),
        Why::NoRoom => "The disk is full. Make some room, then try again.".into(),
        Why::Blocked(error) => format!("Windows did not let the setup start: {error}"),
        Why::Stopped if task == Task::Remove => {
            "The removal stopped before it was done. Try again.".into()
        }
        Why::Stopped => "The setup stopped before it was done. Try again.".into(),
        Why::Missing => format!("{APP_NAME} is not installed on this PC."),
    };
    let log = failure.log.as_ref();
    Screen {
        page: Page::Failed,
        title: format!("{APP_NAME} was not {done}").into(),
        text: text.into(),
        note: if log.is_some() {
            "The log has the details."
        } else {
            ""
        }
        .into(),
        link: if log.is_some() { "Show the log" } else { "" }.into(),
        main: if failure.why == Why::Missing {
            "Close"
        } else {
            "Try again"
        }
        .into(),
        other: if failure.why == Why::Missing {
            ""
        } else {
            "Close"
        }
        .into(),
    }
}

/// "45 MB", "1.4 GB": rounded up, so that something is never nothing.
pub fn size(bytes: u64) -> String {
    const MB: u64 = 1 << 20;
    match bytes {
        0 => "0 MB".into(),
        1..MB => format!("{} KB", bytes.div_ceil(1 << 10)),
        _ if bytes.div_ceil(MB) < 1024 => format!("{} MB", bytes.div_ceil(MB)),
        _ => format!("{:.1} GB", bytes as f64 / (1u64 << 30) as f64),
    }
}

/// `1.10.0` comes after `1.9`. What is no number counts as 0.
fn by_number(a: &str, b: &str) -> Ordering {
    let numbers = |version: &str| -> Vec<u64> {
        let mut numbers: Vec<u64> = version
            .split(['.', '-', '+'])
            .map(|part| part.parse().unwrap_or(0))
            .collect();
        while numbers.last() == Some(&0) {
            numbers.pop();
        }
        numbers
    };
    numbers(a).cmp(&numbers(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_compared_by_their_numbers() {
        for (a, b, order) in [
            ("1.9.0", "1.10.0", Ordering::Less),
            ("1.4", "1.4.0", Ordering::Equal),
            ("2.0.0", "1.10.0", Ordering::Greater),
            ("", "0.1.0", Ordering::Less),
        ] {
            assert_eq!(by_number(a, b), order, "{a} {b}");
        }
    }

    #[test]
    fn a_size_is_short() {
        for (bytes, text) in [
            (0, "0 MB"),
            (1, "1 KB"),
            (45 << 20, "45 MB"),
            ((1 << 30) - 1, "1.0 GB"),
            (3 << 29, "1.5 GB"),
        ] {
            assert_eq!(size(bytes), text);
        }
    }

    #[test]
    fn the_button_says_what_an_installation_does_to_the_one_there() {
        let button = |version: &str| {
            let there = Installed {
                version: version.into(),
                ..Default::default()
            };
            install(Some(&there), false, 0).main
        };
        assert_eq!(install(None, false, 0).main, "Install");
        assert_eq!(button("0.0.1"), "Update");
        assert_eq!(button(APP_VERSION), "Install again");
        assert_eq!(button("999.0"), "Install the older one");
    }
}
