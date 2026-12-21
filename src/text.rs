//! Text comparison: ignores case, accents and extra spaces.

use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

/// The form used to decide whether two titles or authors are the same.
pub fn key(s: &str) -> String {
    let plain: String = s
        .nfkd()
        .flat_map(char::to_lowercase)
        .nfkd()
        .filter(|c| !is_combining_mark(*c))
        .collect();
    plain.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A looser form used only by search: it also ignores punctuation, so that
/// "colleccio" finds "Col·lecció" and "jrr" finds "J.R.R.".
pub fn search_key(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in key(s).chars() {
        match c {
            '·' | '.' | '\'' | '’' | '‘' | '`' => {}
            c if c.is_alphanumeric() => out.push(c),
            _ => out.push(' '),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Trims the ends and collapses repeated spaces, for storing.
pub fn tidy(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
