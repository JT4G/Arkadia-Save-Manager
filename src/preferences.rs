//! Only opt-in, non-secret choices on this PC; never store Xbox credentials or confirmations.
use crate::{Error, Result, xbox};
use std::{fs, io::{Read, Write}, path::{Path, PathBuf}};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choices {
    pub gamertag: String,
    pub folder: Option<PathBuf>,
    pub data: Option<PathBuf>,
}
const LIMIT: u64 = 32 * 1024;
fn path() -> Result<PathBuf> {
    let root = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
        .filter(|p| p.is_absolute()).ok_or_else(|| Error::user("Local settings folder unavailable."))?;
    Ok(root.join("ArkadiaSaveManager").join("preferences.json"))
}
fn plain(path: &Path, folder: bool) -> Result<()> {
    let m = fs::symlink_metadata(path)?;
    let mut link = m.file_type().is_symlink();
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        link |= m.file_attributes() & 0x400 != 0;
    }
    if link || if folder { !m.is_dir() } else { !m.is_file() } {
        return Err(Error::user("Unexpected settings folder or file; preferences were not changed."));
    }
    Ok(())
}
fn read_at(file: &Path) -> Result<Option<Choices>> {
    let parent = file.parent().ok_or_else(|| Error::user("Invalid settings path."))?;
    if !parent.exists() { return Ok(None); }
    plain(parent, true)?;
    match fs::symlink_metadata(file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
        Ok(_) => plain(file, false)?,
    }
    let mut bytes = Vec::new();
    fs::File::open(file)?.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT { return Err(Error::user("Settings file too large.")); }
    let j: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| Error::user("Invalid saved preferences."))?;
    if j["version"].as_u64() != Some(1) { return Err(Error::user("Unsupported preferences version.")); }
    let gamertag = j["gamertag"].as_str().ok_or_else(|| Error::user("Invalid saved gamertag."))?;
    if gamertag.len() > 128 { return Err(Error::user("Saved gamertag too long.")); }
    let read_path = |name: &str| -> Result<Option<PathBuf>> {
        if j[name].is_null() { return Ok(None); }
        let p = j[name].as_str().map(PathBuf::from).filter(|p| p.is_absolute())
            .ok_or_else(|| Error::user("Invalid saved folder."))?;
        Ok(Some(p))
    };
    Ok(Some(Choices { gamertag: gamertag.to_owned(), folder: read_path("folder")?, data: read_path("data")? }))
}
fn write_at(file: &Path, choices: &Choices) -> Result<()> {
    let parent = file.parent().ok_or_else(|| Error::user("Invalid settings path."))?;
    if !parent.exists() { fs::create_dir(parent)?; }
    plain(parent, true)?;
    match fs::symlink_metadata(file) {
        Ok(_) => plain(file, false)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
    }
    let folder_text = |p: &Option<PathBuf>| -> Result<Option<String>> {
        p.as_ref().map(|p| p.to_str().filter(|_| p.is_absolute()).map(str::to_owned)
            .ok_or_else(|| Error::user("Cannot remember this folder path."))).transpose()
    };
    let bytes = serde_json::to_vec_pretty(&serde_json::json!({
        "version": 1, "gamertag": choices.gamertag,
        "folder": folder_text(&choices.folder)?, "data": folder_text(&choices.data)?
    })).map_err(|e| Error::other(e.to_string()))?;
    if bytes.len() as u64 > LIMIT || choices.gamertag.len() > 128 {
        return Err(Error::user("Preferences are too long."));
    }
    let id: String = xbox::random_bytes(12).iter().map(|b| format!("{b:02x}")).collect();
    let temp = parent.join(format!("preferences-{id}.tmp"));
    let mut f = fs::OpenOptions::new().create_new(true).write(true).open(&temp)?;
    let result = (|| -> Result<()> {
        f.write_all(&bytes)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&temp, file)?;
        Ok(())
    })();
    if result.is_err() { let _ = fs::remove_file(&temp); }
    result
}
fn forget_at(file: &Path) -> Result<()> {
    let parent = file.parent().ok_or_else(|| Error::user("Invalid settings path."))?;
    if !parent.exists() { return Ok(()); }
    plain(parent, true)?;
    match fs::symlink_metadata(file) {
        Ok(_) => { plain(file, false)?; fs::remove_file(file)?; }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
    }
    Ok(())
}
pub fn load() -> Result<Option<Choices>> { read_at(&path()?) }
pub fn save(c: &Choices) -> Result<()> { write_at(&path()?, c) }
pub fn forget() -> Result<()> { forget_at(&path()?) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn choices_roundtrip_replace_and_forget() {
        let id: String = xbox::random_bytes(12).iter().map(|b| format!("{b:02x}")).collect();
        let dir = std::env::temp_dir().join(format!("arkadia-prefs-test-{id}"));
        fs::create_dir(&dir).unwrap();
        let file = dir.join("preferences.json");
        let mut choices = Choices { gamertag: "Test#1234".into(), folder: Some(dir.clone()), data: None };
        assert_eq!(read_at(&file).unwrap(), None);
        write_at(&file, &choices).unwrap();
        assert_eq!(read_at(&file).unwrap(), Some(choices.clone()));
        choices.gamertag = "Other".into();
        write_at(&file, &choices).unwrap();
        assert_eq!(read_at(&file).unwrap(), Some(choices));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::write(&file, vec![0; LIMIT as usize + 1]).unwrap();
        assert!(read_at(&file).is_err());
        forget_at(&file).unwrap();
        assert_eq!(read_at(&file).unwrap(), None);
        fs::remove_dir(&dir).unwrap();
    }
}
