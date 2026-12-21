# Status

Where the work stands, so that it can be resumed at any time.

## Stages

- [x] 1. Database, search, add/edit/delete, import and export
- [x] 2. "By year" and "By author" tabs
- [x] 3. Languages (English, Spanish, Catalan), themes, text size, icon, About
- [x] 4. Covers: Open Library, generated, chosen by the user
- [x] 5. Release build, README, licence

Version 1.1.1 is ready: it remembers the size of the window. Next: whatever Lluis finds when importing the real list.
After changing the dependencies, run `python tools/third_party.py`: the About
window shows that file. No contact email for Open Library (decided by Lluis).

## How to run

- `cargo run` opens the app. Its data goes to `target/debug/data`.
- `cargo test` runs the tests.
- `cargo run --example screenshots` uses the real window with invented
  books and saves pictures in `screenshots/` (not in the repository).
- `cargo run --example screenshots -- many` times each view with 3,000 books.
- `cargo run --example screenshots -- online` finds real covers;
  `cargo test real_open -- --ignored` does it without a window.
- `cargo run --example screenshots -- gallery` makes the pictures of `docs/`
  (with `SLINT_SCALE_FACTOR=1.5` for a sharper result).
- `cargo run --example icon` makes `assets/icon.ico` again from `icon.svg`.
- `cargo build --release` makes `target/release/JaLlegit.exe`.
- `python tools/release.py` packs the app for GitHub in `release/`;
  `--with-list` also makes a private one with the list beside the .exe.
- The variable `JA_LLEGIT_DATA` chooses another data folder.

## Where things are

| File | What it does |
| --- | --- |
| `src/library.rs` | Books in SQLite and in memory; search, duplicates, re-reads |
| `src/storage.rs` | Data folder, backups, recovery, one copy at a time |
| `src/text.rs` | Comparison without case, accents or extra spaces |
| `src/xlsx.rs` | Excel import and export |
| `src/app.rs` | Connects the screens with the library |
| `src/covers.rs` | Finds covers on Open Library, reads and saves them, imports images |
| `src/i18n.rs`, `build.rs`, `lang/*.toml` | Texts; the build checks that all languages have the same keys |
| `ui/*.slint` | Screens; colours and sizes in `theme.slint`, tabs in `browse.slint` |
| `ui/art/*.svg`, `assets/icon.*` | Original artwork; Lluis chose the closed book as icon |

## Decisions

- Slint 1.19 under its Royalty-free licence 2.0. It needs the `AboutSlint`
  widget, which is in the About window. Do not remove it.
- A row in the table is one reading. Readings with the same title and author
  are shown together.
- The title and the year are required; the author may be empty.
- Years go from 1900 to the current one.
- "By year" counts readings; "By author" counts different books, and a click on
  a book read several times lists its readings.
- The app starts in English (decided by Lluis) and then keeps the language
  chosen in Settings.
  A new language only needs a new file in `lang/`.
- Import and Export are in Settings, to keep the main screen simple.
- Covers follow the rules of Open Library: a descriptive User-Agent, only the
  books on screen, one search per author when possible, one request every 3
  seconds, at most 150 books a day, and silence after an error. The search list waits
  until it has been still for one second. Answers are kept
  in the table `covers`; a book not found is tried again after 60 days.
- In the search list only the rows near the screen hold a picture, so that long
  lists do not fill the memory.
- The size of the window is saved on closing, in the setting `window`, without
  its position: a screen may be missing the next time.
- `books.cover`: NULL = automatic, "" = drawn by choice, otherwise an image of
  the user, shared by all the readings of the book.
- After an internal error the app writes `data/error.log`, explains and closes.
- Formats: physical, digital, audio (asked by Lluis). The import knows their
  names in the three languages. An empty format counts as physical; one that is
  not understood is imported as physical and listed in the report. English says
  "Physical", because "paper" could be an academic paper.
- Before a new version changes the structure of the database, a copy goes to
  `backups/before-upgrade-*.db`.
- Adding a duplicate by hand warns and allows "Save anyway"; import always
  skips duplicates.
- Search also ignores punctuation (`colleccio` finds `Col·lecció`); the
  duplicate check does not.
- Backups in `data/backups`: one a day (last 10, and one a month for 12
  months), and one before each import (last 5). A damaged database is set aside
  and the newest good backup is restored.
- The C runtime is linked into the .exe, so nothing has to be installed.
