//! Development only: opens the real window with invented books, uses it with
//! simulated typing and clicks, and saves pictures in `screenshots/`.
//!
//!     cargo run --example screenshots

use ja_llegit::{app::App, i18n::Lang, storage};
use slint::{
    ComponentHandle, LogicalPosition, SharedString, Timer, TimerMode,
    platform::{Key, PointerEventButton, WindowEvent},
};
use std::{cell::RefCell, collections::VecDeque, fs, path::Path, rc::Rc, time::Duration};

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
    let dir = Path::new("target/demo");
    let _ = fs::remove_dir_all(dir);
    fs::create_dir_all("screenshots").unwrap();
    let started = storage::start(dir).unwrap();
    let app = App::new(started, Lang::new("en")).unwrap();
    make_excel(&dir.join("list.xlsx"));

    let mut steps: VecDeque<Step> = VecDeque::new();
    let mut step = |s: Step| steps.push_back(s);
    step(Box::new(|a| shot(a, "01-empty")));
    step(Box::new(|a| {
        for (t, au, y, digital) in BOOKS {
            a.ui.invoke_add_book();
            a.ui.set_editor_title((*t).into());
            a.ui.set_editor_author((*au).into());
            a.ui.set_editor_year(y.to_string().into());
            a.ui.set_editor_digital(*digital);
            a.ui.invoke_editor_save(false);
            assert!(!a.ui.get_editor_open());
        }
        a.ui.set_toast("".into());
    }));
    step(Box::new(|a| shot(a, "02-list")));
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
        click(a, 765.0, 214.0);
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
    step(Box::new(|_| slint::quit_event_loop().unwrap()));

    let steps = RefCell::new(steps);
    let timer = Timer::default();
    let runner = app.clone();
    timer.start(TimerMode::Repeated, Duration::from_millis(350), move || {
        let next = steps.borrow_mut().pop_front();
        if let Some(next) = next {
            next(&runner);
        }
    });
    app.ui.run().unwrap();
}

fn shot(app: &App, name: &str) {
    let p = app.ui.window().take_snapshot().unwrap();
    let path = format!("screenshots/{name}.png");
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
        ["Los inviernos de Nora", "Remedios Alcor", "2021", "digital"],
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
