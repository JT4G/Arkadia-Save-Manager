//! Arkadia Save Manager: read-only Xbox cloud export and local VODKA management.
pub mod asav;
pub mod params;
pub mod victory;
pub mod xbox;
pub mod arkadia;
pub mod vodka;

use std::fmt;

/// An error. `User` errors are problems the user can fix and are shown as-is.
#[derive(Debug)]
pub enum Error {
    User(String),
    Other(String),
}

impl Error {
    pub fn user(msg: impl Into<String>) -> Self {
        Error::User(msg.into())
    }
    pub fn other(msg: impl Into<String>) -> Self {
        Error::Other(msg.into())
    }
    pub fn is_user(&self) -> bool {
        matches!(self, Error::User(_))
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::User(m) | Error::Other(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Other(e.to_string())
    }
}

impl From<zip::result::ZipError> for Error {
    fn from(e: zip::result::ZipError) -> Self {
        Error::Other(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Where log lines go (the console, a window, or a log file).
pub type Log<'a> = &'a mut dyn FnMut(&str);

/// A path as text, the way this system writes it (Windows: with backslashes).
pub fn show_path(p: &std::path::Path) -> String {
    if cfg!(unix) {
        return p.to_string_lossy().to_string();
    }
    p.to_string_lossy().replace('/', "\\")
}
