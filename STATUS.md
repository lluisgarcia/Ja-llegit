# Status

Where the work stands, so that it can be resumed at any time.

## Stages

- [x] 1. Database, search, add/edit/delete, import and export
- [x] 2. "By year" and "By author" tabs
- [ ] 3. Languages (English, Spanish, Catalan), themes, text size, icon (show 3 options first), About
- [ ] 4. Covers: Open Library, generated, chosen by the user
- [ ] 5. Release build, README, licence

Next: stage 3. Lluis approved stage 1 and chooses the icon from three options.

## How to run

- `cargo run` opens the app. Its data goes to `target/debug/data`.
- `cargo test` runs the tests.
- `cargo run --example screenshots` uses the real window with invented
  books and saves pictures in `screenshots/` (not in the repository).
- `cargo run --example screenshots -- many` times each view with 3,000 books.
- `cargo build --release` makes `target/release/JaLlegit.exe`.
- The variable `JA_LLEGIT_DATA` chooses another data folder.

## Where things are

| File | What it does |
| --- | --- |
| `src/library.rs` | Books in SQLite and in memory; search, duplicates, re-reads |
| `src/storage.rs` | Data folder, backups, recovery, one copy at a time |
| `src/text.rs` | Comparison without case, accents or extra spaces |
| `src/xlsx.rs` | Excel import and export |
| `src/app.rs` | Connects the screens with the library |
| `src/i18n.rs`, `build.rs`, `lang/*.toml` | Texts; the build checks that all languages have the same keys |
| `ui/*.slint` | Screens; colours and sizes in `theme.slint`, tabs in `browse.slint` |

## Decisions

- Slint 1.19 under its Royalty-free licence 2.0. It needs the `AboutSlint`
  widget in an About screen reachable from the main window (stage 3), or
  the Slint badge on the download page.
- A row in the table is one reading. Readings with the same title and author
  are shown together.
- The title and the year are required; the author may be empty.
- Years go from 1900 to the current one.
- "By year" counts readings; "By author" counts different books, and a click on
  a book read several times lists its readings.
- After an internal error the app writes `data/error.log`, explains and closes.
- An empty format counts as paper. A format that is not understood is imported
  as paper and listed in the report.
- Adding a duplicate by hand warns and allows "Save anyway"; import always
  skips duplicates.
- Search also ignores punctuation (`colleccio` finds `Col·lecció`); the
  duplicate check does not.
- Backups in `data/backups`: one a day (last 10, and one a month for 12
  months), and one before each import (last 5). A damaged database is set aside
  and the newest good backup is restored.
- The C runtime is linked into the .exe, so nothing has to be installed.
