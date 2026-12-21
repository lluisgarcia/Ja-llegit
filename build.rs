//! Turns the language files into code, then compiles the user interface.
//!
//! Every `lang/*.toml` must have exactly the same keys as `lang/en.toml`;
//! the build stops if one is missing.

use std::{collections::BTreeMap, env, fmt::Write, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=lang");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());

    let mut langs: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for file in fs::read_dir("lang").unwrap() {
        let path = file.unwrap().path();
        if path.extension().is_some_and(|e| e == "toml") {
            println!("cargo:rerun-if-changed={}", path.display());
            let code = path.file_stem().unwrap().to_string_lossy().into_owned();
            let table = toml::from_str(&fs::read_to_string(&path).unwrap())
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            langs.insert(code, table);
        }
    }

    let english = &langs["en"];
    for (code, table) in &langs {
        for key in english.keys() {
            assert!(table.contains_key(key), "lang/{code}.toml lacks `{key}`");
        }
        for key in table.keys() {
            assert!(english.contains_key(key), "lang/{code}.toml has unknown `{key}`");
        }
    }

    let mut ui = String::from("export global Tr {\n");
    let mut rs = String::from("pub static LANGUAGES: &[(&str, &[(&str, &str)])] = &[\n");
    for (code, table) in &langs {
        writeln!(rs, "({code:?}, &[").unwrap();
        for (k, v) in table {
            writeln!(rs, "({k:?}, {v:?}),").unwrap();
        }
        rs.push_str("]),\n");
    }
    rs.push_str("];\npub fn apply(ui: &crate::AppWindow, lang: Lang) {\nuse slint::ComponentHandle;\nlet t = ui.global::<crate::Tr>();\n");
    for key in english.keys() {
        writeln!(ui, "    in property <string> {key};").unwrap();
        writeln!(rs, "t.set_{key}(lang.get({key:?}).into());").unwrap();
    }
    ui.push_str("}\n");
    rs.push_str("}\n");
    // Written only when different: a new date on these files would make every
    // build start again.
    for (name, text) in [("tr.slint", ui), ("lang.rs", rs)] {
        let path = out.join(name);
        if fs::read_to_string(&path).ok().as_ref() != Some(&text) {
            fs::write(path, text).unwrap();
        }
    }

    let config = slint_build::CompilerConfiguration::new()
        .with_include_paths(vec![out])
        .with_style("fluent".into());
    slint_build::compile_with_config("ui/app.slint", config).unwrap();

    // The icon and the details that Windows shows for the .exe.
    println!("cargo:rerun-if-changed=assets/icon.ico");
    winresource::WindowsResource::new()
        .set_icon("assets/icon.ico")
        .set("ProductName", "Ja Llegit")
        .set("FileDescription", "Ja Llegit")
        .compile()
        .unwrap();
}
