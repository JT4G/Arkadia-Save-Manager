//! Arkadia Save Manager: read-only Xbox cloud export and local VODKA management.
pub mod asav;
pub mod params;
pub mod victory;
pub mod xbox;
pub mod arkadia;
pub mod vodka;
pub mod preferences;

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

/// A path as text for display only; canonical filesystem paths remain unchanged.
pub fn show_path(p: &std::path::Path) -> String {
    if cfg!(unix) { return p.to_string_lossy().to_string(); }
    friendly_windows_path(&p.to_string_lossy())
}
fn friendly_windows_path(s: &str) -> String {
    let s = s.replace('/', "\\");
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{rest}");
    }
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        if rest.as_bytes().get(1) == Some(&b':') { return rest.to_owned(); }
    }
    s
}
#[cfg(test)]
mod path_tests {
    #[test]
    fn friendly_paths_keep_drive_and_unc() {
        assert_eq!(super::friendly_windows_path(r"\\?\C:\Users\Test"), r"C:\Users\Test");
        assert_eq!(super::friendly_windows_path(r"\\?\UNC\host\share"), r"\\host\share");
        assert_eq!(super::friendly_windows_path(r"C:\Test"), r"C:\Test");
        assert_eq!(super::friendly_windows_path(r"\\?\Volume{example}\"), r"\\?\Volume{example}\");
    }
}
