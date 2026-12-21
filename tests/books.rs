//! Import, search, accents, re-reads and safety. All books are invented.

use chrono::NaiveDate;
use ja_llegit::{
    covers::{self, FetchError, Job, Wanted},
    i18n::{LANGUAGES, Lang},
    library::{Book, Format, Library},
    storage::{self, StartError},
    text::{key, search_key},
    xlsx::{self, Cell, Mapping, Outcome, Sheet},
};
use std::{
    fs,
    path::PathBuf,
    sync::mpsc::{Receiver, channel},
    time::Duration,
};

const PAPER: Format = Format::Physical;

fn book(title: &str, author: &str, year: i32) -> Book {
    Book::new(title, author, year, PAPER)
}

fn library(books: &[(&str, &str, i32)]) -> Library {
    let mut l = Library::in_memory().unwrap();
    for (t, a, y) in books {
        l.add(&book(t, a, *y)).unwrap();
    }
    l
}

fn titles(l: &Library, query: &str) -> Vec<String> {
    l.search(query).iter().map(|g| g.latest().title.clone()).collect()
}

/// A new, empty folder for one test.
fn folder(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

// ----- Accents and search -----

#[test]
fn keys_ignore_case_accents_and_spaces() {
    assert_eq!(key("  El   CAMÍ d'Àngela "), "el cami d'angela");
    assert_eq!(key("Muñoz Güell Çelik"), "munoz guell celik");
    // The same accent, stored as one character or as two.
    assert_eq!(key("caf\u{e9}"), key("cafe\u{301}"));
    // Both ways of writing the Catalan "l·l".
    assert_eq!(key("co\u{140}lecció"), key("col·lecció"));
    assert_ne!(key("Lluna 1"), key("Lluna 2"));
}

#[test]
fn search_is_partial_and_ignores_accents_and_case() {
    let l = library(&[
        ("La col·lecció d'estius", "Àngela Puigverd", 2020),
        ("El jardín de los relojes", "Íñigo Valdeón", 2021),
        ("Paper Lighthouses", "J.R. Merrowby", 2022),
    ]);
    for q in ["COLLEC", "col·lecció", "col.leccio", "estius", "puigv", "ANGELA", "angela estius"] {
        assert_eq!(titles(&l, q), ["La col·lecció d'estius"], "{q}");
    }
    for q in ["jardin", "JARDÍN", "inigo", "relo  jard"] {
        assert_eq!(titles(&l, q), ["El jardín de los relojes"], "{q}");
    }
    assert_eq!(titles(&l, "jr merr"), ["Paper Lighthouses"]);
    assert!(titles(&l, "zebra").is_empty());
    assert!(titles(&l, "???").is_empty());
    assert_eq!(titles(&l, "  ").len(), 3);
}

#[test]
fn loose_search_never_makes_duplicates() {
    // Search ignores punctuation; the definition of a duplicate does not.
    assert_eq!(search_key("Mar-i-cel!"), "mar i cel");
    let l = library(&[("Mar i cel blau", "Pol Riudor", 2020)]);
    assert!(l.find_duplicate(&book("Mar-i-cel blau", "Pol Riudor", 2020)).is_none());
}

// ----- Duplicates and re-reads -----

#[test]
fn duplicate_is_same_title_author_and_year() {
    let l = library(&[("El camí de sal", "Àngela Puigverd", 2019)]);
    let dup = |t, a, y| l.find_duplicate(&book(t, a, y)).is_some();
    assert!(dup("  EL  CAMI de sal", "angela puigverd", 2019));
    assert!(!dup("El camí de sal", "Àngela Puigverd", 2024));
    assert!(!dup("El camí de sal", "Pol Riudor", 2019));
    // Another format in the same year is still the same reading.
    let digital = Book::new("El camí de sal", "Àngela Puigverd", 2019, Format::Digital);
    assert!(l.find_duplicate(&digital).is_some());
    // A book being edited is not its own duplicate.
    let own = l.books().next().unwrap();
    assert!(l.find_duplicate(own).is_none());
}

#[test]
fn rereads_are_kept_and_shown_together() {
    let l = library(&[
        ("El camí de sal", "Àngela Puigverd", 2024),
        ("Una altra història", "Pol Riudor", 2020),
        ("EL CAMÍ DE SAL", "Angela Puigverd", 2019),
    ]);
    let found = l.search("cami");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].years(), [2019, 2024]);
    assert_eq!(Lang::new("en").read_in(&found[0].years()), "Read in 2019 and 2024");
    assert_eq!(Lang::new("en").read_in(&[2015, 2019, 2024]), "Read in 2015, 2019 and 2024");
    assert_eq!(l.other_years(&book("el cami de sal", "Àngela Puigverd", 2026)), [2019, 2024]);
    // Most recently read first.
    assert_eq!(titles(&l, ""), ["El camí de sal", "Una altra història"]);
}

#[test]
fn edit_delete_and_undo() {
    let dir = folder("edit");
    let path = dir.join("library.db");
    let mut l = Library::open(&path).unwrap();
    let id = l.add(&book("Vent de llevant", "Pol Riudor", 2020)).unwrap();
    let mut b = l.get(id).unwrap().clone();
    b.title = "Vent de ponent".into();
    b.format = Format::Digital;
    l.update(&b).unwrap();
    assert!(titles(&l, "llevant").is_empty());

    let removed = l.delete(id).unwrap().unwrap();
    assert!(l.is_empty());
    l.add(&removed).unwrap();
    drop(l);
    // Everything, including the id, survives closing the app.
    let l = Library::open(&path).unwrap();
    assert_eq!(l.books().collect::<Vec<_>>(), [&b]);
}

#[test]
fn years_and_authors_are_counted() {
    let l = library(&[
        ("El camí de sal", "Àngela Puigverd", 2024),
        ("El camí de sal", "Angela Puigverd", 2019),
        ("Zones d'ombra", "Àngela Puigverd", 2024),
        ("Nit de fars", "Pol Riudor", 2024),
        ("Anònim", "", 2019),
        ("Élitros", "Élia Bonmatí", 2019),
    ]);
    assert_eq!(l.years(), [(2024, 3), (2019, 3)]);
    let in_2019: Vec<_> = l.in_year(2019).iter().map(|b| b.title.as_str()).collect();
    assert_eq!(in_2019, ["Anònim", "El camí de sal", "Élitros"]);

    // A re-read counts once for its author, and accents do not split authors.
    let authors: Vec<_> = l.authors().into_iter().map(|a| (a.name, a.books)).collect();
    let expected = [("Àngela Puigverd", 2), ("Élia Bonmatí", 1), ("Pol Riudor", 1), ("", 1)];
    assert_eq!(authors, expected.map(|(n, c)| (n.to_string(), c)));
    let books = l.by_author("angela puigverd");
    assert_eq!(books.len(), 2);
    assert_eq!(books[0].years(), [2019, 2024]);
}

#[test]
fn every_language_fills_in_the_same_words() {
    let words = |text: &str| {
        let mut w: Vec<String> =
            text.split('{').skip(1).map(|p| p.split('}').next().unwrap().to_string()).collect();
        w.sort();
        w
    };
    let english = LANGUAGES.iter().find(|l| l.0 == "en").unwrap().1;
    for (code, texts) in LANGUAGES {
        for (a, b) in english.iter().zip(*texts) {
            assert_eq!(a.0, b.0);
            assert_eq!(words(a.1), words(b.1), "{code}: {}", a.0);
            assert!(!b.1.trim().is_empty(), "{code}: {}", a.0);
        }
    }
    assert_eq!(Lang::new("ca").read_in(&[2019, 2024]), "Llegit el 2019 i el 2024");
    assert_eq!(Lang::new("es").read_in(&[2015, 2019, 2024]), "Leído en 2015, 2019 y 2024");
    assert_eq!(Lang::new("xx").code, "en");
}

#[test]
fn a_list_exported_in_any_language_can_be_imported() {
    let path = folder("languages").join("out.xlsx");
    let mut l = library(&[("El camí de sal", "Àngela Puigverd", 2019)]);
    l.add(&Book::new("Nit de fars", "Pol Riudor", 2022, Format::Digital)).unwrap();
    l.add(&Book::new("Vent de llevant", "Pol Riudor", 2023, Format::Audio)).unwrap();
    for (code, _) in LANGUAGES {
        xlsx::write(&path, &l, Lang::new(code)).unwrap();
        let sheet = &xlsx::read(&path).unwrap()[0];
        let formats: Vec<_> = sheet
            .analyse(&sheet.guess(), &library(&[]), 2026)
            .into_iter()
            .map(|line| match line.outcome {
                Outcome::New { book, format_guessed: false } => book.format,
                other => panic!("{code}: {other:?}"),
            })
            .collect();
        assert_eq!(formats, Format::ALL, "{code}");
    }
}

#[test]
fn text_with_braces_is_left_alone() {
    let text = Lang::new("en").fill("saved", &[("title", "A {year} apart")]);
    assert_eq!(text, "“A {year} apart” was saved.");
}

// ----- Excel -----

fn text(s: &str) -> Cell {
    Cell::Text(s.into())
}

#[test]
fn import_sorts_rows_into_new_skipped_and_bad() {
    let l = library(&[("El camí de sal", "Àngela Puigverd", 2019)]);
    let row = |t: &str, a: &str, y: Cell, f: &str| vec![text(t), text(a), y, text(f)];
    let n = Cell::Number;
    let rows = [
        row("Títol", "Autora", text("Any de lectura"), "Format"),
        row("EL CAMI DE SAL ", "angela puigverd", n(2019.0), ""), // duplicate of the list
        row("El camí de sal", "Àngela Puigverd", n(2024.0), "e-book"), // re-read
        row("Nit de fars", "Pol Riudor", text("març del 2021"), "Kindle"),
        row("Nit de Fars", "Pol  Riudor", n(2021.0), "paper"), // duplicate within the file
        row("Date", "Pol Riudor", Cell::Date(2022), "Libro"),
        row("", "Pol Riudor", n(2021.0), ""),
        row("Sense any", "Pol Riudor", Cell::Empty, ""),
        row("Any estrany", "Pol Riudor", text("fa temps"), ""),
        row("Futur", "Pol Riudor", n(2999.0), ""),
        row("Dos anys", "Pol Riudor", text("2019 i 2024"), ""),
        row("Format estrany", "", n(2020.0), "pergamí"),
    ];
    let rows = rows.into_iter().enumerate().map(|(i, r)| (i + 1, r)).collect();
    let sheet = Sheet { name: "Llibres".into(), first_column: 0, rows };
    let m = sheet.guess();
    assert_eq!(m, Mapping { title: Some(0), author: Some(1), year: Some(2), format: Some(3), header: Some(0) });

    let lines = sheet.analyse(&m, &l, 2026);
    let short: Vec<_> = lines
        .iter()
        .map(|line| match &line.outcome {
            Outcome::New { book, format_guessed } => {
                format!("{} new {} {:?} {}", line.row, book.year, book.format, format_guessed)
            }
            Outcome::Duplicate => format!("{} skipped", line.row),
            Outcome::Bad(p) => format!("{} {p:?}", line.row),
        })
        .collect();
    assert_eq!(
        short,
        [
            "2 skipped",
            "3 new 2024 Digital false",
            "4 new 2021 Digital false",
            "5 skipped",
            "6 new 2022 Physical false",
            "7 NoTitle",
            "8 NoYear",
            "9 BadYear",
            "10 BadYear",
            "11 ManyYears",
            "12 new 2020 Physical true",
        ]
    );
}

#[test]
fn formats_are_understood_in_three_languages() {
    let cases = [
        (Some(Format::Physical), "físic|FISIC|paper|Paper|en paper|físico|Papel|physical|tapa dura|llibre|libro|P|"),
        (Some(Format::Digital), "digital|DIGITAL |e-book|eBook|Kindle|llibre digital|libro electrónico|D"),
        (Some(Format::Audio), "audio|Àudio|AUDIO|audiolibro|audio libro|audiollibre|àudio llibre|audiobook|A"),
        // Kinds of text, not formats: shown to the user as not understood.
        (None, "article|artículo|treball de recerca|trabajo de investigación|pergamí"),
    ];
    for (format, names) in cases {
        for name in names.split('|') {
            let rows = vec![(1, vec![text("Nit de fars"), text("Pol Riudor"), Cell::Number(2021.0), text(name)])];
            let sheet = Sheet { name: String::new(), first_column: 0, rows };
            let line = sheet.analyse(&sheet.guess(), &library(&[]), 2026).remove(0);
            let Outcome::New { book, format_guessed } = line.outcome else { panic!("{name}") };
            assert_eq!((!format_guessed).then_some(book.format), format, "{name}");
            assert_eq!(line.format, name.trim());
        }
    }
}

#[test]
fn import_guesses_columns() {
    let sheet = |rows: Vec<Vec<Cell>>| Sheet {
        name: String::new(),
        first_column: 1,
        rows: rows.into_iter().enumerate().map(|(i, r)| (i + 1, r)).collect(),
    };
    // A note above the headings, columns in another order, Spanish.
    let s = sheet(vec![
        vec![text("Mis lecturas")],
        vec![text("Año"), text("Autor del libro"), text("Título del libro"), text("Notas")],
        vec![Cell::Number(2020.0), text("Íñigo Valdeón"), Cell::Number(1984.0), Cell::Empty],
    ]);
    let m = s.guess();
    assert_eq!(m, Mapping { title: Some(2), author: Some(1), year: Some(0), format: None, header: Some(1) });
    let lines = s.analyse(&m, &library(&[]), 2026);
    assert_eq!((lines.len(), lines[0].title.as_str()), (1, "1984"));

    // No headings at all.
    let s = sheet(vec![vec![text("Nit de fars"), text("Pol Riudor"), Cell::Number(2021.0)]]);
    let m = s.guess();
    assert_eq!(m, Mapping { title: Some(0), author: Some(1), year: Some(2), format: None, header: None });
    assert_eq!(s.column_name(0, None, Lang::new("en")), "Column B");
    assert!(matches!(s.analyse(&m, &library(&[]), 2026)[0].outcome, Outcome::New { .. }));
}

#[test]
fn real_excel_file_with_dates_and_blank_rows() {
    use rust_xlsxwriter::{ExcelDateTime, Format as Style, Workbook};
    let path = folder("excel").join("list.xlsx");
    let mut file = Workbook::new();
    let sheet = file.add_worksheet();
    for (c, name) in ["Title", "Author", "Finished on (date)"].iter().enumerate() {
        sheet.write(2, c as u16 + 1, *name).unwrap();
    }
    sheet.write(4, 1, "Paper Lighthouses").unwrap();
    sheet.write(4, 2, "J.R. Merrowby").unwrap();
    let date = ExcelDateTime::from_ymd(2018, 5, 3).unwrap();
    sheet.write_with_format(4, 3, &date, &Style::new().set_num_format("dd/mm/yyyy")).unwrap();
    file.save(&path).unwrap();

    let sheets = xlsx::read(&path).unwrap();
    let lines = sheets[0].analyse(&sheets[0].guess(), &library(&[]), 2026);
    assert_eq!(lines.len(), 1);
    assert_eq!((lines[0].row, lines[0].year.as_str()), (5, "2018"));
    assert!(matches!(lines[0].outcome, Outcome::New { .. }));
    assert!(xlsx::read(&path.with_file_name("missing.xlsx")).is_err());
}

#[test]
fn export_and_import_give_the_same_list() {
    let dir = folder("export");
    let mut l = library(&[
        ("=SUM(1,2) i altres contes", "Pol Riudor", 2020),
        ("El camí de sal", "Àngela Puigverd", 2019),
        ("El camí de sal", "Àngela Puigverd", 2024),
        ("Anònim", "", 2021),
    ]);
    l.add(&Book::new("Nit de fars", "Pol Riudor", 2022, Format::Digital)).unwrap();
    let path = dir.join("out.xlsx");
    xlsx::write(&path, &l, Lang::new("en")).unwrap();
    // Exporting again replaces the file and leaves nothing else behind.
    xlsx::write(&path, &l, Lang::new("en")).unwrap();
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);

    let sheet = &xlsx::read(&path).unwrap()[0];
    let mut copy = Library::in_memory().unwrap();
    let new: Vec<Book> = sheet
        .analyse(&sheet.guess(), &copy, 2026)
        .into_iter()
        .map(|line| match line.outcome {
            Outcome::New { book, format_guessed: false } => book,
            other => panic!("{other:?}"),
        })
        .collect();
    copy.add_many(&new).unwrap();
    let plain = |l: &Library| {
        let mut v: Vec<_> =
            l.books().map(|b| (b.title.clone(), b.author.clone(), b.year, b.format.eq(&PAPER))).collect();
        v.sort();
        v
    };
    assert_eq!(plain(&copy), plain(&l));
    // Importing the same file twice adds nothing.
    let again = sheet.analyse(&sheet.guess(), &copy, 2026);
    assert!(again.iter().all(|line| line.outcome == Outcome::Duplicate));
}

// ----- Covers -----

fn wanted(title: &str, author: &str) -> Wanted {
    Wanted { title: title.into(), author: author.into() }
}

fn picture() -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(900, 1200, image::Rgb([200, 60, 90]))
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

type Report = (String, Option<String>);

/// Runs a job against invented answers; gives the reports and the addresses asked.
fn find(
    name: &str,
    books: Vec<Wanted>,
    budget: usize,
    answer: impl Fn(&str) -> Result<Vec<u8>, FetchError> + Send + 'static,
) -> (Vec<Report>, Vec<String>) {
    let (asked, addresses) = channel();
    let (report, reports): (_, Receiver<Report>) = channel();
    let fetch = Box::new(move |url: &str| {
        asked.send(url.to_string()).unwrap();
        answer(url)
    });
    let jobs = covers::start(folder(name), fetch, Duration::ZERO, move |w, file| {
        report.send((w.title.clone(), file)).unwrap();
    });
    jobs.send(Job { books, budget }).unwrap();
    // The thread ends, and closes both channels, when there are no more jobs.
    drop(jobs);
    (reports.iter().collect(), addresses.iter().collect())
}

fn doc(title: &str, author: &str, cover: i64) -> String {
    format!(r#"{{"title":"{title}","author_name":["{author}"],"cover_i":{cover}}}"#)
}

fn docs(list: &[String]) -> Result<Vec<u8>, FetchError> {
    Ok(format!(r#"{{"docs":[{}]}}"#, list.join(",")).into_bytes())
}

#[test]
fn the_best_cover_is_chosen() {
    let answers = |list: &[String]| covers::read_answer(&docs(list).unwrap());
    let list = answers(&[
        doc("El cami de sal", "Someone Else", 1),
        doc("The Salt Road", "Angela Puigverd", 2),
        doc("El Camí de Sal", "Àngela Puigverd i Roca", 3),
        r#"{"title":"El camí de sal","author_name":["Àngela Puigverd"]}"#.into(),
    ]);
    assert_eq!(covers::best(&list, "el cami de sal", "angela puigverd"), Some(3));
    // A translation is better than nothing, but only by the same author.
    assert_eq!(covers::best(&list, "der salzweg", "angela puigverd"), Some(2));
    assert_eq!(covers::best(&list, "el cami de sal", "pol riudor"), None);
    // Without author, only the same title is good enough.
    assert_eq!(covers::best(&list, "el cami de sal", ""), Some(1));
    assert_eq!(covers::best(&list, "un altre", ""), None);
    assert!(covers::read_answer(b"<html>busy</html>").is_empty());
}

#[test]
fn covers_are_found_saved_small_and_not_asked_twice() {
    let books = vec![
        wanted("El camí de sal", "Àngela Puigverd"),
        wanted("Zones d'ombra", "Àngela Puigverd"),
        wanted("Nit de fars", "Pol Riudor"),
        wanted("Nit de fars", "Pol Riudor"),
    ];
    let (reports, asked) = find("covers-found", books, 100, |url| {
        if url.contains("covers.openlibrary.org") {
            Ok(picture())
        } else if url.contains("riudor") {
            docs(&[])
        } else {
            docs(&[doc("El cami de sal", "Àngela Puigverd", 7), doc("Zones d’ombra", "Àngela Puigverd", 8)])
        }
    });
    let cover = |n: i32| Some(format!("openlibrary-{n}.jpg"));
    assert_eq!(
        reports,
        [("El camí de sal".into(), cover(7)), ("Zones d'ombra".into(), cover(8)), ("Nit de fars".into(), None)]
    );
    // One search for both books of the same author, and two pictures; then one
    // search for the repeated book.
    assert_eq!(asked.len(), 4, "{asked:#?}");
    assert!(asked[0].contains("q=author:(angela+puigverd)&"), "{}", asked[0]);
    assert!(asked[3].contains("q=title:(nit+de+fars)+AND+author:(pol+riudor)&"), "{}", asked[3]);
    let saved = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("covers-found/openlibrary-7.jpg");
    assert_eq!(image::image_dimensions(saved).unwrap(), (400, 533));
}

#[test]
fn cover_search_stops_when_offline_refused_or_over_the_limit() {
    for error in [FetchError::Offline, FetchError::Refused] {
        let books = (0..5).map(|i| wanted(&format!("Llibre {i}"), "")).collect();
        let (reports, asked) = find("covers-stop", books, 100, move |_| Err(error));
        // Nothing is reported, so the books are tried again another time.
        assert_eq!((reports.len(), asked.len()), (0, 1));
    }
    let books = (0..5).map(|i| wanted(&format!("Llibre {i}"), "")).collect();
    let (reports, _) = find("covers-limit", books, 2, |_| docs(&[]));
    assert_eq!(reports.len(), 2);
}

#[test]
fn covers_are_remembered_and_shared_by_all_readings() {
    let dir = folder("covers-kept");
    let path = dir.join("library.db");
    let day = |s: &str| s.parse::<NaiveDate>().unwrap();
    let mut l = Library::open(&path).unwrap();
    let id = l.add(&book("El camí de sal", "Àngela Puigverd", 2019)).unwrap();
    let first = l.get(id).unwrap().clone();
    assert!(l.needs_cover(&first, day("2026-01-01")));

    l.set_found_cover("El camí de sal", "Àngela Puigverd", None, day("2026-01-01")).unwrap();
    assert!(!l.needs_cover(&first, day("2026-02-01")), "not asked again soon");
    assert!(l.needs_cover(&first, day("2026-04-01")), "but tried again later");

    l.set_found_cover("El camí de sal", "Àngela Puigverd", Some("a.jpg".into()), day("2026-04-01")).unwrap();
    drop(l);
    let mut l = Library::open(&path).unwrap();
    assert_eq!(l.cover_file(&first), Some("a.jpg"));
    assert!(!l.needs_cover(&first, day("2030-01-01")));

    // An image chosen by the user wins, also for readings added later.
    l.choose_cover(&first, Some("mine.jpg")).unwrap();
    let id = l.add(&book("EL CAMI DE SAL", "angela puigverd", 2024)).unwrap();
    assert_eq!(l.cover_file(l.get(id).unwrap()), Some("mine.jpg"));
    // "" is the drawn cover; `None` goes back to the one found.
    l.choose_cover(&first, Some("")).unwrap();
    assert_eq!(l.cover_file(l.get(id).unwrap()), None);
    assert!(!l.needs_cover(l.get(id).unwrap(), day("2030-01-01")));
    l.choose_cover(&first, None).unwrap();
    assert_eq!(l.cover_file(l.get(id).unwrap()), Some("a.jpg"));
}

#[test]
fn list_from_the_first_version_is_upgraded() {
    let dir = folder("upgrade");
    let path = dir.join("library.db");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch(
        "CREATE TABLE books (id INTEGER PRIMARY KEY AUTOINCREMENT, title TEXT NOT NULL, author TEXT NOT NULL,
             year INTEGER NOT NULL, format TEXT NOT NULL CHECK (format IN ('physical', 'digital')), cover TEXT);
         CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         INSERT INTO books (title, author, year, format) VALUES ('Nit de fars', 'Pol Riudor', 2022, 'digital');
         PRAGMA user_version = 1;",
    )
    .unwrap();
    drop(db);
    let mut l = storage::start(&dir).unwrap().library;
    let old = l.books().next().unwrap().clone();
    assert_eq!((l.len(), old.id, old.year, old.format), (1, 1, 2022, Format::Digital));
    l.add(&Book::new("Vent de llevant", "Pol Riudor", 2023, Format::Audio)).unwrap();
    // The list is kept as it was, once.
    assert_eq!(backups(&dir).len(), 1);
    drop(l);
    assert_eq!(storage::start(&dir).unwrap().library.len(), 2);
    assert_eq!(backups(&dir).iter().filter(|n| n.starts_with("before-upgrade-")).count(), 1);
    let mut l = Library::open(&path).unwrap();
    l.set_found_cover("Nit de fars", "Pol Riudor", None, NaiveDate::default()).unwrap();
}

#[test]
fn a_chosen_file_that_is_no_image_is_refused() {
    let dir = folder("choose");
    fs::write(dir.join("notes.jpg"), "not an image").unwrap();
    assert!(covers::import(&dir.join("covers"), &dir.join("notes.jpg")).is_err());
    fs::write(dir.join("photo.png"), picture()).unwrap();
    let name = covers::import(&dir.join("covers"), &dir.join("photo.png")).unwrap();
    assert!(dir.join("covers").join(name).exists());
    assert!(dir.join("photo.png").exists());
}

/// Asks the real Open Library; run by hand: `cargo test real_open -- --ignored`
#[test]
#[ignore = "needs internet"]
fn real_open_library() {
    let dir = folder("covers-real");
    let (report, reports) = channel();
    let jobs = covers::start(dir.clone(), covers::internet(), covers::PAUSE, move |w, file| {
        report.send((w.title.clone(), file)).unwrap();
    });
    let books = vec![wanted("La plaça del Diamant", "Mercè Rodoreda"), wanted("Orgullo y prejuicio", "Jane Austen")];
    jobs.send(Job { books, budget: 5 }).unwrap();
    drop(jobs);
    let found: Vec<(String, Option<String>)> = reports.iter().collect();
    println!("{found:?}");
    assert_eq!(found.len(), 2);
    assert!(found.iter().all(|(_, file)| dir.join(file.as_ref().unwrap()).exists()));
}

// ----- Safety -----

fn backups(dir: &std::path::Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir.join("backups"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    v.sort();
    v
}

#[test]
fn backups_rotate() {
    let dir = folder("rotate");
    let mut s = storage::start(&dir).unwrap();
    let first = NaiveDate::from_ymd_opt(2025, 1, 1).unwrap();
    s.storage.daily_backup(&s.library, first).unwrap();
    assert!(backups(&dir).is_empty(), "an empty list is not worth a backup");

    s.library.add(&book("Nit de fars", "Pol Riudor", 2022)).unwrap();
    // Older copies, made quickly: only names matter for the rotation.
    for day in first.iter_days().take(500).filter(|d| *d != first) {
        fs::write(dir.join("backups").join(format!("library-{day}.db")), "x").unwrap();
    }
    s.storage.daily_backup(&s.library, NaiveDate::from_ymd_opt(2026, 6, 1).unwrap()).unwrap();
    let left = backups(&dir);
    // The last ten copies (June and May), and the newest of ten earlier months.
    assert_eq!(left.len(), 10 + 10, "{left:?}");
    assert_eq!(left.last().unwrap(), "library-2026-06-01.db");
    assert!(left.contains(&"library-2025-12-31.db".to_string()));
}

#[test]
fn damaged_database_is_replaced_by_the_newest_good_backup() {
    let dir = folder("damaged");
    {
        let mut s = storage::start(&dir).unwrap();
        s.library.add(&book("Nit de fars", "Pol Riudor", 2022)).unwrap();
        s.storage.daily_backup(&s.library, NaiveDate::from_ymd_opt(2026, 1, 1).unwrap()).unwrap();
    }
    fs::write(dir.join("backups/library-2026-01-02.db"), "not a database at all").unwrap();
    fs::write(dir.join("library.db"), "garbage ".repeat(1000)).unwrap();
    let s = storage::start(&dir).unwrap();
    assert_eq!(s.recovered.as_deref(), Some("library-2026-01-01.db"));
    assert_eq!(s.library.len(), 1);
    // The damaged file is kept, never deleted.
    let kept = fs::read_dir(&dir)
        .unwrap()
        .any(|e| e.unwrap().file_name().to_string_lossy().starts_with("damaged-"));
    assert!(kept);
}

#[test]
fn damaged_database_without_backup_is_left_untouched() {
    let dir = folder("no-backup");
    let garbage = "garbage ".repeat(1000);
    fs::write(dir.join("library.db"), &garbage).unwrap();
    assert!(matches!(storage::start(&dir), Err(StartError::Damaged(_))));
    assert_eq!(fs::read_to_string(dir.join("library.db")).unwrap(), garbage);
}

#[test]
fn only_one_copy_runs_at_a_time() {
    let dir = folder("lock");
    let first = storage::start(&dir).unwrap();
    assert!(matches!(storage::start(&dir), Err(StartError::AlreadyRunning)));
    drop(first);
    assert!(storage::start(&dir).is_ok());
}

#[test]
fn list_from_a_newer_version_is_refused() {
    let dir = folder("newer");
    drop(storage::start(&dir).unwrap());
    let db = rusqlite::Connection::open(dir.join("library.db")).unwrap();
    db.pragma_update(None, "user_version", 99).unwrap();
    drop(db);
    assert!(matches!(storage::start(&dir), Err(StartError::Newer)));
}

#[test]
fn three_thousand_books_search_quickly() {
    let mut l = Library::in_memory().unwrap();
    let books: Vec<Book> = (0..3000)
        .map(|i| book(&format!("Història número {i}"), &format!("Autora Inventada {}", i % 400), 1970 + i % 55))
        .collect();
    l.add_many(&books).unwrap();
    let start = std::time::Instant::now();
    assert_eq!(l.search("historia numero 2999").len(), 1);
    assert_eq!(l.search("").len(), 3000);
    // Generous, for slow machines and unoptimised builds.
    assert!(start.elapsed().as_millis() < 500, "{:?}", start.elapsed());
}

#[test]
fn starts_in_english_and_keeps_the_chosen_language() {
    let dir = folder("language");
    assert_eq!(storage::language(&dir).code, "en", "before the first start");
    let started = storage::start(&dir).unwrap();
    assert_eq!(storage::language(&dir).code, "en", "a new list");
    started.library.set_setting("language", "ca").unwrap();
    assert_eq!(storage::language(&dir).code, "ca", "while the app is open");
    drop(started);
    let started = storage::start(&dir).unwrap();
    assert_eq!(started.library.setting("language").as_deref(), Some("ca"));
    assert_eq!(storage::language(&dir).code, "ca", "after opening it again");
}
