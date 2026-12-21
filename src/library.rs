//! The list of books: kept in SQLite, with a copy in memory for searching.

use crate::text::{key, search_key, tidy};
use chrono::NaiveDate;
use rusqlite::{Connection, params};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
};

pub const MIN_YEAR: i32 = 1900;
pub const SCHEMA_VERSION: i32 = 3;
/// A book without cover is looked up again after this many days.
const RETRY_DAYS: i64 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Physical,
    Digital,
    Audio,
}

impl Format {
    /// In the order shown in the editor.
    pub const ALL: [Format; 3] = [Format::Physical, Format::Digital, Format::Audio];

    /// The name in the database, and of its text in the language files.
    pub fn code(self) -> &'static str {
        match self {
            Format::Physical => "physical",
            Format::Digital => "digital",
            Format::Audio => "audio",
        }
    }
}

/// One reading of one book. A re-read is another `Book` with another year.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Book {
    pub id: i64,
    pub title: String,
    pub author: String,
    pub year: i32,
    pub format: Format,
    /// `None`: found automatically. `""`: the drawn one, by choice of the user.
    /// Otherwise the file of an image chosen by the user.
    pub cover: Option<String>,
}

impl Book {
    pub fn new(title: &str, author: &str, year: i32, format: Format) -> Self {
        Book { id: 0, title: tidy(title), author: tidy(author), year, format, cover: None }
    }

    fn same_book(&self) -> (String, String) {
        (key(&self.title), key(&self.author))
    }
}

struct Entry {
    book: Book,
    key: (String, String),
    search: String,
}

impl Entry {
    fn new(book: Book) -> Self {
        let key = book.same_book();
        let search = format!("{} {}", search_key(&book.title), search_key(&book.author));
        Entry { book, key, search }
    }
}

/// An author, with the number of different books read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Author {
    /// Identifies the author; "" holds the books without one.
    pub key: String,
    pub name: String,
    pub books: usize,
}

/// All the readings of one book, oldest first.
#[derive(Debug, Clone)]
pub struct Group {
    pub readings: Vec<Book>,
}

impl Group {
    pub fn latest(&self) -> &Book {
        self.readings.last().expect("a group is never empty")
    }

    pub fn years(&self) -> Vec<i32> {
        let mut years: Vec<i32> = self.readings.iter().map(|b| b.year).collect();
        years.dedup();
        years
    }
}

#[derive(Debug)]
pub enum OpenError {
    Newer,
    Sql(rusqlite::Error),
}

impl From<rusqlite::Error> for OpenError {
    fn from(e: rusqlite::Error) -> Self {
        OpenError::Sql(e)
    }
}

/// The result of looking for a cover: its file, or none, and when.
struct Lookup {
    file: Option<String>,
    day: NaiveDate,
}

pub struct Library {
    conn: Connection,
    entries: Vec<Entry>,
    lookups: HashMap<(String, String), Lookup>,
}

impl Library {
    pub fn open(path: &Path) -> Result<Self, OpenError> {
        Self::load(Connection::open(path)?)
    }

    pub fn in_memory() -> Result<Self, OpenError> {
        Self::load(Connection::open_in_memory()?)
    }

    fn load(mut conn: Connection) -> Result<Self, OpenError> {
        // One plain file with full syncing: the safest choice for a folder
        // that may be copied by hand or live on a USB stick.
        conn.pragma_update(None, "synchronous", "FULL")?;
        let check: String = conn.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
        if check != "ok" {
            return Err(OpenError::Sql(rusqlite::Error::InvalidQuery));
        }
        let version: i32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version > SCHEMA_VERSION {
            return Err(OpenError::Newer);
        }
        if version < 1 {
            let tx = conn.transaction()?;
            tx.execute_batch(
                "CREATE TABLE books (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    title TEXT NOT NULL,
                    author TEXT NOT NULL,
                    year INTEGER NOT NULL,
                    format TEXT NOT NULL CHECK (format IN ('physical', 'digital')),
                    cover TEXT
                 );
                 CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 PRAGMA user_version = 1;",
            )?;
            tx.commit()?;
        }
        if version < 2 {
            let tx = conn.transaction()?;
            tx.execute_batch(
                "CREATE TABLE covers (
                    title TEXT NOT NULL,
                    author TEXT NOT NULL,
                    file TEXT,
                    day TEXT NOT NULL,
                    PRIMARY KEY (title, author)
                 );
                 PRAGMA user_version = 2;",
            )?;
            tx.commit()?;
        }
        if version < 3 {
            // SQLite cannot change a CHECK, so the table is made again.
            let tx = conn.transaction()?;
            tx.execute_batch(
                "CREATE TABLE books_new (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    title TEXT NOT NULL,
                    author TEXT NOT NULL,
                    year INTEGER NOT NULL,
                    format TEXT NOT NULL CHECK (format IN ('physical', 'digital', 'audio')),
                    cover TEXT
                 );
                 INSERT INTO books_new SELECT id, title, author, year, format, cover FROM books;
                 DROP TABLE books;
                 ALTER TABLE books_new RENAME TO books;
                 PRAGMA user_version = 3;",
            )?;
            tx.commit()?;
        }
        let entries = conn
            .prepare("SELECT id, title, author, year, format, cover FROM books ORDER BY id")?
            .query_map([], |r| {
                let format: String = r.get(4)?;
                Ok(Entry::new(Book {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    author: r.get(2)?,
                    year: r.get(3)?,
                    format: Format::ALL.into_iter().find(|f| f.code() == format).unwrap_or(Format::Physical),
                    cover: r.get(5)?,
                }))
            })?
            .collect::<Result<_, _>>()?;
        let lookups = conn
            .prepare("SELECT title, author, file, day FROM covers")?
            .query_map([], |r| {
                let day: String = r.get(3)?;
                let lookup = Lookup { file: r.get(2)?, day: day.parse().unwrap_or_default() };
                Ok(((r.get(0)?, r.get(1)?), lookup))
            })?
            .collect::<Result<_, _>>()?;
        Ok(Library { conn, entries, lookups })
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn books(&self) -> impl Iterator<Item = &Book> {
        self.entries.iter().map(|e| &e.book)
    }

    pub fn get(&self, id: i64) -> Option<&Book> {
        self.books().find(|b| b.id == id)
    }

    /// Same title, author and year, ignoring case, accents and extra spaces.
    /// The book being edited does not count as its own duplicate.
    pub fn find_duplicate(&self, book: &Book) -> Option<&Book> {
        let key = book.same_book();
        self.entries
            .iter()
            .find(|e| e.book.id != book.id && e.book.year == book.year && e.key == key)
            .map(|e| &e.book)
    }

    /// Years of the other readings of this book.
    pub fn other_years(&self, book: &Book) -> Vec<i32> {
        let key = book.same_book();
        let mut years: Vec<i32> = self
            .entries
            .iter()
            .filter(|e| e.book.id != book.id && e.key == key)
            .map(|e| e.book.year)
            .collect();
        years.sort_unstable();
        years.dedup();
        years
    }

    pub fn add(&mut self, book: &Book) -> rusqlite::Result<i64> {
        self.add_many(std::slice::from_ref(book))?;
        Ok(self.entries.last().map_or(0, |e| e.book.id))
    }

    /// Adds all the books or, if anything fails, none.
    /// A book with an id (one being restored) keeps it. A new reading gets the
    /// cover chosen for the earlier ones.
    pub fn add_many(&mut self, books: &[Book]) -> rusqlite::Result<()> {
        let chosen: HashMap<(String, String), String> =
            self.entries.iter().filter_map(|e| Some((e.key.clone(), e.book.cover.clone()?))).collect();
        let mut added = Vec::with_capacity(books.len());
        let tx = self.conn.transaction()?;
        {
            let mut insert = tx.prepare(
                "INSERT INTO books (id, title, author, year, format, cover) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for b in books {
                let id = (b.id != 0).then_some(b.id);
                let cover = b.cover.clone().or_else(|| chosen.get(&b.same_book()).cloned());
                insert.execute(params![id, b.title, b.author, b.year, b.format.code(), cover])?;
                added.push(Entry::new(Book { id: tx.last_insert_rowid(), cover, ..b.clone() }));
            }
        }
        tx.commit()?;
        self.entries.append(&mut added);
        Ok(())
    }

    pub fn update(&mut self, book: &Book) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE books SET title = ?2, author = ?3, year = ?4, format = ?5, cover = ?6 WHERE id = ?1",
            params![book.id, book.title, book.author, book.year, book.format.code(), book.cover],
        )?;
        if let Some(e) = self.entries.iter_mut().find(|e| e.book.id == book.id) {
            *e = Entry::new(book.clone());
        }
        Ok(())
    }

    /// The file of the cover to show, if there is one.
    pub fn cover_file<'a>(&'a self, book: &'a Book) -> Option<&'a str> {
        match &book.cover {
            Some(file) => Some(file.as_str()).filter(|f| !f.is_empty()),
            None => self.lookups.get(&book.same_book())?.file.as_deref(),
        }
    }

    /// Whether it is worth looking for the cover of this book on the internet.
    pub fn needs_cover(&self, book: &Book, today: NaiveDate) -> bool {
        book.cover.is_none()
            && self.lookups.get(&book.same_book()).is_none_or(|l| {
                l.file.is_none() && (today - l.day).num_days() >= RETRY_DAYS
            })
    }

    /// Remembers the result of looking for a cover.
    pub fn set_found_cover(
        &mut self,
        title: &str,
        author: &str,
        file: Option<String>,
        today: NaiveDate,
    ) -> rusqlite::Result<()> {
        let key = (key(title), key(author));
        self.conn.execute(
            "INSERT OR REPLACE INTO covers (title, author, file, day) VALUES (?1, ?2, ?3, ?4)",
            params![key.0, key.1, file, today.to_string()],
        )?;
        self.lookups.insert(key, Lookup { file, day: today });
        Ok(())
    }

    /// Sets the cover chosen by the user for every reading of this book.
    pub fn choose_cover(&mut self, book: &Book, cover: Option<&str>) -> rusqlite::Result<()> {
        let key = book.same_book();
        let tx = self.conn.transaction()?;
        for e in self.entries.iter().filter(|e| e.key == key) {
            tx.execute("UPDATE books SET cover = ?2 WHERE id = ?1", params![e.book.id, cover])?;
        }
        tx.commit()?;
        for e in self.entries.iter_mut().filter(|e| e.key == key) {
            e.book.cover = cover.map(String::from);
        }
        Ok(())
    }

    /// Removes a book and returns it, so that it can be added back (undo).
    pub fn delete(&mut self, id: i64) -> rusqlite::Result<Option<Book>> {
        self.conn.execute("DELETE FROM books WHERE id = ?1", [id])?;
        let at = self.entries.iter().position(|e| e.book.id == id);
        Ok(at.map(|i| self.entries.remove(i).book))
    }

    /// Books whose title or author contain every word typed, most recently
    /// read first. An empty search gives the whole list.
    pub fn search(&self, query: &str) -> Vec<Group> {
        let loose = search_key(query);
        let words: Vec<&str> = loose.split(' ').filter(|w| !w.is_empty()).collect();
        let exact = key(query);
        let matches = |e: &Entry| {
            if words.is_empty() {
                // Nothing typed, or only punctuation.
                exact.is_empty() || e.key.0.contains(&exact) || e.key.1.contains(&exact)
            } else {
                words.iter().all(|w| e.search.contains(w))
            }
        };
        let mut groups = Self::group(self.entries.iter().filter(|e| matches(e)));
        groups.sort_by_key(|g| std::cmp::Reverse((g.latest().year, g.latest().id)));
        groups
    }

    /// Puts the readings of the same book together.
    fn group<'a>(entries: impl Iterator<Item = &'a Entry>) -> Vec<Group> {
        let mut index: HashMap<&(String, String), usize> = HashMap::new();
        let mut groups: Vec<Group> = Vec::new();
        for e in entries {
            let at = *index.entry(&e.key).or_insert_with(|| {
                groups.push(Group { readings: Vec::new() });
                groups.len() - 1
            });
            groups[at].readings.push(e.book.clone());
        }
        for g in &mut groups {
            g.readings.sort_by_key(|b| (b.year, b.id));
        }
        groups
    }

    /// Every year with readings and how many, newest first.
    pub fn years(&self) -> Vec<(i32, usize)> {
        let mut counts: BTreeMap<i32, usize> = BTreeMap::new();
        for b in self.books() {
            *counts.entry(b.year).or_default() += 1;
        }
        counts.into_iter().rev().collect()
    }

    /// The readings of one year, by title.
    pub fn in_year(&self, year: i32) -> Vec<&Book> {
        let mut found: Vec<&Entry> = self.entries.iter().filter(|e| e.book.year == year).collect();
        found.sort_by_key(|e| &e.key);
        found.into_iter().map(|e| &e.book).collect()
    }

    /// Every author, in alphabetical order; books without author come last.
    pub fn authors(&self) -> Vec<Author> {
        let mut found: BTreeMap<&str, (&str, HashSet<&str>)> = BTreeMap::new();
        for e in &self.entries {
            let author = found.entry(&e.key.1).or_default();
            // The spelling used last is the one shown.
            author.0 = &e.book.author;
            author.1.insert(&e.key.0);
        }
        let mut authors: Vec<Author> = found
            .into_iter()
            .map(|(key, (name, titles))| Author { key: key.into(), name: name.into(), books: titles.len() })
            .collect();
        if authors.first().is_some_and(|a| a.key.is_empty()) {
            authors.rotate_left(1);
        }
        authors
    }

    /// The books of one author, by title, each with all its readings.
    pub fn by_author(&self, author_key: &str) -> Vec<Group> {
        let mut found: Vec<&Entry> = self.entries.iter().filter(|e| e.key.1 == author_key).collect();
        found.sort_by_key(|e| &e.key);
        Self::group(found.into_iter())
    }

    pub fn setting(&self, name: &str) -> Option<String> {
        self.conn.query_row("SELECT value FROM settings WHERE key = ?1", [name], |r| r.get(0)).ok()
    }

    pub fn set_setting(&self, name: &str, value: &str) -> rusqlite::Result<()> {
        self.conn
            .execute("INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)", [name, value])
            .map(|_| ())
    }

    /// Writes a complete, consistent copy of the database.
    pub fn copy_to(&self, path: &Path) -> rusqlite::Result<()> {
        self.conn.execute("VACUUM INTO ?1", [path.to_string_lossy()]).map(|_| ())
    }
}
