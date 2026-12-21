//! The data folder beside the .exe: database, backups, recovery.

use crate::{
    i18n::Lang,
    library::{Library, OpenError, SCHEMA_VERSION},
};
use std::{
    collections::HashSet,
    fs::{self, File, TryLockError},
    io,
    path::{Path, PathBuf},
};

const DAILY: usize = 10;
const MONTHLY: usize = 12;
const BEFORE_IMPORT: usize = 5;

#[derive(Debug)]
pub enum StartError {
    Folder(PathBuf),
    AlreadyRunning,
    Newer,
    Damaged(PathBuf),
}

pub struct Storage {
    pub dir: PathBuf,
    /// Held while the app runs, so that two copies never edit the same list.
    _lock: File,
}

pub struct Started {
    pub storage: Storage,
    pub library: Library,
    /// Name of the backup that replaced a damaged database, if any.
    pub recovered: Option<String>,
}

/// `data` beside the .exe. `JA_LLEGIT_DATA` replaces it, for development.
pub fn default_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("JA_LLEGIT_DATA") {
        return dir.into();
    }
    let exe = std::env::current_exe().unwrap_or_default();
    exe.parent().unwrap_or(Path::new(".")).join("data")
}

/// The language chosen in Settings, or English. It only looks, so that a
/// problem at the start can also be explained in that language.
pub fn language(dir: &Path) -> Lang {
    let read = || -> rusqlite::Result<String> {
        let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
        let db = rusqlite::Connection::open_with_flags(dir.join("library.db"), flags)?;
        db.query_row("SELECT value FROM settings WHERE key = 'language'", [], |r| r.get(0))
    };
    Lang::new(&read().unwrap_or_default())
}

pub fn start(dir: &Path) -> Result<Started, StartError> {
    let folder = |_: io::Error| StartError::Folder(dir.to_path_buf());
    fs::create_dir_all(dir.join("backups")).map_err(folder)?;
    let lock = File::create(dir.join(".lock")).map_err(folder)?;
    match lock.try_lock() {
        Err(TryLockError::WouldBlock) => return Err(StartError::AlreadyRunning),
        Err(TryLockError::Error(e)) => return Err(folder(e)),
        Ok(()) => {}
    }
    let storage = Storage { dir: dir.to_path_buf(), _lock: lock };
    let db = storage.database();
    let existed = db.exists();
    if existed {
        storage.backup_before_upgrade();
    }
    match Library::open(&db) {
        Ok(library) => Ok(Started { storage, library, recovered: None }),
        Err(OpenError::Newer) => Err(StartError::Newer),
        Err(OpenError::Sql(e)) if !is_damage(&e) || !existed => Err(StartError::Folder(dir.to_path_buf())),
        Err(OpenError::Sql(_)) => storage.recover(),
    }
}

/// Damage inside the file, as opposed to a locked or read-only one.
fn is_damage(e: &rusqlite::Error) -> bool {
    use rusqlite::ErrorCode::*;
    match e.sqlite_error_code() {
        Some(code) => matches!(code, DatabaseCorrupt | NotADatabase),
        None => true,
    }
}

fn stamp() -> String {
    chrono::Local::now().format("%Y-%m-%d-%H%M%S").to_string()
}

impl Storage {
    pub fn database(&self) -> PathBuf {
        self.dir.join("library.db")
    }

    pub fn covers(&self) -> PathBuf {
        self.dir.join("covers")
    }

    fn backups(&self) -> PathBuf {
        self.dir.join("backups")
    }

    /// Backup files starting with `prefix`, newest first (names carry the date).
    fn list(&self, prefix: &str) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.backups())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.starts_with(prefix) && n.ends_with(".db"))
            .collect();
        names.sort_unstable_by(|a, b| b.cmp(a));
        names
    }

    fn write_backup(&self, library: &Library, name: &str) -> io::Result<()> {
        // Written under another name first: a half-written copy never looks
        // like a good backup.
        let part = self.backups().join("unfinished.tmp");
        let _ = fs::remove_file(&part);
        library.copy_to(&part).map_err(io::Error::other)?;
        fs::rename(part, self.backups().join(name))
    }

    /// The first start of each day makes a backup. Keeps the last ten days
    /// and the newest one of each of the last twelve months.
    pub fn daily_backup(&self, library: &Library, today: chrono::NaiveDate) -> io::Result<()> {
        let name = format!("library-{}.db", today.format("%Y-%m-%d"));
        if library.is_empty() || self.backups().join(&name).exists() {
            return Ok(());
        }
        self.write_backup(library, &name)?;
        let names = self.list("library-");
        let mut keep: HashSet<&String> = names.iter().take(DAILY).collect();
        let mut months = HashSet::new();
        for n in &names {
            let month = n.get(..15).unwrap_or(n); // "library-2026-12"
            if months.len() < MONTHLY && months.insert(month) {
                keep.insert(n);
            }
        }
        self.remove(names.iter().filter(|n| !keep.contains(n)));
        Ok(())
    }

    /// Keeps the list as it was before a new version of the app changes its
    /// structure. A problem here is not fatal: the change itself is all or
    /// nothing, and a damaged file is dealt with when it is opened.
    fn backup_before_upgrade(&self) {
        let copy = || -> rusqlite::Result<()> {
            let db = rusqlite::Connection::open(self.database())?;
            let version: i32 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
            if (1..SCHEMA_VERSION).contains(&version) {
                let path = self.backups().join(format!("before-upgrade-{}.db", stamp()));
                db.execute("VACUUM INTO ?1", [path.to_string_lossy()])?;
            }
            Ok(())
        };
        let _ = copy();
    }

    pub fn backup_before_import(&self, library: &Library) -> io::Result<()> {
        if library.is_empty() {
            return Ok(());
        }
        self.write_backup(library, &format!("before-import-{}.db", stamp()))?;
        self.remove(self.list("before-import-").iter().skip(BEFORE_IMPORT));
        Ok(())
    }

    fn remove<'a>(&self, names: impl Iterator<Item = &'a String>) {
        for n in names {
            let _ = fs::remove_file(self.backups().join(n));
        }
    }

    /// Sets the damaged file aside and restores the newest good backup.
    fn recover(self) -> Result<Started, StartError> {
        let failed = || StartError::Damaged(self.dir.clone());
        let mut backups = self.list("library-");
        backups.extend(self.list("before-import-"));
        backups.extend(self.list("before-upgrade-"));
        let modified = |n: &String| fs::metadata(self.backups().join(n)).and_then(|m| m.modified()).ok();
        backups.sort_by_key(|n| std::cmp::Reverse(modified(n)));

        let candidate = self.dir.join("restoring.db");
        for name in backups {
            if fs::copy(self.backups().join(&name), &candidate).is_err() || Library::open(&candidate).is_err() {
                continue;
            }
            let db = self.database();
            let aside = self.dir.join(format!("damaged-{}.db", stamp()));
            fs::rename(&db, &aside).map_err(|_| failed())?;
            // A leftover journal belongs to the damaged file, not to the backup.
            let journal = self.dir.join("library.db-journal");
            if journal.exists() {
                fs::rename(&journal, aside.with_extension("db-journal")).map_err(|_| failed())?;
            }
            fs::rename(&candidate, &db).map_err(|_| failed())?;
            let library = Library::open(&db).map_err(|_| failed())?;
            return Ok(Started { storage: self, library, recovered: Some(name) });
        }
        let _ = fs::remove_file(&candidate);
        Err(failed())
    }
}
