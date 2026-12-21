//! Texts of the app. They live in `lang/*.toml`; see `build.rs`.

include!(concat!(env!("OUT_DIR"), "/lang.rs"));

#[derive(Clone, Copy)]
pub struct Lang {
    pub code: &'static str,
    texts: &'static [(&'static str, &'static str)],
}

impl Lang {
    /// The language of Windows if the app has it, or English.
    pub fn of_system() -> Self {
        let locale = sys_locale::get_locale().unwrap_or_default();
        Self::new(locale.split(['-', '_']).next().unwrap_or_default())
    }

    /// The language with this code, or English.
    pub fn new(code: &str) -> Self {
        let found = LANGUAGES.iter().find(|l| l.0 == code);
        let (code, texts) = found.or(LANGUAGES.iter().find(|l| l.0 == "en")).expect("lang/en.toml exists");
        Lang { code, texts }
    }

    pub fn get(self, key: &str) -> &'static str {
        match self.texts.binary_search_by_key(&key, |t| t.0) {
            Ok(i) => self.texts[i].1,
            Err(_) => {
                debug_assert!(false, "no text for `{key}`");
                ""
            }
        }
    }

    pub fn fill(self, key: &str, values: &[(&str, &str)]) -> String {
        // One pass, so that braces inside a book title are left alone.
        let mut out = String::new();
        let mut rest = self.get(key);
        while let Some((before, after)) = rest.split_once('{') {
            out.push_str(before);
            let Some((name, tail)) = after.split_once('}') else { break };
            out.push_str(values.iter().find(|v| v.0 == name).map_or("", |v| v.1));
            rest = tail;
        }
        out + rest
    }

    /// `books_one` / `books_many`, and the like.
    pub fn count(self, key: &str, n: usize) -> String {
        let form = if n == 1 { "one" } else { "many" };
        self.fill(&format!("{key}_{form}"), &[("n", &n.to_string())])
    }

    /// "Read in 2019, 2021 and 2024"
    pub fn read_in(self, years: &[i32]) -> String {
        let mut items: Vec<String> =
            years.iter().map(|y| self.fill("year_item", &[("year", &y.to_string())])).collect();
        let last = items.pop().unwrap_or_default();
        let list = if items.is_empty() {
            last
        } else {
            self.fill("list_and", &[("list", &items.join(", ")), ("last", &last)])
        };
        self.fill("read_in", &[("years", &list)])
    }
}
