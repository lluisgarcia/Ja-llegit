//! Covers: found on Open Library in the background, or chosen by the user.
//!
//! Open Library is a free service run by a non-profit. This module follows its
//! rules: it says which app is asking, looks up only the books on screen, asks
//! for one author at a time where it can, waits between requests, stops when
//! told to, and never asks twice for something it already knows.

use crate::text::search_key;
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, Sender, channel},
    thread,
    time::{Duration, Instant},
};

const USER_AGENT: &str =
    concat!("JaLlegit/", env!("CARGO_PKG_VERSION"), " (Windows desktop app; personal list of books already read)");

/// Open Library allows one request a second; this is three times gentler.
pub const PAUSE: Duration = Duration::from_secs(3);
/// Most books looked up in one day, so that a big import is spread out.
pub const DAILY_LIMIT: usize = 150;
/// Without internet, or after a refusal, the app stays quiet for a while.
const WAIT_OFFLINE: Duration = Duration::from_secs(2 * 60);
const WAIT_REFUSED: Duration = Duration::from_secs(20 * 60);

const MAX_WIDTH: u32 = 400;
const MAX_HEIGHT: u32 = 600;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub title: String,
    pub author: String,
}

/// Books to look up, in order. A newer job replaces the one in progress.
pub struct Job {
    pub books: Vec<Wanted>,
    /// How many may still be looked up today.
    pub budget: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchError {
    /// Nothing at this address.
    Missing,
    Offline,
    /// The service is busy or asks to stop.
    Refused,
}

pub type Fetch = Box<dyn FnMut(&str) -> Result<Vec<u8>, FetchError> + Send>;

/// Downloads one address.
pub fn internet() -> Fetch {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    // Windows itself does the encryption and checks the certificates.
    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(tls)
        .https_only(true)
        .user_agent(USER_AGENT)
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .into();
    Box::new(move |url| {
        let mut response = agent.get(url).call().map_err(|e| match e {
            ureq::Error::StatusCode(404) => FetchError::Missing,
            ureq::Error::StatusCode(_) => FetchError::Refused,
            _ => FetchError::Offline,
        })?;
        response.body_mut().with_config().limit(8 * 1024 * 1024).read_to_vec().map_err(|_| FetchError::Offline)
    })
}

/// Starts the background search. `report` gets each book with the file of its
/// cover, or `None` if it has none; failures are not reported.
pub fn start(
    dir: PathBuf,
    fetch: Fetch,
    pause: Duration,
    report: impl Fn(&Wanted, Option<String>) + Send + 'static,
) -> Sender<Job> {
    let (sender, jobs) = channel();
    let finder = Finder { dir, fetch, pause, last: None, known: HashSet::new() };
    thread::spawn(move || finder.run(&jobs, report));
    sender
}

struct Finder {
    dir: PathBuf,
    fetch: Fetch,
    pause: Duration,
    last: Option<Instant>,
    /// Already reported since the app started.
    known: HashSet<(String, String)>,
}

fn id(w: &Wanted) -> (String, String) {
    (search_key(&w.title), search_key(&w.author))
}

impl Finder {
    fn run(mut self, jobs: &Receiver<Job>, report: impl Fn(&Wanted, Option<String>)) {
        let mut quiet_until: Option<Instant> = None;
        while let Ok(mut job) = jobs.recv() {
            let mut authors_done = HashSet::new();
            loop {
                if let Some(newer) = jobs.try_iter().last() {
                    job = newer;
                    authors_done.clear();
                }
                // Each book once, even if it was read several times.
                let mut seen = HashSet::new();
                job.books.retain(|w| !self.known.contains(&id(w)) && seen.insert(id(w)));
                if job.books.is_empty() || job.budget == 0 || quiet_until.is_some_and(|t| Instant::now() < t) {
                    break;
                }
                let author = search_key(&job.books[0].author);
                let same_author = job.books.iter().filter(|w| search_key(&w.author) == author).count();
                let result = if same_author > 1 && !author.is_empty() && authors_done.insert(author.clone()) {
                    self.by_author(&author, &job.books, job.budget)
                } else {
                    self.one(&job.books[0]).map(|file| vec![(job.books[0].clone(), file)])
                };
                match result {
                    Ok(found) => {
                        job.budget = job.budget.saturating_sub(found.len());
                        for (w, file) in found {
                            self.known.insert(id(&w));
                            report(&w, file);
                        }
                    }
                    Err(FetchError::Refused) => quiet_until = Some(Instant::now() + WAIT_REFUSED),
                    Err(_) => quiet_until = Some(Instant::now() + WAIT_OFFLINE),
                }
            }
        }
    }

    fn get(&mut self, url: &str) -> Result<Vec<u8>, FetchError> {
        if let Some(last) = self.last {
            thread::sleep(self.pause.saturating_sub(last.elapsed()));
        }
        let result = (self.fetch)(url);
        self.last = Some(Instant::now());
        result
    }

    fn search(&mut self, query: &str, limit: usize) -> Result<Vec<Found>, FetchError> {
        // Only letters, digits, brackets and spaces reach this point, plus the
        // quotes and colons written below.
        let query = query.replace(' ', "+");
        let url = format!(
            "https://openlibrary.org/search.json?q={query}&fields=title,author_name,cover_i&limit={limit}"
        );
        match self.get(&url) {
            Ok(body) => Ok(read_answer(&body)),
            Err(FetchError::Missing) => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    }

    /// One request for all the books of an author. Gives back only those found
    /// with exactly the same title; the rest are looked up one by one.
    fn by_author(
        &mut self,
        author: &str,
        books: &[Wanted],
        budget: usize,
    ) -> Result<Vec<(Wanted, Option<String>)>, FetchError> {
        let answers = self.search(&format!("author:({})", encode(author)), 100)?;
        let mut found = Vec::new();
        for w in books.iter().filter(|w| search_key(&w.author) == author).take(budget) {
            let title = search_key(&w.title);
            let same = |f: &&Found| f.cover.is_some() && search_key(&f.title) == title && f.is_by(author);
            if let Some(cover) = answers.iter().find(same).and_then(|f| f.cover) {
                found.push((w.clone(), self.download(cover)?));
            }
        }
        Ok(found)
    }

    fn one(&mut self, w: &Wanted) -> Result<Option<String>, FetchError> {
        let (title, author) = id(w);
        if title.is_empty() {
            return Ok(None);
        }
        let mut query = format!("title:({})", encode(&title));
        if !author.is_empty() {
            query += &format!(" AND author:({})", encode(&author));
        }
        let answers = self.search(&query, 10)?;
        match best(&answers, &title, &author) {
            Some(cover) => self.download(cover),
            None => Ok(None),
        }
    }

    /// Saves the picture and gives its file name; `None` if it is not usable.
    fn download(&mut self, cover: i64) -> Result<Option<String>, FetchError> {
        let name = format!("openlibrary-{cover}.jpg");
        if self.dir.join(&name).exists() {
            return Ok(Some(name));
        }
        let url = format!("https://covers.openlibrary.org/b/id/{cover}-L.jpg?default=false");
        match self.get(&url) {
            Ok(bytes) => Ok(save(&self.dir, &name, &bytes).is_ok().then_some(name)),
            Err(FetchError::Missing) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

/// Letters that are not plain ASCII, such as Greek or Cyrillic ones.
fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b == b' ' { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    title: String,
    authors: Vec<String>,
    cover: Option<i64>,
}

impl Found {
    /// The same author, even if one of the names is shorter ("J. Austen" is
    /// not enough, "Austen" is).
    fn is_by(&self, author: &str) -> bool {
        let ours: HashSet<&str> = author.split(' ').collect();
        self.authors.iter().any(|a| {
            let theirs = search_key(a);
            let theirs: HashSet<&str> = theirs.split(' ').filter(|w| !w.is_empty()).collect();
            !theirs.is_empty() && (theirs.is_subset(&ours) || ours.is_subset(&theirs))
        })
    }
}

pub fn read_answer(body: &[u8]) -> Vec<Found> {
    let json: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
    let text = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_string();
    let docs = json["docs"].as_array().cloned().unwrap_or_default();
    docs.iter()
        .map(|d| Found {
            title: text(&d["title"]),
            authors: d["author_name"].as_array().map(|a| a.iter().map(text).collect()).unwrap_or_default(),
            cover: d["cover_i"].as_i64().filter(|c| *c > 0),
        })
        .collect()
}

/// The cover that fits best: same title first, then a translation by the same
/// author. A book without author needs exactly the same title.
pub fn best(answers: &[Found], title: &str, author: &str) -> Option<i64> {
    let same_title = |f: &&Found| search_key(&f.title) == title;
    let mut right = answers.iter().filter(|f| f.cover.is_some() && (author.is_empty() || f.is_by(author)));
    let found = right.clone().find(same_title);
    let found = if author.is_empty() { found } else { found.or_else(|| right.next()) };
    found.and_then(|f| f.cover)
}

/// Checks that the bytes are a picture, makes it small and saves it whole.
fn save(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let mut reader = image::ImageReader::new(io::Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(512 * 1024 * 1024);
    reader.limits(limits);
    let mut picture = reader.decode().map_err(io::Error::other)?;
    if picture.width() < 20 || picture.height() < 20 {
        return Err(io::Error::other("too small to be a cover"));
    }
    if picture.width() > MAX_WIDTH || picture.height() > MAX_HEIGHT {
        picture = picture.resize(MAX_WIDTH, MAX_HEIGHT, image::imageops::FilterType::Triangle);
    }
    fs::create_dir_all(dir)?;
    let part = dir.join(format!("{name}.part"));
    let mut file = io::BufWriter::new(fs::File::create(&part)?);
    let jpeg = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut file, 85);
    picture.to_rgb8().write_with_encoder(jpeg).map_err(io::Error::other)?;
    io::Write::flush(&mut file)?;
    drop(file);
    fs::rename(part, dir.join(name))
}

/// Copies an image chosen by the user; the original is not touched or needed.
pub fn import(dir: &Path, source: &Path) -> io::Result<String> {
    let bytes = fs::read(source)?;
    let name = format!("mine-{}.jpg", chrono::Local::now().format("%Y%m%d-%H%M%S%3f"));
    save(dir, &name, &bytes)?;
    Ok(name)
}

pub type Pixels = slint::SharedPixelBuffer<slint::Rgb8Pixel>;

/// Starts the thread that reads saved covers. The newest request replaces the
/// ones not started.
pub fn start_reader(dir: PathBuf, report: impl Fn(String, Pixels) + Send + 'static) -> Sender<Vec<String>> {
    let (sender, requests) = channel::<Vec<String>>();
    thread::spawn(move || {
        while let Ok(mut files) = requests.recv() {
            files.reverse();
            loop {
                if let Some(newer) = requests.try_iter().last() {
                    files = newer;
                    files.reverse();
                }
                let Some(name) = files.pop() else { break };
                // A missing or odd file leaves the drawn cover in place.
                if let Ok(picture) = image::open(dir.join(&name)) {
                    // Enough for a tile; the full size would only use memory.
                    let rgb = picture.thumbnail(260, 390).to_rgb8();
                    report(name, Pixels::clone_from_slice(rgb.as_raw(), rgb.width(), rgb.height()));
                }
            }
        }
    });
    sender
}
