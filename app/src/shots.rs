//! Debug builds only: photographs the window from inside, with no input and no desktop in the picture.
//!
//! `GLYPH_SHOTS` is a file with a step on each line: `open <file>`, `set <setting> <value>`, `font <name>`, `look <name>`,
//! `palette <name>`, `size <width> <height>`, `max`, `dark` or `light`, `zoom <steps> <x> <y>`, `key <letter>`, `export <file>` with
//! what is chosen in the dialog,
//! `click <x> <y>`, `double <x> <y>`, `hover <x> <y>`, `press <key>` such as `F1` or `Down`, `hold <key>`, `let-go <key>`,
//! `full`, which only the window knows, not the screen `say` to print what is set, `save`, `drag <x> <y> <x> <y>`, `wheel <x> <y> <pixels>`, `type <text>`, `wait <milliseconds>`, `shot <file>`.
//! For what moves: `camera`, `seek <second>`, `mark <from> <until>`, `movie <file>`, `record <file>`, `stop`, `saved` to
//! wait for the end of either, `count` to print the drawings shown since the last count, `minimise <0 or 1>`, `close`, `land <second>` to
//! print how long a seek takes. The cameras are
//! the video files that `GLYPH_CAMERA` names, with a `;` between them. The app closes after the last.

use std::{
    collections::VecDeque,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use engine::{Frame, media::write_png};
use slint::{
    Color, ComponentHandle, LogicalPosition, LogicalSize, SharedString,
    platform::{PointerEventButton, WindowEvent},
};

use crate::{App, MainWindow, Studio, export::Size};

pub fn start(window: &MainWindow, kit: &nuk::Kit, app: &Arc<App>) -> bool {
    let Some(script) = std::env::var_os("GLYPH_SHOTS") else { return false };
    let script = std::fs::read_to_string(script).expect("a script");
    let steps = script.lines().map(str::to_owned).filter(|l| !l.is_empty()).collect();
    // Beside every screen, so it is in nobody's way.
    window.window().set_position(LogicalPosition::new(-4000.0, 100.0));
    next(window.as_weak(), kit.clone(), app.clone(), steps);
    true
}

fn key(name: &str) -> SharedString {
    use slint::platform::Key;
    match name {
        "F1" => Key::F1.into(),
        "F2" => Key::F2.into(),
        "F11" => Key::F11.into(),
        "Up" => Key::UpArrow.into(),
        "Down" => Key::DownArrow.into(),
        "Left" => Key::LeftArrow.into(),
        "Right" => Key::RightArrow.into(),
        "PageDown" => Key::PageDown.into(),
        "Home" => Key::Home.into(),
        "End" => Key::End.into(),
        "Tab" => Key::Tab.into(),
        "Esc" => Key::Escape.into(),
        "Enter" => Key::Return.into(),
        "Delete" => Key::Delete.into(),
        "Space" => " ".into(),
        letter => letter.into(),
    }
}

fn next(window: slint::Weak<MainWindow>, kit: nuk::Kit, app: Arc<App>, mut steps: VecDeque<String>) {
    let step = steps.pop_front();
    let wait = step.as_deref().and_then(|s| s.strip_prefix("wait ")).map_or(0, |ms| ms.parse().expect("a number"));
    slint::Timer::single_shot(Duration::from_millis(wait), move || {
        let Some(open) = window.upgrade() else { return };
        let Some(step) = step else {
            slint::quit_event_loop().expect("the event loop runs");
            return;
        };
        if step == "saved" && open.global::<Studio>().get_saving() {
            steps.push_front(step);
            steps.push_front("wait 50".into());
            return next(window, kit, app, steps);
        }
        if let Some(to) = step.strip_prefix("land ") {
            let to = to.parse().expect("a number");
            app.seek(to, false);
            return landed(window, kit, app, steps, to, Instant::now());
        }
        run(&open, &kit, &app, &step);
        next(window, kit, app, steps);
    });
}

/// Goes on once the frame of this second is shown.
fn landed(
    window: slint::Weak<MainWindow>,
    kit: nuk::Kit,
    app: Arc<App>,
    steps: VecDeque<String>,
    to: f32,
    since: Instant,
) {
    slint::Timer::single_shot(Duration::from_millis(1), move || {
        let Some(open) = window.upgrade() else { return };
        if (open.global::<Studio>().get_at() - to).abs() > 0.02 {
            return landed(window, kit, app, steps, to, since);
        }
        eprintln!("landed on {to} after {} ms", since.elapsed().as_millis());
        next(window, kit, app, steps);
    });
}

fn run(window: &MainWindow, kit: &nuk::Kit, app: &Arc<App>, step: &str) {
    let studio = window.global::<Studio>();
    let (verb, rest) = step.split_once(' ').unwrap_or((step, ""));
    let words: Vec<&str> = rest.split(' ').collect();
    let number = |i: usize| words[i].parse::<f32>().expect("a number");
    match verb {
        "open" => app.open(rest.into()),
        "font" => {
            let row = studio.get_fonts();
            let row = slint::Model::iter(&row).position(|row| row.name == rest).expect("a font");
            app.pick_font(row);
        }
        "look" => {
            let row = slint::Model::iter(&studio.get_looks()).position(|tile| tile.name == rest).expect("a look");
            app.apply_look(row);
        }
        "palette" => {
            let row = slint::Model::iter(&studio.get_palettes()).position(|row| row.text == rest).expect("a palette");
            app.pick_palette(row);
        }
        "size" => window.window().set_size(LogicalSize::new(number(0), number(1))),
        "max" => window.window().set_maximized(true),
        "dark" => kit.set_theme(nuk::Theme::Dark),
        "light" => kit.set_theme(nuk::Theme::Light),
        "zoom" => app.zoom(number(0) as i32, number(1), number(2)),
        "key" => {
            let text: SharedString = rest.into();
            let control: SharedString = slint::platform::Key::Control.into();
            let window = window.window();
            window.dispatch_event(WindowEvent::KeyPressed { text: control.clone() });
            window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            window.dispatch_event(WindowEvent::KeyReleased { text });
            window.dispatch_event(WindowEvent::KeyReleased { text: control });
        }
        "click" => {
            let position = LogicalPosition::new(number(0), number(1));
            let button = PointerEventButton::Left;
            window.window().dispatch_event(WindowEvent::PointerMoved { position });
            window.window().dispatch_event(WindowEvent::PointerPressed { position, button });
            window.window().dispatch_event(WindowEvent::PointerReleased { position, button });
        }
        "hover" => {
            let position = LogicalPosition::new(number(0), number(1));
            window.window().dispatch_event(WindowEvent::PointerMoved { position });
        }
        "double" => {
            run(window, kit, app, &format!("click {rest}"));
            run(window, kit, app, &format!("click {rest}"));
        }
        "press" => {
            run(window, kit, app, &format!("hold {rest}"));
            run(window, kit, app, &format!("let-go {rest}"));
        }
        "hold" => window.window().dispatch_event(WindowEvent::KeyPressed { text: key(rest) }),
        "let-go" => window.window().dispatch_event(WindowEvent::KeyReleased { text: key(rest) }),
        "full" => studio.set_full(true),
        "say" => eprintln!(
            "look {} undo {} redo {} font {} contrast {} columns {} original {} full {} {} style {} blending {} ink {} {} on {:?} swapped {} effects {} {} {} {}",
            studio.get_look_in_use(),
            studio.get_can_undo(),
            studio.get_can_redo(),
            studio.get_font(),
            studio.get_contrast(),
            studio.get_columns(),
            studio.get_original() || studio.get_peek(),
            studio.get_full(),
            studio.get_line(),
            studio.get_style(),
            studio.get_dithering(),
            studio.get_ink_kind(),
            studio.get_palette(),
            studio.get_ground(),
            studio.get_invert(),
            studio.get_glow(),
            studio.get_scanlines(),
            studio.get_grain(),
            studio.get_shift(),
        ),
        "save" => app.save(false),
        "drag" => {
            let button = PointerEventButton::Left;
            let at = |part: f32| {
                let on = |from: usize| number(from) + (number(from + 2) - number(from)) * part;
                LogicalPosition::new(on(0), on(1))
            };
            window.window().dispatch_event(WindowEvent::PointerMoved { position: at(0.0) });
            window.window().dispatch_event(WindowEvent::PointerPressed { position: at(0.0), button });
            for i in 1..=100 {
                window.window().dispatch_event(WindowEvent::PointerMoved { position: at(i as f32 / 100.0) });
            }
            window.window().dispatch_event(WindowEvent::PointerReleased { position: at(1.0), button });
        }
        "wheel" => window.window().dispatch_event(WindowEvent::PointerScrolled {
            position: LogicalPosition::new(number(0), number(1)),
            delta_x: 0.0,
            delta_y: number(2),
        }),
        "type" => {
            for c in rest.chars() {
                window.window().dispatch_event(WindowEvent::KeyPressed { text: c.into() });
                window.window().dispatch_event(WindowEvent::KeyReleased { text: c.into() });
            }
        }
        "export" => {
            let (.., chosen) = app.export_name().expect("an open file");
            app.export(rest.into(), chosen);
        }
        "camera" => app.open_camera(),
        "seek" => app.seek(number(0), false),
        "mark" => {
            app.mark(false, number(0), false);
            app.mark(true, number(1), false);
        }
        "movie" => app.save_video(rest.into(), Size::Medium),
        "record" => app.record(rest.into()),
        "stop" => app.stop_recording(),
        "saved" => {}
        "minimise" => window.window().set_minimized(number(0) > 0.0),
        "close" => window.window().dispatch_event(WindowEvent::CloseRequested),
        "count" => {
            let shown = crate::app::SHOWN.swap(0, std::sync::atomic::Ordering::Relaxed);
            eprintln!(
                "{shown} shown, at {} of {}, playing {}",
                studio.get_at(),
                studio.get_length(),
                studio.get_playing()
            );
        }
        "set" => {
            let colour = || {
                let v = u32::from_str_radix(words[1], 16).expect("a colour");
                Color::from_argb_encoded(0xff00_0000 | v)
            };
            match words[0] {
                "style" => studio.set_style(number(1) as i32),
                "columns" => {
                    studio.set_columns(number(1));
                    studio.set_columns_chosen(true);
                }
                "characters" => studio.set_characters(number(1) as i32),
                "own" => studio.set_own(words[1].into()),
                "line-height" => studio.set_line_height(number(1)),
                "exposure" => studio.set_exposure(number(1)),
                "contrast" => studio.set_contrast(number(1)),
                "gamma" => studio.set_gamma(number(1)),
                "invert" => studio.set_invert(number(1) > 0.0),
                "ink-kind" => return app.pick_ink(number(1) as i32),
                "glow" => studio.set_glow(number(1)),
                "scanlines" => studio.set_scanlines(number(1)),
                "grain" => studio.set_grain(number(1)),
                "shift" => studio.set_shift(number(1)),
                "dithering" => studio.set_dithering(number(1)),
                "dragging" => studio.set_dragging(number(1) > 0.0),
                "original" => studio.set_original(number(1) > 0.0),
                "compare" => studio.set_compare(number(1) > 0.0),
                "tab" => studio.set_tab(number(1) as i32),
                "choosing" => studio.set_choosing(number(1) > 0.0),
                "keys-open" => studio.set_keys_open(number(1) > 0.0),
                "closing" => studio.set_closing(number(1) > 0.0),
                "close-up" => studio.set_close_up(number(1) > 0.0),
                "ink" => studio.set_ink(colour()),
                "ground" => studio.set_ground(colour()),
                other => panic!("no setting {other}"),
            }
            app.edited();
            app.settled("");
        }
        "shot" => {
            let picture = window.window().take_snapshot().expect("a snapshot");
            let frame = Frame { width: picture.width(), height: picture.height(), rgba: picture.as_bytes().to_vec() };
            write_png(Path::new(rest), &frame).expect("a file");
        }
        "wait" => {}
        other => panic!("no step {other}"),
    }
}
