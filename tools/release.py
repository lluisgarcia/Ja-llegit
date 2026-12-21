"""Packs the app for GitHub, or for one person together with their list.

    cargo build --release
    python tools/release.py               the app alone, for GitHub
    python tools/release.py --with-list   also the list beside the .exe (private!)

The files go to `release/`, which is not in the repository. Close the app first.
"""

import hashlib
import pathlib
import re
import sqlite3
import sys
import tempfile
import zipfile

BUILT = pathlib.Path("target/release")
OUT = pathlib.Path("release")
FOLDER = "Ja Llegit"

ENGLISH = """Ja Llegit {version}
A small database of the books you have already read.

1. Extract this whole folder from the .zip, to your Documents for example.
2. Open JaLlegit.exe. There is nothing to install.
3. The .exe is not signed, so Windows may show a warning the first time.
   Choose "More info" and then "Run anyway".

Your list is kept in the folder "data", which appears beside the .exe.
To move to another computer, copy the whole folder.
English, Spanish and Catalan: choose the language in Settings.

https://github.com/lluisgarcia/Ja-llegit
"""

CATALAN = """Ja Llegit

1. Extreu tota aquesta carpeta del .zip, per exemple a Documents.
   (Botó dret sobre el .zip, "Extreu-ho tot".)
2. Obre JaLlegit.exe. No cal instal·lar res.
3. La primera vegada, Windows pot mostrar un avís. Tria "Més informació"
   i després "Executa igualment".

La teva llista ja hi és. Es guarda a la carpeta "data", al costat del
programa: no l'esborris. Per canviar d'ordinador, copia tota la carpeta.
"""


def pack(name, readme_name, readme, extra=()):
    path = OUT / name
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        z.write(BUILT / "JaLlegit.exe", f"{FOLDER}/JaLlegit.exe")
        # With a mark at the start, so that every Notepad reads the accents.
        z.writestr(f"{FOLDER}/{readme_name}", readme.replace("\n", "\r\n").encode("utf-8-sig"))
        z.write("LICENSE", f"{FOLDER}/LICENSE.txt")
        z.write("THIRD-PARTY-LICENSES.txt", f"{FOLDER}/THIRD-PARTY-LICENSES.txt")
        for source, target in extra:
            z.write(source, f"{FOLDER}/data/{target}")
    digest = hashlib.sha256(path.read_bytes()).hexdigest()
    print(f"{path}  {path.stat().st_size / 1e6:.1f} MB  SHA-256 {digest}")


version = re.search(r'^version = "(.+)"', pathlib.Path("Cargo.toml").read_text("utf-8"), re.M)[1]
OUT.mkdir(exist_ok=True)
pack(f"JaLlegit-{version}.zip", "README.txt", ENGLISH.format(version=version))

if "--with-list" in sys.argv:
    data = BUILT / "data"
    with tempfile.TemporaryDirectory() as temp:
        # A complete copy made by SQLite, without touching the original.
        copy = pathlib.Path(temp) / "library.db"
        source = sqlite3.connect(f"file:{(data / 'library.db').as_posix()}?mode=ro", uri=True)
        target = sqlite3.connect(copy)
        source.backup(target)
        # The size of the window belongs to this screen.
        target.execute("DELETE FROM settings WHERE key = 'window'")
        target.commit()
        print(target.execute("SELECT count(*) FROM books").fetchone()[0], "readings in the list")
        source.close()
        target.close()
        files = [(copy, "library.db")]
        files += [(f, f"covers/{f.name}") for f in sorted((data / "covers").glob("*")) if f.is_file()]
        pack("Ja-Llegit-amb-la-llista.zip", "LLEGEIX-ME.txt", CATALAN, files)
