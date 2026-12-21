# Ja Llegit

*Ja llegit* means "already read" in Catalan. It is a small Windows app that
answers one question: **have I read this book before?** I made it as a gift for
my mother, who has read more than a thousand.

![The list of books, with the Garden theme](docs/garden.png)

## What it does

- Search by title or author. Capital letters and accents do not matter. If the
  book is not there, it says "Not read yet" and offers to add it.
- Each book has a title, an author, the year it was read, a format (physical,
  digital or audio) and a cover. The same book can be read again in another
  year; the same book in the same year is reported as a duplicate.
- Browse by year or by author.
- Import a list from Excel (.xlsx), with a preview before anything is saved, and
  export it again.
- English, Spanish and Catalan. Light and dark, four illustrated themes and
  larger text. It starts in English; the language is in Settings.

| Light | Dark |
| --- | --- |
| ![The list of books, light](docs/light.png) | ![The list of books, dark](docs/dark.png) |

| By year, Starlight theme | By author, Oak Library theme, in Catalan |
| --- | --- |
| ![Covers of the books read in 2026](docs/starlight.png) | ![Covers of the books of one author](docs/oak-library.png) |
| **By year, Deep Sea theme, in Spanish** | **A book that is not in the list** |
| ![Covers of the books read in 2026](docs/deep-sea.png) | ![Not read yet: add this book](docs/not-read-yet.png) |

*The books in the pictures are invented.*

## Use it

Download the .zip from
[Releases](https://github.com/lluisgarcia/Ja-llegit/releases/latest) and extract
it. There is nothing to install: keep the folder where you can write (not in
`Program Files`) and open `JaLlegit.exe`. It needs 64-bit Windows 10
or 11.

The .exe is not signed, so Windows may show a warning the first time.

To move to another computer, close the app and copy the whole folder.

## Your data

Everything is in the folder `data`, next to the .exe:

| | |
| --- | --- |
| `library.db` | The list of books (SQLite) |
| `covers/` | The covers |
| `backups/` | Automatic copies: the last 10 days with changes, one a month for a year, and one before each import |

If the list is ever damaged, the app restores the newest good copy. To go back
to an older one yourself, close the app, keep the current `library.db` somewhere
else, and put the copy in its place with that name.

There is no account and no tracking. The app uses the internet only to look for
covers on Open Library, and then it sends only titles and authors. You can turn
this off in Settings.

## Build it

You need [Rust](https://rustup.rs) 1.96 or newer with the MSVC build tools.

```
cargo build --release
cargo test
```

The app is then `target/release/JaLlegit.exe`. The texts are in `lang/`: to add
a language, copy `en.toml`, translate it and build. [STATUS.md](STATUS.md)
explains how the code is organised.

## Thanks

- [Open Library](https://openlibrary.org), a project of the Internet Archive,
  for the covers. They belong to their owners and are not in this repository.
- [Slint](https://slint.dev), for the windows and buttons, used under its
  Royalty-free licence.
- [SQLite](https://sqlite.org), and the authors of all the
  [libraries inside the app](THIRD-PARTY-LICENSES.txt).

## Licence

[MIT](LICENSE) © 2026 Lluis Garcia Torcal. It covers the code, the icon and the
drawings of the themes. The libraries keep their own licences.
