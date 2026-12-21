//! Connects the user interface with the library.

use crate::{
    covers::{self, Job, Wanted},
    AppWindow, BookRow, GroupItem, ImportRow, Language, Reading, Theme, Tile,
    i18n::{self, LANGUAGES, Lang},
    library::{Book, Format, Group, Library, MIN_YEAR},
    library,
    storage::{self, StartError, Storage},
    text::{key, tidy},
    xlsx::{self, Line, Mapping, Outcome, Problem, Sheet},
};
use chrono::{Datelike, Local};
use slint::{ComponentHandle, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};
use std::{
    cell::RefCell,
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::mpsc::Sender,
    time::Duration,
};

const TOAST_TIME: Duration = Duration::from_secs(20);

struct Import {
    sheets: Vec<Sheet>,
    sheet: usize,
    mapping: Mapping,
    lines: Vec<Line>,
}

/// Covers read for one year or author, and kept in memory in all (0.3 MB each).
/// The second must be larger, or a full memory would be emptied again and again.
const PICTURES_ON_SCREEN: usize = 200;
const PICTURES: usize = 400;

/// How long the search list must be still before looking for its covers, so
/// that half-typed words and passing rows are not looked up.
const STILL: Duration = Duration::from_secs(1);

const SEARCH: i32 = 0;
const YEARS: i32 = 1;
const AUTHORS: i32 = 2;

struct State {
    library: Library,
    storage: Storage,
    lang: Lang,
    /// The last deleted book, while "Undo" is on screen.
    deleted: Option<Book>,
    import: Option<Import>,
    /// What is chosen in the "By year" and "By author" tabs.
    year: Option<i32>,
    author: Option<String>,
    /// Rows of the search list on screen, and those that hold a picture.
    rows: Range<usize>,
    rows_with_covers: Range<usize>,
    /// Covers already read from disk.
    pictures: HashMap<String, slint::Image>,
    /// The cover as it is in the editor, and whether it was changed there.
    editor_cover: Option<String>,
    editor_cover_changed: bool,
}

pub struct App {
    pub ui: AppWindow,
    state: RefCell<State>,
    toast: Timer,
    still: Timer,
    finder: Sender<Job>,
    reader: Sender<Vec<String>>,
}

/// Starts the app and returns when its window is closed.
pub fn run() {
    let lang = storage::language(&storage::default_dir());
    close_on_panic(lang);
    let started = match storage::start(&storage::default_dir()) {
        Ok(started) => started,
        Err(e) => return fatal(lang, &start_error(lang, &e)),
    };
    match App::new(started) {
        Ok(app) => {
            if let Err(e) = app.ui.run() {
                fatal(lang, &e.to_string());
            }
        }
        Err(e) => fatal(lang, &e.to_string()),
    }
}

/// After an internal error, explains and closes: a frozen window would be
/// worse. Saved books are safe, because every change is saved at once.
fn close_on_panic(lang: Lang) {
    std::panic::set_hook(Box::new(move |info| {
        let log = storage::default_dir().join("error.log");
        let _ = std::fs::write(&log, format!("{} {info}\n", Local::now()));
        fatal(lang, &lang.fill("fatal_crash", &[("path", &log.to_string_lossy())]));
        std::process::exit(1);
    }));
}

/// For problems that stop the app before it has a window.
fn fatal(lang: Lang, text: &str) {
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title(lang.get("app_name"))
        .set_description(text)
        .show();
}

fn start_error(lang: Lang, e: &StartError) -> String {
    match e {
        StartError::Folder(p) => lang.fill("fatal_folder", &[("path", &p.to_string_lossy())]),
        StartError::Damaged(p) => lang.fill("fatal_damaged", &[("path", &p.to_string_lossy())]),
        StartError::AlreadyRunning => lang.get("fatal_running").into(),
        StartError::Newer => lang.get("fatal_newer").into(),
    }
}

fn this_year() -> i32 {
    Local::now().year()
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

impl App {
    pub fn new(started: storage::Started) -> Result<Rc<Self>, slint::PlatformError> {
        let storage::Started { storage, library, recovered } = started;
        // Without a backup the app is still useful, so this is not fatal.
        let _ = storage.daily_backup(&library, Local::now().date_naive());
        let lang = Lang::new(&library.setting("language").unwrap_or_default());
        let ui = AppWindow::new()?;
        i18n::apply(&ui, lang);
        if let Some(backup) = recovered {
            ui.set_message(lang.fill("recovered", &[("backup", &backup)]).into());
        }
        let covers_dir = storage.covers();
        let state = RefCell::new(State { library, storage, lang, deleted: None, import: None, year: None,
            author: None,
            rows: 0..0,
            rows_with_covers: 0..0,
            pictures: HashMap::new(),
            editor_cover: None,
            editor_cover_changed: false,
        });
        let weak = ui.as_weak();
        let finder = covers::start(covers_dir.clone(), covers::internet(), covers::PAUSE, move |book, file| {
            let (title, author) = (SharedString::from(&book.title), SharedString::from(&book.author));
            let file = SharedString::from(file.unwrap_or_default());
            let _ = weak.upgrade_in_event_loop(move |ui| ui.invoke_cover_found(title, author, file));
        });
        let weak = ui.as_weak();
        let reader = covers::start_reader(covers_dir, move |file, pixels| {
            let show = move |ui: AppWindow| ui.invoke_cover_loaded(file.into(), slint::Image::from_rgb8(pixels));
            let _ = weak.upgrade_in_event_loop(show);
        });
        let app = Rc::new(App { ui, state, toast: Timer::default(), still: Timer::default(), finder, reader });
        app.connect();
        app.restore_window();
        app.show_settings();
        app.refresh();
        Ok(app)
    }

    fn connect(self: &Rc<Self>) {
        // Each callback holds a weak reference, so that closing the window
        // frees everything.
        macro_rules! on {
            ($setter:ident, |$app:ident $(, $arg:ident)*| $body:expr) => {{
                let weak = Rc::downgrade(self);
                self.ui.$setter(move |$($arg),*| {
                    if let Some($app) = weak.upgrade() {
                        $body;
                    }
                });
            }};
        }
        let weak = Rc::downgrade(self);
        self.ui.window().on_close_requested(move || {
            if let Some(app) = weak.upgrade() {
                app.save_window();
            }
            slint::CloseRequestResponse::HideWindow
        });
        on!(on_search, |app| app.refresh());
        on!(on_rows_moved, |app, first, count| app.rows_moved(first, count));
        on!(on_tab_changed, |app| app.refresh());
        on!(on_setting_chosen, |app, name, value| app.choose_setting(&name, &value));
        on!(on_show_licences, |app| app.show_licences());
        on!(on_cover_found, |app, title, author, file| app.cover_found(&title, &author, &file));
        on!(on_cover_loaded, |app, file, picture| app.cover_loaded(&file, picture));
        on!(on_cover_imported, |app, file| app.cover_imported(&file));
        on!(on_editor_choose_image, |app| app.choose_image());
        on!(on_editor_set_cover, |app, drawn| app.set_editor_cover(drawn.then(String::new)));
        on!(on_group_selected, |app, index| app.select_group(index));
        on!(on_tile_opened, |app, index| app.open_tile(index));
        on!(on_add_book, |app| app.open_new());
        on!(on_edit_book, |app, id| app.open_editor(id, false));
        on!(on_read_again, |app, id| app.open_editor(id, true));
        on!(on_editor_changed, |app| app.editor_changed());
        on!(on_editor_step_year, |app, by| app.step_year(by));
        on!(on_editor_save, |app, force| app.save(force));
        on!(on_ask_delete, |app| app.ask_delete());
        on!(on_confirm_delete, |app| app.delete());
        on!(on_undo, |app| app.undo());
        on!(on_import_file, |app| app.choose_import());
        on!(on_export_file, |app| app.choose_export());
        on!(on_import_sheet_changed, |app| app.import_sheet_changed());
        on!(on_import_header_changed, |app| app.import_header_changed());
        on!(on_import_mapping_changed, |app| app.import_mapping_changed());
        on!(on_import_run, |app| app.run_import());
    }

    /// The window opens as it was closed: "1200x800", or "1200x800 maximized".
    fn restore_window(&self) {
        let saved = self.state.borrow().library.setting("window").unwrap_or_default();
        let window = self.ui.window();
        let mut maximized = saved.ends_with("maximized");
        if let Some((width, height)) = window_size(&saved) {
            let scale = window.scale_factor();
            let (most_wide, most_high) = screen_size();
            let title_bar = 40.0;
            let (room_wide, room_high) = (most_wide / scale, most_high / scale - title_bar);
            // The list may come from a computer with a larger screen.
            maximized |= width > room_wide || height > room_high;
            let (width, height) = (width.min(room_wide), height.min(room_high));
            window.set_size(slint::LogicalSize::new(width, height));
            // In the middle: Windows could put a large one partly out of sight.
            let place = slint::LogicalPosition::new((room_wide - width) / 2.0, (room_high - height) / 2.0);
            window.set_position(place);
        }
        if maximized {
            window.set_maximized(true);
        }
    }

    fn save_window(&self) {
        let window = self.ui.window();
        if window.is_minimized() {
            return;
        }
        let state = self.state.borrow();
        let maximized = window.is_maximized();
        let (width, height) = if maximized {
            // The size to go back to is the one from before.
            window_size(&state.library.setting("window").unwrap_or_default()).unwrap_or((1000.0, 700.0))
        } else {
            let size = window.size().to_logical(window.scale_factor());
            (size.width, size.height)
        };
        let end = if maximized { " maximized" } else { "" };
        // If this fails, the window only opens with the size it had before.
        let _ = state.library.set_setting("window", &format!("{width:.0}x{height:.0}{end}"));
    }

    fn lang(&self) -> Lang {
        self.state.borrow().lang
    }

    // ----- Settings -----

    /// Applies the saved settings; anything missing or odd becomes the default.
    fn show_settings(&self) {
        let state = self.state.borrow();
        let ui = &self.ui;
        let number = |name: &str| state.library.setting(name).and_then(|v| v.parse::<f32>().ok());
        let theme = ui.global::<Theme>();
        theme.set_index(number("theme").map_or(0, |n| n as i32).clamp(0, 4));
        theme.set_mode(number("mode").map_or(0, |n| n as i32).clamp(0, 2));
        theme.set_scale(number("scale").unwrap_or(1.0).clamp(1.0, 1.5));
        ui.invoke_follow_mode();
        ui.set_covers(state.library.setting("covers").as_deref() != Some("off"));
        let languages = LANGUAGES.iter().map(|(code, _)| Language {
            code: (*code).into(),
            name: Lang::new(code).get("language_name").into(),
        });
        ui.set_languages(model(languages.collect()));
        ui.set_language(state.lang.code.into());
        ui.set_version(state.lang.fill("version", &[("n", env!("CARGO_PKG_VERSION"))]).into());
    }

    fn choose_setting(self: &Rc<Self>, name: &str, value: &str) {
        {
            let mut state = self.state.borrow_mut();
            if state.library.set_setting(name, value).is_err() {
                return self.ui.set_message(state.lang.get("save_error").into());
            }
            if name == "language" {
                state.lang = Lang::new(value);
                state.deleted = None;
                i18n::apply(&self.ui, state.lang);
                self.ui.set_toast(SharedString::new());
            }
        }
        self.show_settings();
        self.refresh();
    }

    /// The licences travel inside the .exe, and open in Notepad.
    fn show_licences(&self) {
        const TEXT: &str =
            concat!(include_str!("../LICENSE"), "\n\n", include_str!("../THIRD-PARTY-LICENSES.txt"));
        let state = self.state.borrow();
        let path = state.storage.dir.join("licences.txt");
        let shown = std::fs::write(&path, TEXT)
            .and_then(|_| std::process::Command::new("notepad.exe").arg(&path).spawn());
        if shown.is_err() {
            self.ui.set_message(state.lang.get("save_error").into());
        }
    }

    /// Shows the current tab again, after any change.
    fn refresh(self: &Rc<Self>) {
        self.ui.set_library_empty(self.state.borrow().library.is_empty());
        match self.ui.get_tab() {
            YEARS => self.show_years(),
            AUTHORS => self.show_authors(),
            _ => self.show_search(),
        }
        self.show_covers(true);
        if self.ui.get_tab() == SEARCH {
            self.find_covers_when_still();
        } else {
            self.find_covers();
        }
    }

    fn rows_moved(self: &Rc<Self>, first: i32, count: i32) {
        let first = first.max(0) as usize;
        self.state.borrow_mut().rows = first..first + count.max(0) as usize;
        if self.ui.get_tab() == SEARCH {
            self.show_covers(true);
            self.find_covers_when_still();
        }
    }

    fn find_covers_when_still(self: &Rc<Self>) {
        let app = Rc::downgrade(self);
        self.still.start(TimerMode::SingleShot, STILL, move || {
            if let Some(app) = app.upgrade() {
                app.find_covers();
            }
        });
    }

    // ----- Covers -----

    /// Puts the covers already in memory on screen and, if told to, asks for
    /// the rest.
    fn show_covers(&self, read_missing: bool) {
        let mut missing =
            if self.ui.get_tab() == SEARCH { self.show_row_covers() } else { self.show_tile_covers() };
        missing.truncate(PICTURES_ON_SCREEN);
        if read_missing && !missing.is_empty() {
            let _ = self.reader.send(missing);
        }
    }

    /// Only the rows near the ones on screen hold a picture: the list may have
    /// thousands. Returns the files still to be read.
    fn show_row_covers(&self) -> Vec<String> {
        let state = &mut *self.state.borrow_mut();
        let rows = self.ui.get_books();
        let Range { start, end } = state.rows;
        let count = end - start;
        let near = start.saturating_sub(count)..(end + count).min(rows.row_count());
        for i in state.rows_with_covers.clone().filter(|i| !near.contains(i)) {
            if let Some(mut row) = rows.row_data(i).filter(|r| r.has_cover) {
                row.has_cover = false;
                row.cover = slint::Image::default();
                rows.set_row_data(i, row);
            }
        }
        state.rows_with_covers = near.clone();
        let mut missing = Vec::new();
        // Those on screen first.
        for i in (start..near.end).chain(near.start..start) {
            let Some(mut row) = rows.row_data(i).filter(|r| !r.has_cover) else { continue };
            let book = row.readings.row_data(0).and_then(|r| state.library.get(r.id.into()));
            let Some(file) = book.and_then(|b| state.library.cover_file(b)) else { continue };
            if let Some(picture) = state.pictures.get(file) {
                row.has_cover = true;
                row.cover = picture.clone();
                rows.set_row_data(i, row);
            } else {
                missing.push(file.to_string());
            }
        }
        missing
    }

    fn show_tile_covers(&self) -> Vec<String> {
        let state = self.state.borrow();
        let tiles = self.ui.get_tiles();
        let mut missing = Vec::new();
        for (i, mut tile) in tiles.iter().enumerate() {
            let book = state.library.get(tile.id.into());
            let file = book.and_then(|b| state.library.cover_file(b));
            let picture = file.and_then(|f| state.pictures.get(f));
            if let (Some(file), None) = (file, picture) {
                missing.push(file.to_string());
            }
            if let (Some(picture), false) = (picture, tile.has_cover) {
                tile.has_cover = true;
                tile.cover = picture.clone();
                tiles.set_row_data(i, tile);
            }
        }
        missing
    }

    /// Looks on the internet for the covers missing on screen.
    fn find_covers(&self) {
        let state = self.state.borrow();
        let today = Local::now().date_naive();
        let mut books = Vec::new();
        if self.ui.get_covers() {
            let ids: Vec<i32> = if self.ui.get_tab() == SEARCH {
                let rows = self.ui.get_books();
                let on_screen = state.rows.clone().filter_map(|i| rows.row_data(i));
                on_screen.filter_map(|r| r.readings.row_data(0)).map(|r| r.id).collect()
            } else {
                self.ui.get_tiles().iter().map(|t| t.id).collect()
            };
            let wanted = ids.into_iter().filter_map(|id| state.library.get(id.into()));
            books.extend(
                wanted
                    .filter(|b| state.library.needs_cover(b, today))
                    .map(|b| Wanted { title: b.title.clone(), author: b.author.clone() }),
            );
        }
        // An empty job is sent too: it stops the one in progress.
        let budget = covers::DAILY_LIMIT.saturating_sub(looked_up_today(&state.library));
        let _ = self.finder.send(Job { books, budget });
    }

    fn cover_found(&self, title: &str, author: &str, file: &str) {
        {
            let library = &mut self.state.borrow_mut().library;
            let today = Local::now().date_naive();
            let file = (!file.is_empty()).then(|| file.to_string());
            // If this cannot be saved, it is only looked up again another day.
            let _ = library.set_found_cover(title, author, file, today);
            let count = looked_up_today(library) + 1;
            let _ = library.set_setting("lookups", &format!("{today} {count}"));
        }
        self.show_covers(true);
    }

    fn cover_loaded(&self, file: &str, picture: slint::Image) {
        {
            let state = &mut *self.state.borrow_mut();
            if state.pictures.len() >= PICTURES {
                // The tiles on screen keep theirs.
                state.pictures.clear();
            }
            state.pictures.insert(file.into(), picture);
        }
        self.show_covers(false);
        self.show_editor_cover();
    }

    fn show_editor_cover(&self) {
        let state = self.state.borrow();
        let ui = &self.ui;
        let book = Book { cover: state.editor_cover.clone(), ..self.editor_text() };
        let file = state.library.cover_file(&book);
        let picture = file.and_then(|f| state.pictures.get(f));
        if let (Some(file), None) = (file, picture) {
            let _ = self.reader.send(vec![file.to_string()]);
        }
        ui.set_editor_has_cover(picture.is_some());
        ui.set_editor_cover(picture.cloned().unwrap_or_default());
        ui.set_editor_cover_chosen(book.cover.is_some());
        ui.set_editor_hue(hue(&book.title));
    }

    fn set_editor_cover(&self, cover: Option<String>) {
        {
            let mut state = self.state.borrow_mut();
            state.editor_cover = cover;
            state.editor_cover_changed = true;
        }
        self.show_editor_cover();
    }

    fn choose_image(self: &Rc<Self>) {
        let app = self.clone();
        let dialog = rfd::AsyncFileDialog::new()
            .add_filter(self.lang().get("image_files"), &["jpg", "jpeg", "png", "webp", "bmp", "gif"])
            .set_parent(&self.ui.window().window_handle())
            .pick_file();
        let _ = slint::spawn_local(async move {
            if let Some(file) = dialog.await {
                app.import_image(file.path().to_path_buf());
            }
        });
    }

    /// Large photos take a moment to read, so this has a thread of its own.
    pub fn import_image(&self, source: PathBuf) {
        let (dir, weak) = (self.state.borrow().storage.covers(), self.ui.as_weak());
        std::thread::spawn(move || {
            let file = SharedString::from(covers::import(&dir, &source).unwrap_or_default());
            let _ = weak.upgrade_in_event_loop(move |ui| ui.invoke_cover_imported(file));
        });
    }

    fn cover_imported(&self, file: &str) {
        if file.is_empty() {
            self.ui.set_message(self.lang().get("cover_error").into());
        } else if self.ui.get_editor_open() {
            self.set_editor_cover(Some(file.into()));
        }
    }

    fn show_search(&self) {
        let state = self.state.borrow();
        let lang = state.lang;
        let query = self.ui.get_query();
        let groups = state.library.search(&query);
        let readings: usize = groups.iter().map(|g| g.readings.len()).sum();
        let rows = groups.iter().map(|g| book_row(g, lang)).collect();
        let key = if query.trim().is_empty() { "books" } else { "found" };
        let mut count = lang.count(key, groups.len());
        if readings > groups.len() {
            count = lang.fill("with_readings", &[("books", &count), ("n", &readings.to_string())]);
        }
        self.ui.set_count(count.into());
        self.ui.set_books(model(rows));
    }

    fn show_years(&self) {
        let state = &mut *self.state.borrow_mut();
        let (lang, ui) = (state.lang, &self.ui);
        let years = state.library.years();
        // The chosen year may be gone; then the newest one takes its place.
        let at = years.iter().position(|y| Some(y.0) == state.year).unwrap_or(0);
        let item = |(year, n): &(i32, usize)| GroupItem {
            name: year.to_string().into(),
            count: n.to_string().into(),
        };
        ui.set_groups(model(years.iter().map(item).collect()));
        ui.set_group_index(at as i32);
        let Some((year, count)) = years.get(at).copied() else { return ui.set_tiles(model(vec![])) };
        state.year = Some(year);
        let heading = [("year", &*year.to_string()), ("books", &*lang.count("books", count))];
        ui.set_group_heading(lang.fill("year_heading", &heading).into());
        let tile = |b: &&Book| tile(b, format_name(b.format, lang).into(), lang);
        ui.set_tiles(model(state.library.in_year(year).iter().map(tile).collect()));
    }

    fn show_authors(&self) {
        let state = &mut *self.state.borrow_mut();
        let (lang, ui) = (state.lang, &self.ui);
        let authors = state.library.authors();
        let at = authors.iter().position(|a| Some(&a.key) == state.author.as_ref()).unwrap_or(0);
        let item = |a: &library::Author| GroupItem {
            name: author_or_unknown(&a.name, lang),
            count: a.books.to_string().into(),
        };
        ui.set_groups(model(authors.iter().map(item).collect()));
        ui.set_group_index(at as i32);
        let Some(author) = authors.get(at) else { return ui.set_tiles(model(vec![])) };
        state.author = Some(author.key.clone());
        let name = author_or_unknown(&author.name, lang);
        let heading = [("author", name.as_str()), ("books", &*lang.count("books", author.books))];
        ui.set_group_heading(lang.fill("author_heading", &heading).into());
        let years = |g: &Group| g.years().iter().map(i32::to_string).collect::<Vec<_>>().join(", ");
        let tile = |g: &Group| tile(g.latest(), years(g), lang);
        ui.set_tiles(model(state.library.by_author(&author.key).iter().map(tile).collect()));
    }

    fn select_group(self: &Rc<Self>, index: i32) {
        {
            let state = &mut *self.state.borrow_mut();
            let index = index.max(0) as usize;
            if self.ui.get_tab() == YEARS {
                state.year = state.library.years().get(index).map(|y| y.0);
            } else {
                state.author = state.library.authors().into_iter().nth(index).map(|a| a.key);
            }
        }
        self.refresh();
    }

    /// Opens a reading or, for a book read several times, the list of them.
    fn open_tile(&self, index: i32) {
        let Some(tile) = self.ui.get_tiles().row_data(index.max(0) as usize) else { return };
        if self.ui.get_tab() == AUTHORS {
            let state = self.state.borrow();
            let author = state.author.as_deref().unwrap_or_default();
            let groups = state.library.by_author(author);
            if let Some(g) = groups.iter().find(|g| g.latest().id == i64::from(tile.id) && g.readings.len() > 1) {
                self.ui.set_readings_book(book_row(g, state.lang));
                return self.ui.set_readings_open(true);
            }
        }
        self.open_editor(tile.id, false);
    }

    fn show_toast(self: &Rc<Self>, text: String, undo: bool) {
        self.ui.set_toast(text.into());
        self.ui.set_toast_undo(undo);
        let weak = Rc::downgrade(self);
        self.toast.start(TimerMode::SingleShot, TOAST_TIME, move || {
            if let Some(app) = weak.upgrade() {
                app.ui.set_toast(SharedString::new());
                app.state.borrow_mut().deleted = None;
            }
        });
    }

    // ----- Add, edit, delete -----

    fn open_new(&self) {
        // "Not read yet" leads here: what was typed is most likely the title.
        let nothing_found = self.ui.get_tab() == 0 && self.ui.get_books().row_count() == 0;
        let title = if nothing_found { tidy(&self.ui.get_query()) } else { String::new() };
        let mut book = Book::new(&title, "", this_year(), Format::Physical);
        // From a tab, start with the year or author on screen.
        let state = self.state.borrow();
        match self.ui.get_tab() {
            YEARS => book.year = state.year.unwrap_or(book.year),
            AUTHORS => {
                let chosen = state.library.authors().into_iter().find(|a| Some(&a.key) == state.author.as_ref());
                book.author = chosen.map(|a| a.name).unwrap_or_default();
            }
            _ => {}
        }
        drop(state);
        self.fill_editor(&book);
    }

    fn open_editor(&self, id: i32, again: bool) {
        let book = self.state.borrow().library.get(id.into()).cloned();
        if let Some(mut book) = book {
            if again {
                book.id = 0;
                book.year = this_year();
            }
            self.fill_editor(&book);
        }
    }

    fn fill_editor(&self, book: &Book) {
        let ui = &self.ui;
        ui.set_editor_id(book.id as i32);
        ui.set_editor_title(book.title.as_str().into());
        ui.set_editor_author(book.author.as_str().into());
        ui.set_editor_year(book.year.to_string().into());
        ui.set_editor_format(Format::ALL.iter().position(|f| *f == book.format).unwrap_or(0) as i32);
        {
            let mut state = self.state.borrow_mut();
            state.editor_cover = book.cover.clone();
            state.editor_cover_changed = false;
        }
        self.editor_changed();
        ui.set_editor_open(true);
    }

    /// The book as written in the editor, without its cover.
    fn editor_text(&self) -> Book {
        let ui = &self.ui;
        let format = Format::ALL.get(ui.get_editor_format() as usize).copied().unwrap_or(Format::Physical);
        let year = ui.get_editor_year().trim().parse().unwrap_or(0);
        let id = ui.get_editor_id().into();
        Book { id, ..Book::new(&ui.get_editor_title(), &ui.get_editor_author(), year, format) }
    }

    fn editor_book(&self) -> Book {
        Book { cover: self.state.borrow().editor_cover.clone(), ..self.editor_text() }
    }

    /// While typing: clears old warnings and tells about earlier readings.
    fn editor_changed(&self) {
        self.show_editor_cover();
        let book = self.editor_book();
        let state = self.state.borrow();
        let years = if book.id == 0 { state.library.other_years(&book) } else { vec![] };
        let note = if years.is_empty() || years.contains(&book.year) {
            String::new()
        } else {
            state.lang.fill("note_reread", &[("read", &state.lang.read_in(&years))])
        };
        self.ui.set_editor_note(note.into());
        self.ui.set_editor_error(SharedString::new());
        self.ui.set_editor_duplicate(false);
    }

    fn step_year(&self, by: i32) {
        let now = this_year();
        let typed = self.ui.get_editor_year().trim().parse::<i32>();
        let year = typed.map_or(now, |y| y.saturating_add(by));
        self.ui.set_editor_year(year.clamp(MIN_YEAR, now).to_string().into());
        self.editor_changed();
    }

    fn save(self: &Rc<Self>, even_if_duplicate: bool) {
        let book = self.editor_book();
        let lang = self.lang();
        let ui = &self.ui;
        if book.title.is_empty() {
            return ui.set_editor_error(lang.get("error_title").into());
        }
        if !(MIN_YEAR..=this_year()).contains(&book.year) {
            let limits = [("min", &*MIN_YEAR.to_string()), ("max", &*this_year().to_string())];
            return ui.set_editor_error(lang.fill("error_year", &limits).into());
        }
        if !even_if_duplicate && self.state.borrow().library.find_duplicate(&book).is_some() {
            ui.set_editor_duplicate(true);
            let year = book.year.to_string();
            return ui.set_editor_error(lang.fill("warn_duplicate", &[("year", &year)]).into());
        }
        let result = {
            let state = &mut *self.state.borrow_mut();
            let library = &mut state.library;
            let saved = if book.id == 0 { library.add(&book).map(|_| ()) } else { library.update(&book) };
            // A cover belongs to the book, so all its readings share it.
            let cover = book.cover.as_deref();
            saved.and_then(|()| if state.editor_cover_changed { library.choose_cover(&book, cover) } else { Ok(()) })
        };
        if result.is_err() {
            // The editor stays open, so nothing typed is lost.
            return ui.set_editor_error(lang.get("save_error").into());
        }
        ui.set_editor_open(false);
        {
            let mut state = self.state.borrow_mut();
            state.deleted = None;
            // The tab on screen follows the book just saved.
            match self.ui.get_tab() {
                YEARS => state.year = Some(book.year),
                AUTHORS => state.author = Some(key(&book.author)),
                _ => {}
            }
        }
        self.show_toast(lang.fill("saved", &[("title", &book.title)]), false);
        self.refresh();
    }

    fn ask_delete(&self) {
        let state = self.state.borrow();
        if let Some(b) = state.library.get(self.ui.get_editor_id().into()) {
            let values = [("title", &*b.title), ("year", &*b.year.to_string())];
            self.ui.set_delete_text(state.lang.fill("confirm_delete_text", &values).into());
            self.ui.set_delete_open(true);
        }
    }

    fn delete(self: &Rc<Self>) {
        let lang = self.lang();
        let result = self.state.borrow_mut().library.delete(self.ui.get_editor_id().into());
        self.ui.set_delete_open(false);
        self.ui.set_editor_open(false);
        match result {
            Ok(Some(book)) => {
                self.show_toast(lang.fill("deleted", &[("title", &book.title)]), true);
                self.state.borrow_mut().deleted = Some(book);
            }
            Ok(None) => {}
            Err(_) => self.ui.set_message(lang.get("save_error").into()),
        }
        self.refresh();
    }

    fn undo(self: &Rc<Self>) {
        let lang = self.lang();
        let Some(book) = self.state.borrow_mut().deleted.take() else { return };
        let result = self.state.borrow_mut().library.add(&book);
        match result {
            Ok(_) => self.show_toast(lang.fill("restored", &[("title", &book.title)]), false),
            Err(_) => {
                self.ui.set_message(lang.get("save_error").into());
                self.state.borrow_mut().deleted = Some(book);
            }
        }
        self.refresh();
    }

    // ----- Excel -----

    fn file_dialog(&self) -> rfd::AsyncFileDialog {
        rfd::AsyncFileDialog::new()
            .add_filter(self.lang().get("excel_files"), &["xlsx"])
            .set_parent(&self.ui.window().window_handle())
    }

    fn choose_import(self: &Rc<Self>) {
        let app = self.clone();
        let dialog = self.file_dialog().pick_file();
        let _ = slint::spawn_local(async move {
            if let Some(file) = dialog.await {
                app.open_import(file.path());
            }
        });
    }

    pub fn open_import(&self, path: &Path) {
        let lang = self.lang();
        let sheets = match xlsx::read(path) {
            Ok(sheets) if sheets.is_empty() => {
                return self.ui.set_message(lang.get("import_empty").into());
            }
            Ok(sheets) => sheets,
            Err(_) => return self.ui.set_message(lang.get("import_error").into()),
        };
        // Start with the longest sheet: most likely the list of books.
        let sheet = (0..sheets.len()).rev().max_by_key(|i| sheets[*i].rows.len()).unwrap_or(0);
        self.ui.set_import_sheets(model(sheets.iter().map(|s| s.name.as_str().into()).collect()));
        self.ui.set_import_sheet(sheet as i32);
        let mapping = sheets[sheet].guess();
        self.state.borrow_mut().import = Some(Import { sheets, sheet, mapping, lines: vec![] });
        self.ui.set_import_finished(false);
        self.show_import();
        self.ui.set_import_open(true);
    }

    fn import_sheet_changed(&self) {
        if let Some(i) = &mut self.state.borrow_mut().import {
            i.sheet = (self.ui.get_import_sheet().max(0) as usize).min(i.sheets.len() - 1);
            i.mapping = i.sheets[i.sheet].guess();
        }
        self.show_import();
    }

    fn import_header_changed(&self) {
        if let Some(i) = &mut self.state.borrow_mut().import {
            let guess = i.sheets[i.sheet].guess().header.unwrap_or(0);
            i.mapping.header = self.ui.get_import_header().then_some(guess);
        }
        self.show_import();
    }

    fn import_mapping_changed(&self) {
        // Position 0 of each list is "(none)".
        let column = |i: i32| usize::try_from(i - 1).ok();
        if let Some(i) = &mut self.state.borrow_mut().import {
            i.mapping.title = column(self.ui.get_map_title());
            i.mapping.author = column(self.ui.get_map_author());
            i.mapping.year = column(self.ui.get_map_year());
            i.mapping.format = column(self.ui.get_map_format());
        }
        self.show_import();
    }

    /// Works out the preview again from the chosen sheet and columns.
    fn show_import(&self) {
        let state = &mut *self.state.borrow_mut();
        let (lang, ui) = (state.lang, &self.ui);
        let Some(import) = &mut state.import else { return };
        let sheet = &import.sheets[import.sheet];
        let m = &import.mapping;
        import.lines = sheet.analyse(m, &state.library, this_year());

        let mut columns: Vec<SharedString> = vec![lang.get("none").into()];
        columns.extend((0..sheet.width()).map(|c| sheet.column_name(c, m.header, lang).into()));
        ui.set_import_columns(model(columns));
        let position = |c: Option<usize>| c.map_or(0, |c| c as i32 + 1);
        ui.set_map_title(position(m.title));
        ui.set_map_author(position(m.author));
        ui.set_map_year(position(m.year));
        ui.set_map_format(position(m.format));
        ui.set_import_header(m.header.is_some());

        let new = import.lines.iter().filter(|l| matches!(l.outcome, Outcome::New { .. })).count();
        ui.set_import_summary(summary("import_summary", &import.lines, lang));
        ui.set_import_button(lang.fill("import_now", &[("n", &new.to_string())]).into());
        ui.set_import_possible(new > 0);
        let unknown = |l: &Line| matches!(l.outcome, Outcome::New { format_guessed: true, .. });
        ui.set_import_unknown(import.lines.iter().any(unknown));
        ui.set_import_rows(model(import.lines.iter().map(|l| import_row(l, lang)).collect()));
    }

    fn run_import(self: &Rc<Self>) {
        if self.save_import() {
            self.refresh();
        }
    }

    /// Adds the new books and shows the report. False if nothing was saved.
    fn save_import(&self) -> bool {
        let state = &mut *self.state.borrow_mut();
        let (lang, ui) = (state.lang, &self.ui);
        let Some(import) = &state.import else { return false };
        let books: Vec<Book> = import
            .lines
            .iter()
            .filter_map(|l| match &l.outcome {
                Outcome::New { book, .. } => Some(book.clone()),
                _ => None,
            })
            .collect();
        let safe = state.storage.backup_before_import(&state.library).is_ok();
        if !safe || state.library.add_many(&books).is_err() {
            ui.set_message(lang.get("save_error").into());
            return false;
        }
        let to_check: Vec<ImportRow> = import
            .lines
            .iter()
            .filter(|l| !matches!(l.outcome, Outcome::New { format_guessed: false, .. }))
            .map(|l| import_row(l, lang))
            .collect();
        ui.set_import_summary(summary("import_report", &import.lines, lang));
        ui.set_import_rows(model(to_check));
        ui.set_import_finished(true);
        ui.set_query(SharedString::new());
        state.import = None;
        true
    }

    fn choose_export(self: &Rc<Self>) {
        let app = self.clone();
        let name = format!("{} {}.xlsx", self.lang().get("export_file"), Local::now().format("%Y-%m-%d"));
        let dialog = self.file_dialog().set_file_name(name).save_file();
        let _ = slint::spawn_local(async move {
            if let Some(file) = dialog.await {
                app.export_to(file.path());
            }
        });
    }

    pub fn export_to(self: &Rc<Self>, path: &Path) {
        let lang = self.lang();
        let result = xlsx::write(path, &self.state.borrow().library, lang);
        match result {
            Ok(()) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                self.state.borrow_mut().deleted = None;
                self.show_toast(lang.fill("export_done", &[("file", &name)]), false);
            }
            Err(_) => self.ui.set_message(lang.get("export_error").into()),
        }
    }
}

fn book_row(g: &Group, lang: Lang) -> BookRow {
    let last = g.latest();
    let reading = |b: &Book| Reading {
        id: b.id as i32,
        label: format!("{} · {}", b.year, format_name(b.format, lang)).into(),
    };
    BookRow {
        title: last.title.as_str().into(),
        author: author_or_unknown(&last.author, lang),
        read: lang.read_in(&g.years()).into(),
        readings: model(g.readings.iter().map(reading).collect()),
        initial: initial(&last.title),
        hue: hue(&last.title),
        cover: slint::Image::default(),
        has_cover: false,
    }
}

fn window_size(saved: &str) -> Option<(f32, f32)> {
    let (width, height) = saved.split(' ').next()?.split_once('x')?;
    let size: (f32, f32) = (width.parse().ok()?, height.parse().ok()?);
    (size.0 >= 1.0 && size.1 >= 1.0).then_some(size)
}

/// The room for a window on the main screen, in pixels.
fn screen_size() -> (f32, f32) {
    #[link(name = "user32")]
    unsafe extern "system" {
        safe fn GetSystemMetrics(index: i32) -> i32;
    }
    const SM_CXMAXIMIZED: i32 = 61;
    const SM_CYMAXIMIZED: i32 = 62;
    (GetSystemMetrics(SM_CXMAXIMIZED) as f32, GetSystemMetrics(SM_CYMAXIMIZED) as f32)
}

/// How many books were looked up today, saved as "2026-12-21 14".
fn looked_up_today(library: &Library) -> usize {
    let saved = library.setting("lookups").unwrap_or_default();
    let today = Local::now().date_naive().to_string();
    saved.split_once(' ').filter(|(day, _)| *day == today).and_then(|(_, n)| n.parse().ok()).unwrap_or(0)
}

/// The colour of a drawn cover: always the same for the same title.
fn hue(title: &str) -> f32 {
    // FNV-1a hash.
    let hash = key(title).bytes().fold(0x811c_9dc5_u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
    (hash % 360) as f32
}

/// The first letter of the title, skipping signs such as "¿".
fn initial(title: &str) -> SharedString {
    title.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default().into()
}

fn tile(book: &Book, note: String, lang: Lang) -> Tile {
    Tile {
        id: book.id as i32,
        title: book.title.as_str().into(),
        author: author_or_unknown(&book.author, lang),
        note: note.into(),
        hue: hue(&book.title),
        cover: slint::Image::default(),
        has_cover: false,
    }
}

fn author_or_unknown(author: &str, lang: Lang) -> SharedString {
    if author.is_empty() { lang.get("unknown_author").into() } else { author.into() }
}

fn format_name(format: Format, lang: Lang) -> &'static str {
    lang.get(format.code())
}

fn summary(text: &str, lines: &[Line], lang: Lang) -> SharedString {
    let count = |f: fn(&Outcome) -> bool| lines.iter().filter(|l| f(&l.outcome)).count().to_string();
    let values = [
        ("new", &*count(|o| matches!(o, Outcome::New { .. }))),
        ("skipped", &*count(|o| matches!(o, Outcome::Duplicate))),
        ("bad", &*count(|o| matches!(o, Outcome::Bad(_)))),
    ];
    lang.fill(text, &values).into()
}

fn import_row(line: &Line, lang: Lang) -> ImportRow {
    let status = match line.outcome {
        Outcome::New { format_guessed: false, .. } => "import_new",
        Outcome::New { format_guessed: true, .. } => "format_guessed",
        Outcome::Duplicate => "import_duplicate",
        Outcome::Bad(Problem::NoTitle) => "bad_title",
        Outcome::Bad(Problem::NoYear) => "bad_year_missing",
        Outcome::Bad(Problem::BadYear) => "bad_year",
        Outcome::Bad(Problem::ManyYears) => "bad_year_many",
    };
    ImportRow {
        row: lang.fill("import_row", &[("n", &line.row.to_string())]).into(),
        title: line.title.as_str().into(),
        author: line.author.as_str().into(),
        year: line.year.as_str().into(),
        // What was understood; otherwise, what the file says.
        format: match &line.outcome {
            Outcome::New { book, format_guessed: false } => format_name(book.format, lang).into(),
            _ => line.format.as_str().into(),
        },
        status: lang.get(status).into(),
        ok: matches!(line.outcome, Outcome::New { .. }),
    }
}
