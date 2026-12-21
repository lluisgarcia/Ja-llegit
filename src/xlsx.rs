//! Importing from and exporting to Excel.

use crate::{
    i18n::Lang,
    library::{Book, Format, Library, MIN_YEAR},
    text::{key, search_key, tidy},
};
use calamine::{Data, Reader};
use std::{collections::HashSet, error::Error, io::Cursor, path::Path};

#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Empty,
    Text(String),
    Number(f64),
    /// A date; only its year matters here.
    Date(i32),
}

impl Cell {
    fn text(&self) -> String {
        match self {
            Cell::Empty => String::new(),
            Cell::Text(t) => tidy(t),
            // Titles such as 1984 are often stored as numbers.
            Cell::Number(n) => n.to_string(),
            Cell::Date(y) => y.to_string(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Sheet {
    pub name: String,
    /// Column number (0 = A) of the first cell of each row.
    pub first_column: usize,
    /// Row number as shown by Excel, and its cells.
    pub rows: Vec<(usize, Vec<Cell>)>,
}

/// Which column holds what, counted from the sheet's first column.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Mapping {
    pub title: Option<usize>,
    pub author: Option<usize>,
    pub year: Option<usize>,
    pub format: Option<usize>,
    /// Position in `rows` of the headings, if there are any.
    pub header: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    NoTitle,
    NoYear,
    BadYear,
    ManyYears,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    New { book: Book, format_guessed: bool },
    Duplicate,
    Bad(Problem),
}

#[derive(Debug, Clone)]
pub struct Line {
    pub row: usize,
    pub title: String,
    pub author: String,
    pub year: String,
    /// As written in the file.
    pub format: String,
    pub outcome: Outcome,
}

/// Reads every sheet that has something in it.
pub fn read(path: &Path) -> Result<Vec<Sheet>, Box<dyn Error>> {
    let bytes = std::fs::read(path)?;
    let mut book: calamine::Xlsx<_> = calamine::open_workbook_from_rs(Cursor::new(bytes))?;
    let mut sheets = Vec::new();
    for name in book.sheet_names() {
        // Chart sheets and the like cannot be read as cells.
        let Ok(range) = book.worksheet_range(&name) else { continue };
        let Some((top, left)) = range.start() else { continue };
        let rows: Vec<_> = range
            .rows()
            .enumerate()
            .map(|(i, r)| (top as usize + i + 1, r.iter().map(cell).collect::<Vec<_>>()))
            .filter(|(_, r)| r.iter().any(|c| *c != Cell::Empty))
            .collect();
        if !rows.is_empty() {
            sheets.push(Sheet { name, first_column: left as usize, rows });
        }
    }
    Ok(sheets)
}

fn cell(d: &Data) -> Cell {
    match d {
        Data::Int(n) => Cell::Number(*n as f64),
        Data::Float(n) => Cell::Number(*n),
        Data::DateTime(t) if t.is_datetime() => Cell::Date(t.to_ymd_hms_milli().0.into()),
        Data::Empty | Data::Error(_) => Cell::Empty,
        other => {
            let t = other.to_string();
            if t.trim().is_empty() { Cell::Empty } else { Cell::Text(t) }
        }
    }
}

// Headings recognised in English, Spanish and Catalan, already simplified.
const TITLES: &[&str] = &["title", "titulo", "titol", "book", "libro", "llibre"];
const AUTHORS: &[&str] =
    &["author", "autor", "autora", "writer", "escritor", "escritora", "escriptor", "escriptora"];
const YEARS: &[&str] = &["year", "ano", "any", "date", "fecha", "data"];
const FORMATS: &[&str] = &["format", "formato", "type", "tipo", "tipus", "suport", "soporte"];

fn heading_is(cell: &Cell, names: &[&str]) -> bool {
    matches!(cell, Cell::Text(t) if search_key(t).split(' ').any(|w| names.contains(&w)))
}

impl Sheet {
    pub fn width(&self) -> usize {
        self.rows.iter().map(|r| r.1.len()).max().unwrap_or(0)
    }

    /// The heading of a column, or "Column B" when there are no headings.
    pub fn column_name(&self, column: usize, header: Option<usize>, lang: Lang) -> String {
        let heading = header.and_then(|h| self.rows.get(h)?.1.get(column)).map(Cell::text);
        match heading {
            Some(h) if !h.is_empty() => h,
            _ => lang.fill("import_column", &[("letter", &letters(self.first_column + column))]),
        }
    }

    /// Finds the headings in the first rows, and the columns from them.
    pub fn guess(&self) -> Mapping {
        for (i, (_, row)) in self.rows.iter().enumerate().take(10) {
            let author = row.iter().position(|c| heading_is(c, AUTHORS));
            // A column already taken is skipped: "Book author" is no title.
            let find = |names: &[&str], taken: &[Option<usize>]| {
                (0..row.len()).find(|c| !taken.contains(&Some(*c)) && heading_is(&row[*c], names))
            };
            let year = find(YEARS, &[author]);
            let format = find(FORMATS, &[author, year]);
            let title = find(TITLES, &[author, year, format]);
            if title.is_some() && (author.is_some() || year.is_some()) {
                return Mapping { title, author, year, format, header: Some(i) };
            }
        }
        // No headings: assume the order title, author, year, format.
        let column = |c| (c < self.width()).then_some(c);
        Mapping { title: column(0), author: column(1), year: column(2), format: column(3), header: None }
    }

    /// Decides what would happen to every row. Nothing is saved.
    pub fn analyse(&self, m: &Mapping, library: &Library, this_year: i32) -> Vec<Line> {
        let mut known: HashSet<(String, String, i32)> =
            library.books().map(|b| (key(&b.title), key(&b.author), b.year)).collect();
        let mut lines = Vec::new();
        for (row, cells) in self.rows.iter().skip(m.header.map_or(0, |h| h + 1)) {
            let at = |c: Option<usize>| c.and_then(|c| cells.get(c)).unwrap_or(&Cell::Empty);
            let (title, author) = (at(m.title).text(), at(m.author).text());
            let year = read_year(at(m.year), this_year);
            let format = read_format(at(m.format));
            let outcome = match year {
                _ if title.is_empty() => Outcome::Bad(Problem::NoTitle),
                Err(p) => Outcome::Bad(p),
                // Also catches the same reading written twice in the file.
                Ok(y) if !known.insert((key(&title), key(&author), y)) => Outcome::Duplicate,
                Ok(y) => Outcome::New {
                    book: Book::new(&title, &author, y, format.unwrap_or(Format::Physical)),
                    format_guessed: format.is_none(),
                },
            };
            let year = year.map_or_else(|_| at(m.year).text(), |y| y.to_string());
            let format = at(m.format).text();
            lines.push(Line { row: *row, title, author, year, format, outcome });
        }
        lines
    }
}

/// 0 = A, 25 = Z, 26 = AA.
fn letters(mut n: usize) -> String {
    let mut s = String::new();
    loop {
        s.insert(0, (b'A' + (n % 26) as u8) as char);
        if n < 26 {
            return s;
        }
        n = n / 26 - 1;
    }
}

/// Accepts 2019, "2019", a real date, or text with one year in it.
fn read_year(cell: &Cell, this_year: i32) -> Result<i32, Problem> {
    let valid = |y: i32| (MIN_YEAR..=this_year).contains(&y);
    match cell {
        Cell::Empty => Err(Problem::NoYear),
        Cell::Date(y) if valid(*y) => Ok(*y),
        Cell::Number(n) if n.fract() == 0.0 && valid(*n as i32) => Ok(*n as i32),
        Cell::Text(t) => {
            let mut years: Vec<i32> = t
                .split(|c: char| !c.is_ascii_digit())
                .filter(|p| p.len() == 4)
                .filter_map(|p| p.parse().ok())
                .filter(|y| valid(*y))
                .collect();
            years.dedup();
            match years[..] {
                [y] => Ok(y),
                [] => Err(Problem::BadYear),
                _ => Err(Problem::ManyYears),
            }
        }
        _ => Err(Problem::BadYear),
    }
}

/// `None` when something is written but not understood. Empty means physical.
fn read_format(cell: &Cell) -> Option<Format> {
    const DIGITAL: &[&str] = &[
        "digital", "ebook", "ebooks", "kindle", "kobo", "epub", "pdf", "electronic", "electronica", "electronico",
    ];
    // "Paper" is Catalan for paper. An academic paper is not a format: "article"
    // or "treball de recerca" are left for the user to decide.
    const PHYSICAL: &[&str] = &[
        "physical", "fisico", "fisica", "fisic", "paper", "papel", "paperback", "hardback", "hardcover", "printed",
        "impreso", "impres", "tapa", "bolsillo", "butxaca", "book", "libro", "llibre",
    ];
    let text = search_key(&cell.text());
    let has = |list: &[&str]| text.split(' ').any(|w| list.contains(&w));
    match text.as_str() {
        "" | "p" | "f" => return Some(Format::Physical),
        "d" | "e" | "e book" | "e books" => return Some(Format::Digital),
        "a" => return Some(Format::Audio),
        _ => {}
    }
    // From the most to the least precise: an "audio llibre" is also a "llibre",
    // and so is a "llibre digital".
    if text.split(' ').any(|w| w.starts_with("audio") || w == "audible" || w == "mp3") {
        Some(Format::Audio)
    } else if has(DIGITAL) {
        Some(Format::Digital)
    } else if has(PHYSICAL) {
        Some(Format::Physical)
    } else {
        None
    }
}

/// Writes the whole list, ordered by year and author, ready to import again.
pub fn write(path: &Path, library: &Library, lang: Lang) -> Result<(), Box<dyn Error>> {
    use rust_xlsxwriter::{Format as Style, Workbook};
    let mut books: Vec<&Book> = library.books().collect();
    books.sort_by_cached_key(|b| (b.year, key(&b.author), key(&b.title)));

    let mut file = Workbook::new();
    let sheet = file.add_worksheet();
    let bold = Style::new().set_bold();
    let columns = [("title", 45), ("author", 30), ("year_read", 12), ("format", 12)];
    for (c, (name, width)) in (0u16..).zip(columns) {
        sheet.write_string_with_format(0, c, lang.get(name), &bold)?;
        sheet.set_column_width(c, width)?;
    }
    for (r, b) in (1u32..).zip(&books) {
        // Always as text, so that a title starting with "=" is not a formula.
        sheet.write_string(r, 0, &b.title)?;
        sheet.write_string(r, 1, &b.author)?;
        sheet.write_number(r, 2, b.year)?;
        sheet.write_string(r, 3, lang.get(b.format.code()))?;
    }
    sheet.set_freeze_panes(1, 0)?;
    sheet.autofilter(0, 0, books.len() as u32, 3)?;

    // Written beside the target first: a failure never spoils an older export.
    let part = path.with_extension("xlsx.part");
    file.save(&part)?;
    if let Err(e) = std::fs::rename(&part, path) {
        let _ = std::fs::remove_file(&part);
        return Err(e.into());
    }
    Ok(())
}
