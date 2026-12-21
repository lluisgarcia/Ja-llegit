//! Ja Llegit: a small, portable database of the books you have already read.

pub mod app;
pub mod covers;
pub mod i18n;
pub mod library;
pub mod storage;
pub mod text;
pub mod xlsx;

slint::include_modules!();

pub use app::run;
