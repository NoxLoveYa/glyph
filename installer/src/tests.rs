//! The window without a screen: what the keys and buttons do, and a picture of every page. The pictures go to the folder
//! in `SETUP_SHOTS`; without it none is written.

use std::{cell::RefCell, path::PathBuf, rc::Rc, sync::mpsc::Sender};

use nuk::testing::{advance, press, press_with, set_scale, settle, shot};
use slint::{ComponentHandle as _, platform::Key};

use crate::{
    Frame, Page, Setup, SetupWindow, Tokens,
    app::{APP_NAME, APP_VERSION},
    engine::{Failure, Job, News, Step, Why},
    icon,
    installed::Installed,
    window::{About, Ui},
    words::{self, Task},
};

/// The jobs the window asked for, and where their news go.
type Jobs = Rc<RefCell<Vec<(Job, Sender<News>)>>>;

fn open(about: About) -> (Rc<Ui>, Jobs) {
    let window = nuk::testing::open(SetupWindow::new, 560, 420);
    let jobs = Jobs::default();
    let asked = jobs.clone();
    let ui = Ui::new(
        window,
        about,
        Box::new(move |job, tell| asked.borrow_mut().push((job, tell))),
    );
    settle();
    (ui, jobs)
}

fn version(version: &str) -> About {
    About {
        installed: Some(Installed {
            version: version.into(),
            ..Default::default()
        }),
        bytes: 45 << 20,
        ..Default::default()
    }
}

fn with_data() -> About {
    About {
        remove: true,
        data: Some(r"C:\Users\me\AppData\Local\Lumen".into()),
        ..version(APP_VERSION)
    }
}

fn page(ui: &Ui) -> Page {
    ui.window.global::<Setup>().get_screen().page
}

fn tell(jobs: &Jobs, news: News) {
    jobs.borrow().last().unwrap().1.send(news).unwrap();
    settle();
}

fn failure(why: Why) -> News {
    News::End(Err(Failure {
        why,
        log: Some(r"C:\log.txt".into()),
    }))
}

fn removes(delete_data: bool) -> Job {
    Job::Remove { delete_data }
}

fn installs(tasks: &str) -> Job {
    Job::Install {
        tasks: tasks.into(),
    }
}

#[test]
fn enter_installs_and_nothing_closes_the_window_meanwhile() {
    let (ui, jobs) = open(About::default());
    let says = || ui.window.global::<Setup>().get_screen().text;
    // The switch is after the button, around the bar.
    press_with(Key::Shift, Key::Tab);
    press(" ");
    press(Key::Tab);
    press(Key::Return);
    assert_eq!(jobs.borrow()[0].0, installs("desktopicon"));
    assert_eq!(page(&ui), Page::Work);

    tell(&jobs, News::Step(Step::Copy));
    press(Key::Return);
    assert_eq!(says(), "");
    press(Key::Escape);
    assert_ne!(says(), "");
    assert!(ui.window.window().is_visible());
    assert_eq!(jobs.borrow().len(), 1);

    tell(&jobs, News::End(Ok(())));
    assert_eq!(page(&ui), Page::Done);
    press(Key::Escape);
    assert!(!ui.window.window().is_visible());
}

#[test]
fn enter_tries_again_after_a_failure() {
    let (ui, jobs) = open(version("0.9"));
    press(Key::Return);
    tell(&jobs, failure(Why::Open));
    assert_eq!(page(&ui), Page::Failed);
    press(Key::Return);
    assert_eq!(page(&ui), Page::Work);
    assert_eq!(jobs.borrow().len(), 2);
}

#[test]
fn data_goes_only_when_it_is_chosen() {
    let (ui, jobs) = open(with_data());
    press(Key::Return);
    assert_eq!(jobs.borrow()[0].0, removes(false));
    tell(&jobs, failure(Why::Stopped));
    // To the cards, and to the other one.
    let (ui, jobs) = {
        drop(ui);
        open(with_data())
    };
    press_with(Key::Shift, Key::Tab);
    press_with(Key::Shift, Key::Tab);
    press(Key::RightArrow);
    press(" ");
    let setup = ui.window.global::<Setup>();
    assert_eq!(setup.get_screen().main, "Remove and delete");
    setup.invoke_main();
    assert_eq!(jobs.borrow()[0].0, removes(true));
    // Without data there is nothing to delete, whatever the arguments say.
    let (_ui, jobs) = open(About {
        remove: true,
        delete_data: true,
        ..Default::default()
    });
    press(Key::Return);
    assert_eq!(jobs.borrow()[0].0, removes(false));
}

/// Every page as it can be, in both themes. The long ones have the longest words there may be.
#[test]
fn pictures() {
    let Some(dir) = std::env::var_os("SETUP_SHOTS").map(PathBuf::from) else {
        return;
    };
    let on_page = |name: &str, about: About, news: &[News]| {
        let (ui, jobs) = open(about);
        ui.window.global::<Setup>().set_icon(icon::load(64));
        ui.window.global::<Frame>().set_custom(true);
        if !news.is_empty() {
            press(Key::Return);
        }
        for news in news {
            tell(&jobs, news.clone());
        }
        both(&ui, &dir, name);
        ui
    };
    let new = || About {
        bytes: 45 << 20,
        ..Default::default()
    };
    on_page("1-install", new(), &[]);
    on_page("1-update", version("1.3.2"), &[]);
    on_page("1-again", version(APP_VERSION), &[]);
    let at = |step| News::Step(step);
    let ui = on_page("2-waiting", version("1.3.2"), &[at(Step::Wait)]);
    advance(500); // The bar is on its way.
    both(&ui, &dir, "2-waiting");
    let copying = [at(Step::Copy), News::Progress(0.62)];
    let ui = on_page("2-installing", new(), &copying);
    press(Key::Escape);
    both(&ui, &dir, "2-stays");
    on_page("3-done", new(), &[News::End(Ok(()))]);
    let held = Why::Held(r"C:\x\lumen-scenes.dll".into());
    on_page("4-failed", version("1.3.2"), &[failure(held)]);
    let ui = on_page("5-remove", with_data(), &[]);
    let (tell_size, size) = std::sync::mpsc::channel();
    ui.count_data(size);
    tell_size.send(312 << 20).unwrap();
    settle();
    both(&ui, &dir, "5-remove");
    ui.window.global::<Setup>().invoke_chosen(1);
    both(&ui, &dir, "5-remove-delete");
    let plain = || About {
        remove: true,
        ..Default::default()
    };
    on_page("5-remove-no-data", plain(), &[]);
    on_page("5-removing", plain(), &[at(Step::Remove)]);
    on_page("6-removed", plain(), &[News::End(Ok(()))]);
    let ui = on_page("6-removed-data", with_data(), &[News::End(Ok(()))]);
    let data = with_data().data;
    let setup = ui.window.global::<Setup>();
    setup.set_screen(words::removed(data.as_deref(), false));
    both(&ui, &dir, "6-removed-data");

    let long = "Northwind Lighting Designer Professional";
    let window = {
        let (ui, _) = open(version("1.3.2"));
        ui.window.clone_strong() // Without what refreshes its words.
    };
    let there = Installed {
        version: "12.10.3-beta.4".into(),
        ..Default::default()
    };
    let setup = window.global::<Setup>();
    let named = |mut screen: crate::Screen| {
        for text in [
            &mut screen.title,
            &mut screen.text,
            &mut screen.main,
            &mut screen.note,
        ] {
            *text = text.replace(APP_NAME, long).into();
        }
        screen
    };
    set_scale(1.5);
    setup.set_icon(icon::load(96));
    setup.set_screen(named(words::install(Some(&there), true, 0)));
    shot(&dir, "7-long-install-150");
    setup.set_screen(named(words::installed(Task::Update)));
    shot(&dir, "7-long-done-150");
    let log = Some("x".into());
    let why = Why::Held("Northwind.Lighting.Designer.Interop.Rendering.dll".into());
    setup.set_screen(named(words::failed(Task::Update, &Failure { why, log })));
    shot(&dir, "7-long-failed-150");
    let why = Why::Said("The drivers of the lamps are being updated by Windows at the moment, and the setup can not go on before that is done. Restart the PC, then start this setup again.".into());
    let log = Some("x".into());
    setup.set_screen(named(words::failed(Task::Update, &Failure { why, log })));
    shot(&dir, "7-longer-failed-150");
}

fn both(ui: &Ui, dir: &std::path::Path, name: &str) {
    for (theme, dark) in [("dark", true), ("light", false)] {
        ui.window.global::<Tokens>().set_dark(dark);
        shot(dir, &format!("{name}-{theme}"));
    }
}
