//! Development only: opens the real window with invented books, uses it with
//! simulated typing and clicks, and saves pictures in `screenshots/`.
//!
//!     cargo run --example screenshots
//!     cargo run --example screenshots -- many     (3,000 books, with times)
//!     cargo run --example screenshots -- online   (real covers, needs internet)
//!     cargo run --example screenshots -- gallery  (pictures for GitHub, in `docs/`)

use ja_llegit::{app::App, library::{Book, Format}, storage};
use slint::{
    ComponentHandle, LogicalPosition, Model, SharedString, Timer, TimerMode,
    platform::{Key, PointerEventButton, WindowEvent},
};
use std::{cell::{Cell, RefCell}, collections::VecDeque, fs, path::Path, rc::Rc, time::{Duration, Instant}};

type Step = Box<dyn FnOnce(&Rc<App>)>;

const BOOKS: &[(&str, &str, i32, bool)] = &[
    ("El camí de sal", "Àngela Puigverd", 2019, false),
    ("El camí de sal", "Àngela Puigverd", 2024, true),
    ("El jardín de los relojes", "Íñigo Valdeón", 2025, false),
    ("Paper Lighthouses", "J.R. Merrowby", 2025, true),
    ("La col·lecció d'estius", "Àngela Puigverd", 2023, false),
    ("Nit de fars", "Pol Riudor", 2026, false),
    ("The Quiet Orchard", "Tamsin Hollowell", 2026, false),
    ("Cartas a una isla", "Remedios Alcor", 2022, false),
];

fn main() {
    // A failed check must end the program, not leave its window open.
    std::panic::set_hook(Box::new(|info| {
        eprintln!("{info}");
        std::process::exit(101);
    }));
    let many = std::env::args().any(|a| a == "many");
    let drawn_only = std::env::args().any(|a| a == "gallery");
    let dir = Path::new(if many { "target/demo-many" } else { "target/demo" });
    let _ = fs::remove_dir_all(dir);
    fs::create_dir_all("screenshots").unwrap();
    let mut started = storage::start(dir).unwrap();
    if many {
        let book = |i: i32| {
            let author = format!("Autora Inventada {:03}", i * 7 % 900);
            Book::new(&format!("Història número {i}"), &author, 1976 + i % 50, Format::Physical)
        };
        started.library.add_many(&(0..3000).map(book).collect::<Vec<_>>()).unwrap();
    }
    // Never the internet here: invented pictures for some invented books.
    started.library.set_setting("covers", "off").unwrap();
    fs::create_dir_all(dir.join("covers")).unwrap();
    let day = "2026-12-01".parse().unwrap();
    for i in 0..if drawn_only { 0 } else { 60 } {
        let picture = image::RgbImage::from_fn(400, 600, |x, y| {
            let ring = ((x as f32 - 200.0).hypot(y as f32 - 260.0) / 24.0) as u32 % 2 == 0;
            let base = [(i * 47 % 200) as u8, (i * 91 % 180) as u8, 120];
            image::Rgb(if ring { base } else { base.map(|c| c + 40) })
        });
        picture.save(dir.join(format!("covers/openlibrary-{i}.jpg"))).unwrap();
        let (title, author) = if many {
            // All the books of 1996.
            let n = 20 + i * 50;
            (format!("Història número {n}"), format!("Autora Inventada {:03}", n * 7 % 900))
        } else if let Some((title, author, ..)) = BOOKS.get(i as usize).filter(|_| i % 2 == 0) {
            (title.to_string(), author.to_string())
        } else {
            continue;
        };
        started.library.set_found_cover(&title, &author, Some(format!("openlibrary-{i}.jpg")), day).unwrap();
    }
    let app = App::new(started).unwrap();
    make_excel(&dir.join("list.xlsx"));

    if many {
        return measure(app);
    }
    if drawn_only {
        return gallery(app);
    }
    if std::env::args().any(|a| a == "online") {
        return online(app);
    }

    let mut steps: VecDeque<Step> = VecDeque::new();
    let mut step = |s: Step| steps.push_back(s);
    step(Box::new(|a| shot(a, "01-empty")));
    step(Box::new(|a| {
        for (t, au, y, digital) in BOOKS {
            a.ui.invoke_add_book();
            a.ui.set_editor_title((*t).into());
            a.ui.set_editor_author((*au).into());
            a.ui.set_editor_year(y.to_string().into());
            a.ui.set_editor_format(i32::from(*digital));
            a.ui.invoke_editor_save(false);
            assert!(!a.ui.get_editor_open());
        }
        a.ui.set_toast("".into());
    }));
    step(Box::new(|_| {}));
    step(Box::new(|a| {
        assert!(a.ui.get_books().iter().any(|b| b.has_cover), "the search list shows covers");
        shot(a, "02-list");
    }));
    // The search box has the focus from the start.
    step(Box::new(|a| typing(a, "CAMI")));
    step(Box::new(|a| {
        assert_eq!(a.ui.get_query(), "CAMI", "typing goes to the search box");
        shot(a, "03-search-reread");
    }));
    step(Box::new(|a| typing(a, " zz")));
    step(Box::new(|a| shot(a, "04-not-read-yet")));
    step(Box::new(|a| a.ui.invoke_add_book()));
    step(Box::new(|a| {
        assert_eq!(a.ui.get_editor_title(), "CAMI zz");
        a.ui.set_editor_title("el cami de sal".into());
        a.ui.set_editor_author("Angela Puigverd".into());
        a.ui.invoke_editor_changed();
    }));
    step(Box::new(|a| shot(a, "05-reread-note")));
    step(Box::new(|a| {
        a.ui.set_editor_year("2024".into());
        a.ui.invoke_editor_changed();
        a.ui.invoke_editor_save(false);
        assert!(a.ui.get_editor_open(), "a duplicate is not saved without asking");
    }));
    step(Box::new(|a| shot(a, "06-duplicate")));
    step(Box::new(|a| press(a, Key::Escape)));
    step(Box::new(|a| {
        assert!(!a.ui.get_editor_open(), "Esc closes the editor");
        // The focus is back in the search box.
        for _ in 0..7 {
            press(a, Key::Backspace);
        }
    }));
    step(Box::new(|a| {
        assert_eq!(a.ui.get_query(), "");
        // "2026 · Paper" of the first book.
        click(a, 765.0, 284.0);
    }));
    step(Box::new(|a| {
        assert!(a.ui.get_editor_open(), "a click on a reading opens it");
        shot(a, "07-edit");
        a.ui.invoke_ask_delete();
    }));
    step(Box::new(|a| shot(a, "08-delete")));
    step(Box::new(|a| a.ui.invoke_confirm_delete()));
    step(Box::new(|a| {
        assert_eq!(a.ui.get_count(), "6 books, 7 readings");
        shot(a, "09-undo");
        a.ui.invoke_undo();
        assert_eq!(a.ui.get_count(), "7 books, 8 readings");
        a.ui.set_toast("".into());
        a.open_import(Path::new("target/demo/list.xlsx"));
    }));
    step(Box::new(|a| shot(a, "10-import")));
    step(Box::new(|a| a.ui.invoke_import_run()));
    step(Box::new(|a| {
        assert_eq!(a.ui.get_count(), "9 books, 11 readings");
        shot(a, "11-import-report");
        a.ui.set_import_open(false);
        a.export_to(Path::new("target/demo/out.xlsx"));
    }));
    step(Box::new(|a| shot(a, "12-exported")));
    step(Box::new(|a| {
        a.ui.set_toast("".into());
        click(a, 150.0, 110.0);
    }));
    step(Box::new(|a| {
        assert_eq!(a.ui.get_tab(), 1, "a click opens the tab");
        shot(a, "13-by-year");
        click(a, 80.0, 204.0);
    }));
    step(Box::new(|a| {
        assert_eq!(a.ui.get_group_index(), 1, "a click chooses a year");
        press(a, Key::DownArrow);
        assert_eq!(a.ui.get_group_index(), 2, "the arrows move in the list");
        click(a, 260.0, 110.0);
    }));
    step(Box::new(|a| {
        assert_eq!(a.ui.get_tab(), 2);
        shot(a, "14-by-author");
        // The first author's first book has been read three times.
        click(a, 390.0, 280.0);
    }));
    step(Box::new(|a| {
        assert!(a.ui.get_readings_open(), "a re-read book shows its readings");
        shot(a, "15-readings");
        press(a, Key::Escape);
    }));
    step(Box::new(|a| {
        assert!(!a.ui.get_readings_open());
        a.ui.set_settings_open(true);
        a.ui.invoke_setting_chosen("language".into(), "ca".into());
    }));
    step(Box::new(|a| shot(a, "20-settings-ca")));
    for theme in 0..5 {
        for mode in 1..3 {
            step(Box::new(move |a| {
                a.ui.set_settings_open(false);
                a.ui.set_tab(if mode == 1 { 0 } else { 1 });
                a.ui.invoke_setting_chosen("theme".into(), theme.to_string().into());
                a.ui.invoke_setting_chosen("mode".into(), mode.to_string().into());
            }));
            step(Box::new(move |a| shot(a, &format!("21-theme-{theme}-{mode}"))));
        }
    }
    step(Box::new(|a| {
        a.ui.invoke_setting_chosen("language".into(), "es".into());
        a.ui.invoke_setting_chosen("theme".into(), "1".into());
        a.ui.invoke_setting_chosen("mode".into(), "1".into());
        a.ui.invoke_setting_chosen("scale".into(), "1.45".into());
        a.ui.set_tab(0);
        a.ui.invoke_tab_changed();
    }));
    step(Box::new(|a| shot(a, "22-largest-text")));
    step(Box::new(|a| a.ui.set_settings_open(true)));
    step(Box::new(|a| shot(a, "23-largest-settings")));
    step(Box::new(|a| {
        a.ui.set_settings_open(false);
        a.ui.invoke_setting_chosen("scale".into(), "1".into());
        a.ui.set_tab(1);
        a.ui.invoke_tab_changed();
        a.ui.invoke_group_selected(1);
        a.ui.invoke_tile_opened(0);
        a.import_image("target/demo/covers/openlibrary-33.jpg".into());
    }));
    step(Box::new(|_| {}));
    step(Box::new(|_| {}));
    step(Box::new(|a| {
        assert!(a.ui.get_editor_cover_chosen(), "the chosen image is in the editor");
        shot(a, "25-choose-cover");
        a.ui.invoke_editor_save(false);
        assert!(!a.ui.get_editor_open());
        a.ui.set_toast("".into());
    }));
    step(Box::new(|_| {}));
    step(Box::new(|a| {
        assert!(a.ui.get_tiles().iter().any(|t| t.has_cover), "the chosen image is on its tile");
        shot(a, "26-covers");
        a.ui.set_about_open(true);
    }));
    step(Box::new(|a| shot(a, "24-about")));
    step(Box::new(|_| slint::quit_event_loop().unwrap()));

    let steps = RefCell::new(steps);
    let timer = Timer::default();
    let runner = app.clone();
    timer.start(TimerMode::Repeated, Duration::from_millis(200), move || {
        let next = steps.borrow_mut().pop_front();
        if let Some(next) = next {
            next(&runner);
        }
    });
    app.ui.run().unwrap();
}

fn shot(app: &App, name: &str) {
    save(app, &format!("screenshots/{name}.png"));
}

fn save(app: &App, path: &str) {
    let p = app.ui.window().take_snapshot().unwrap();
    image::save_buffer(path, p.as_bytes(), p.width(), p.height(), image::ColorType::Rgba8).unwrap();
}

fn press(app: &App, key: impl Into<SharedString>) {
    let text = key.into();
    app.ui.window().dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    app.ui.window().dispatch_event(WindowEvent::KeyReleased { text });
}

fn typing(app: &App, text: &str) {
    for c in text.chars() {
        press(app, c);
    }
}

fn click(app: &App, x: f32, y: f32) {
    let position = LogicalPosition::new(x, y);
    let button = PointerEventButton::Left;
    let w = app.ui.window();
    w.dispatch_event(WindowEvent::PointerMoved { position });
    w.dispatch_event(WindowEvent::PointerPressed { position, button });
    w.dispatch_event(WindowEvent::PointerReleased { position, button });
}

fn make_excel(path: &Path) {
    let mut file = rust_xlsxwriter::Workbook::new();
    let sheet = file.add_worksheet();
    let rows = [
        ["Título", "Autora", "Año", "Formato"],
        ["El Cami de Sal", "Angela  Puigverd", "2019", "papel"],
        ["El camí de sal", "Àngela Puigverd", "2015", "papel"],
        ["Los inviernos de Nora", "Remedios Alcor", "2021", "audiolibro"],
        ["Una lámpara en el puerto", "Íñigo Valdeón", "leído en 2020", "pergamino"],
        ["", "Pol Riudor", "2021", "papel"],
        ["Sin fecha", "Pol Riudor", "", "papel"],
        ["Dos veces", "Pol Riudor", "2018 y 2022", "papel"],
    ];
    for (r, row) in (0u32..).zip(rows) {
        for (c, text) in (0u16..).zip(row) {
            if !text.is_empty() {
                sheet.write(r, c, text).unwrap();
            }
        }
    }
    file.save(path).unwrap();
}

/// The only use of the internet: the covers of three real classics.
/// Pictures of the themes for GitHub, with a longer list of invented books.
fn gallery(app: Rc<App>) {
    const TITLES: &[(&str, &str, i32, i32)] = &[
        ("The Quiet Orchard", "Tamsin Hollowell", 2026, 0),
        ("Nit de fars", "Pol Riudor", 2026, 2),
        ("El jardín de los relojes", "Íñigo Valdeón", 2026, 0),
        ("Paper Lighthouses", "J.R. Merrowby", 2026, 1),
        ("La sastra del vent", "Àngela Puigverd", 2026, 0),
        ("Doce cartas de invierno", "Remedios Alcor", 2026, 2),
        ("A Map of Small Rivers", "Tamsin Hollowell", 2026, 0),
        ("L'illa dels gats savis", "Pol Riudor", 2026, 0),
        ("The Lantern Mender", "J.R. Merrowby", 2026, 1),
        ("El último tranvía azul", "Íñigo Valdeón", 2026, 0),
        ("El camí de sal", "Àngela Puigverd", 2026, 0),
        ("El camí de sal", "Àngela Puigverd", 2019, 0),
        ("La col·lecció d'estius", "Àngela Puigverd", 2025, 0),
        ("Les hores de la figuera", "Àngela Puigverd", 2024, 1),
        ("Un mar dins la butxaca", "Àngela Puigverd", 2023, 2),
        ("Tretze finestres", "Àngela Puigverd", 2022, 0),
        ("El pont de les orenetes", "Àngela Puigverd", 2021, 0),
        ("Cartas a una isla", "Remedios Alcor", 2025, 0),
        ("Las nubes del panadero", "Remedios Alcor", 2024, 0),
        ("Moonlight for Beginners", "Odette Farrow", 2025, 1),
        ("The Clockwork Heron", "Odette Farrow", 2023, 0),
        ("Tomorrow's Marmalade", "Wilf Pennyquick", 2022, 0),
        ("El faro que cantaba", "Lucía Montenegro", 2021, 0),
        ("Vent de llevant", "Pol Riudor", 2020, 2),
        ("Winter in the Attic", "Wilf Pennyquick", 2018, 0),
    ];
    for (title, author, year, format) in TITLES.iter().rev() {
        app.ui.invoke_add_book();
        app.ui.set_editor_title((*title).into());
        app.ui.set_editor_author((*author).into());
        app.ui.set_editor_year(year.to_string().into());
        app.ui.set_editor_format(*format);
        app.ui.invoke_editor_save(false);
        assert!(!app.ui.get_editor_open(), "{title}");
    }
    app.ui.set_toast("".into());
    // Name, language, theme, light or dark, tab, group, search.
    let views: Vec<(&str, &str, &str, &str, i32, i32, &str)> = vec![
        ("garden", "en", "1", "1", 0, 0, ""),
        ("starlight", "en", "2", "2", 1, 0, ""),
        ("oak-library", "ca", "3", "1", 2, 0, ""),
        ("deep-sea", "es", "4", "2", 1, 0, ""),
        ("light", "en", "0", "1", 0, 0, ""),
        ("dark", "en", "0", "2", 0, 0, ""),
        ("search", "en", "0", "1", 0, 0, "cami"),
        ("not-read-yet", "en", "1", "1", 0, 0, "The Glass Beekeeper"),
    ];
    let (runner, step, timer) = (app.clone(), Cell::new(0), Timer::default());
    timer.start(TimerMode::Repeated, Duration::from_millis(500), move || {
        let (a, n) = (&runner, step.get());
        step.set(n + 1);
        let Some((name, language, theme, mode, tab, group, query)) = views.get(n / 2) else {
            return slint::quit_event_loop().unwrap();
        };
        if n % 2 == 1 {
            return save(a, &format!("docs/{name}.png"));
        }
        for (setting, value) in [("language", language), ("theme", theme), ("mode", mode)] {
            a.ui.invoke_setting_chosen(setting.into(), (*value).into());
        }
        a.ui.set_query((*query).into());
        a.ui.set_tab(*tab);
        a.ui.invoke_tab_changed();
        if *tab != 0 {
            a.ui.invoke_group_selected(*group);
        }
    });
    app.ui.run().unwrap();
}

fn online(app: Rc<App>) {
    for (title, author) in [
        ("La plaça del Diamant", "Mercè Rodoreda"),
        ("Orgullo y prejuicio", "Jane Austen"),
        ("Un llibre que no existeix de debò", "Pol Riudor"),
    ] {
        app.ui.invoke_add_book();
        app.ui.set_editor_title(title.into());
        app.ui.set_editor_author(author.into());
        app.ui.invoke_editor_save(false);
    }
    app.ui.set_toast("".into());
    app.ui.invoke_setting_chosen("covers".into(), "on".into());
    let runner = app.clone();
    Timer::single_shot(Duration::from_secs(25), move || {
        shot(&runner, "30-online");
        let found = covers_held(&runner);
        println!("{found} covers found");
        slint::quit_event_loop().unwrap();
    });
    app.ui.run().unwrap();
}

/// Times each view with 3,000 books: the work of the app plus a full redraw.
fn measure(app: Rc<App>) {
    // A long scroll, one turn of the wheel at a time, as a person would do it.
    let (runner, turns, slowest) = (app.clone(), Cell::new(0), Cell::new(Duration::ZERO));
    let wheel = Rc::new(Timer::default());
    let stop = wheel.clone();
    let (opened, paused) = (Instant::now(), Cell::new(None::<Instant>));
    wheel.start(TimerMode::Repeated, Duration::from_millis(5), move || {
        if opened.elapsed() < Duration::from_millis(800) {
            return; // The window is not drawn yet.
        }
        // Among the books of 1996, the only ones with covers, stop for a while.
        if turns.get() == 270 && paused.get().is_none_or(|t| t.elapsed() < Duration::from_millis(500)) {
            paused.set(paused.get().or(Some(Instant::now())));
            return;
        }
        if turns.get() == 270 {
            let held = covers_held(&runner);
            println!("rows holding a cover: {held}");
            assert!((5..40).contains(&held));
            shot(&runner, "17-many-scrolled");
        }
        let position = LogicalPosition::new(400.0, 450.0);
        let start = Instant::now();
        runner.ui.window().dispatch_event(WindowEvent::PointerScrolled { position, delta_x: 0.0, delta_y: -600.0 });
        runner.ui.window().take_snapshot().unwrap();
        slowest.set(slowest.get().max(start.elapsed()));
        turns.set(turns.get() + 1);
        if turns.get() == 300 {
            stop.stop();
            println!("scrolling: slowest step {} ms", slowest.get().as_millis());
            assert_eq!(covers_held(&runner), 0, "rows off screen let go of their covers");
            measure_views(runner.clone());
        }
    });
    app.ui.run().unwrap();
}

fn covers_held(a: &App) -> usize {
    a.ui.get_books().iter().filter(|b| b.has_cover).count()
}

fn measure_views(runner: Rc<App>) {
    Timer::single_shot(Duration::from_millis(800), move || {
        let a = &runner;
        let time = |name: &str, action: &dyn Fn()| {
            let start = Instant::now();
            action();
            a.ui.window().take_snapshot().unwrap();
            println!("{name}: {} ms", start.elapsed().as_millis());
        };
        time("redraw only", &|| {});
        time("search, one letter", &|| typing(a, "h"));
        time("search, more letters", &|| typing(a, "istoria 29"));
        let tab = |i| {
            a.ui.set_tab(i);
            a.ui.invoke_tab_changed();
        };
        time("open By year", &|| tab(1));
        // 1996 has 60 books, all with covers to read from disk. The last year is 2025.
        time("choose a year with 60 covers", &|| a.ui.invoke_group_selected(29));
        time("open By author", &|| tab(2));
        time("choose an author", &|| a.ui.invoke_group_selected(450));
        shot(a, "16-many");
        slint::quit_event_loop().unwrap();
    });
}
