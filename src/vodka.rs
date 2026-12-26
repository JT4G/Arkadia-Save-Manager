//! Local VODKA import/backup/restore. No network access or cloud writes.
use crate::{asav, params, victory, xbox, Error, Log, Result};
use sha2::{Digest, Sha256};
use zip::read::HasZipMetadata;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const MAX_FILE: u64 = 128 * 1024 * 1024;
const MAX_TOTAL: u64 = 1024 * 1024 * 1024;
const MAX_ENTRIES: usize = 8192;
const MANIFEST: &str = "ARKADIA-LOCAL-BACKUP-SHA256.json";
type Inventory = BTreeMap<String, (u64, String)>;
type Slots = BTreeMap<String, BTreeMap<String, Vec<u8>>>;

pub struct LocalResult {
    pub backup: PathBuf,
    pub message: String,
}

fn unique(parent: &Path, prefix: &str) -> Result<PathBuf> {
    let tail: String = xbox::random_bytes(8).iter().map(|b| format!("{b:02x}")).collect();
    let stamp = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S");
    let path = parent.join(format!("{prefix}-{stamp}-{tail}"));
    fs::create_dir(&path)?;
    Ok(path)
}

fn plain(path: &Path) -> Result<fs::Metadata> {
    let m = fs::symlink_metadata(path)?;
    let mut link = m.file_type().is_symlink();
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        link |= m.file_attributes() & 0x400 != 0;
    }
    if link || (!m.is_file() && !m.is_dir()) {
        return Err(Error::user(format!("Refusing link, junction or special file: {}", crate::show_path(path))));
    }
    Ok(m)
}

fn dir(path: &Path) -> Result<()> {
    if !plain(path)?.is_dir() { return Err(Error::user(format!("Not a folder: {}", crate::show_path(path)))); }
    Ok(())
}

fn slot_root(saves: &Path) -> PathBuf {
    saves.join(victory::VICTORY_USER).join(victory::VICTORY_SCID)
}

fn check_tree_layout(saves: &Path) -> Result<PathBuf> {
    dir(saves)?;
    let user = saves.join(victory::VICTORY_USER);
    dir(&user)?;
    let dest = slot_root(saves);
    dir(&dest)?;
    Ok(dest)
}

/// A chosen VODKA *data* directory must already have the known story-save layout.
pub fn title_dir(data: &Path) -> Result<PathBuf> {
    let base = fs::canonicalize(data)?;
    dir(&base)?;
    let title = base.join(victory::TITLE_ID);
    dir(&title)?;
    check_tree_layout(&title.join("saves"))?;
    Ok(title)
}

pub fn detect() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(p) = std::env::var_os("APPDATA") {
        roots.push(PathBuf::from(p).join("app.skuza.vodka").join("data"));
    }
    let mut seen = BTreeSet::new();
    roots.into_iter().filter(|p| title_dir(p).is_ok_and(|t| seen.insert(t))).collect()
}

pub fn backups(data: &Path) -> Result<Vec<PathBuf>> {
    let path = title_dir(data)?.join("arkadia-backups");
    if !path.exists() { return Ok(Vec::new()); }
    dir(&path)?;
    let mut out = Vec::new();
    for entry in fs::read_dir(&path)? {
        let entry = entry?;
        let p = entry.path();
        if entry.file_type()?.is_dir() && p.join(MANIFEST).is_file() && p.join("saves").is_dir() {
            out.push(p);
        }
    }
    out.sort();
    out.reverse();
    Ok(out)
}

#[cfg(all(windows, not(test)))]
fn ensure_closed() -> Result<()> {
    use std::os::windows::process::CommandExt;
    let root = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let out = std::process::Command::new(root.join("System32").join("tasklist.exe"))
        .args(["/FO", "CSV", "/NH"]).creation_flags(0x0800_0000).output()?;
    if !out.status.success() || out.stdout.is_empty() {
        return Err(Error::user("Could not check running programs. No local saves were changed."));
    }
    let text = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
    for name in ["vodka.exe","vodka-launcher.exe","larp.exe","minixs.exe","bandaid.exe","revictory-rdna3.exe","game_scarlett_master.exe"] {
        if text.contains(&format!("\"{name}\"")) {
            return Err(Error::user(format!("Close {name} and GTA VI completely before changing saves.")));
        }
    }
    Ok(())
}
#[cfg(all(not(windows), not(test)))]
fn ensure_closed() -> Result<()> { Err(Error::user("Direct VODKA save management is Windows-only.")) }
#[cfg(test)]
fn ensure_closed() -> Result<()> { Ok(()) }

fn digest(path: &Path, len: u64) -> Result<String> {
    if len > MAX_FILE { return Err(Error::user("A local save file is too large.")); }
    let mut f = File::open(path)?.take(MAX_FILE + 1);
    let mut h = Sha256::new();
    let mut n = 0u64;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let read = f.read(&mut buf)?;
        if read == 0 { break; }
        n += read as u64;
        h.update(&buf[..read]);
        if n > MAX_FILE { return Err(Error::user("A local save changed size.")); }
    }
    if n != len { return Err(Error::user("A local save changed while being read.")); }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

// Directory entries are included so restoration also preserves empty folders.
fn inventory(root: &Path) -> Result<Inventory> {
    fn walk(root: &Path, folder: &Path, out: &mut Inventory, total: &mut u64, depth: usize) -> Result<()> {
        if depth > 32 { return Err(Error::user("Save folder is nested too deeply.")); }
        for entry in fs::read_dir(folder)? {
            let p = entry?.path();
            let m = plain(&p)?;
            let rel = p.strip_prefix(root).map_err(|_| Error::other("Unsafe relative path"))?
                .to_str().ok_or_else(|| Error::user("Unsupported non-Unicode file name."))?.replace('\\', "/");
            if out.len() >= MAX_ENTRIES { return Err(Error::user("Too many local save files.")); }
            if m.is_dir() {
                out.insert(rel, (0, "dir".into()));
                walk(root, &p, out, total, depth + 1)?;
            } else {
                *total = total.checked_add(m.len()).ok_or_else(|| Error::user("Save tree too large."))?;
                if *total > MAX_TOTAL { return Err(Error::user("Local save tree exceeds 1 GiB.")); }
                out.insert(rel, (m.len(), digest(&p, m.len())?));
            }
        }
        Ok(())
    }
    dir(root)?;
    let mut result = BTreeMap::new();
    let mut total = 0u64;
    walk(root, root, &mut result, &mut total, 0)?;
    Ok(result)
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut f = OpenOptions::new().create_new(true).write(true).open(path)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    Ok(())
}

fn copy_verified(source: &Path, dest: &Path, expected: &Inventory) -> Result<()> {
    fs::create_dir(dest)?;
    for (rel, (size, hash)) in expected {
        let from = source.join(rel);
        let to = dest.join(rel);
        if hash == "dir" {
            dir(&from)?;
            fs::create_dir(&to)?;
        } else {
            if !plain(&from)?.is_file() { return Err(Error::user("Backup source changed.")); }
            let mut input = File::open(&from)?.take(MAX_FILE + 1);
            let mut output = OpenOptions::new().create_new(true).write(true).open(&to)?;
            let copied = std::io::copy(&mut input, &mut output)?;
            output.sync_all()?;
            drop(output);
            if copied != *size || digest(&to, *size)? != *hash { return Err(Error::user("Backup copy failed verification.")); }
        }
    }
    if inventory(source)? != *expected || inventory(dest)? != *expected {
        return Err(Error::user("Save folder changed or backup failed verification."));
    }
    Ok(())
}

fn backup_at(title: &Path, log: Log) -> Result<(PathBuf, Inventory)> {
    let source = title.join("saves");
    check_tree_layout(&source)?;
    let expected = inventory(&source)?;
    let parent = title.join("arkadia-backups");
    if !parent.exists() { fs::create_dir(&parent)?; }
    dir(&parent)?;
    let backup = unique(&parent, "VODKA-backup")?;
    copy_verified(&source, &backup.join("saves"), &expected)?;
    let json = serde_json::to_vec_pretty(&expected).map_err(|e| Error::other(e.to_string()))?;
    write_new(&backup.join(MANIFEST), &json)?;
    log(&format!("Verified local backup: {}", crate::show_path(&backup)));
    Ok((backup, expected))
}

pub fn backup_now(data: &Path, log: Log) -> Result<LocalResult> {
    ensure_closed()?;
    let title = title_dir(data)?;
    let (backup, inv) = backup_at(&title, log)?;
    let n = inv.values().filter(|(_, h)| h != "dir").count();
    Ok(LocalResult { backup, message: format!("Verified backup complete: {n} files.") })
}

fn read_archive(path: &Path) -> Result<Slots> {
    if !plain(path)?.is_file() || fs::metadata(path)?.len() > MAX_TOTAL { return Err(Error::user("Invalid or oversized PC save archive.")); }
    let mut archive = zip::ZipArchive::new(File::open(path)?)?;
    if archive.has_duplicate_names() || archive.len() > 300 { return Err(Error::user("Unexpected or duplicate archive entries.")); }
    let names = archive.file_names().map(|n| n.map(|s| s.into_owned())).collect::<std::result::Result<Vec<_>, _>>()?;
    if names.is_empty() || names.len() > 300 || names.len() != archive.len() { return Err(Error::user("Unexpected or duplicate archive entries.")); }
    let mut seen = BTreeSet::new();
    let mut slots = BTreeMap::<String, BTreeMap<String, Vec<u8>>>::new();
    let mut total = 0u64;
    for path in names {
        let p: Vec<_> = path.split('/').collect();
        if p.len() != 6 || p[0] != "saves" || p[1] != victory::VICTORY_USER || p[2] != victory::VICTORY_SCID || p[4] != "v1"
            || !matches!(p[5], "0" | "1" | "manifest") || !seen.insert(path.clone()) {
            return Err(Error::user("Select Arkadia's VODKA PC-story-saves.zip (story slots only)."));
        }
        let slot = p[3].split('~').next().unwrap_or("");
        if slot.len() != 8 || !slot.starts_with("SARC") || !slot.as_bytes()[4..].iter().all(u8::is_ascii_digit)
            || p[3] != victory::slot_folder(slot) {
            return Err(Error::user("Invalid story slot name or hash."));
        }
        let mut f = archive.by_name(&path)?;
        let size = f.size();
        total = total.checked_add(size).ok_or_else(|| Error::user("Archive too large."))?;
        if size == 0 || size > asav::MAX_SAVE as u64 || total > 256 * 1024 * 1024 {
            return Err(Error::user("Archive entry is empty or too large."));
        }
        let mut bytes = Vec::new();
        f.by_ref().take(size + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 != size { return Err(Error::user("Truncated archive entry.")); }
        slots.entry(slot.into()).or_default().insert(p[5].into(), bytes);
    }
    for (slot, files) in &slots {
        if files.len() != 3 { return Err(Error::user("Story slot missing files.")); }
        let raw = files.get("0").ok_or_else(|| Error::user("Missing story data."))?;
        let hdr = asav::parse_header(raw)?;
        if hdr.slot != *slot || hdr.version != 2 || hdr.flags != 0x180 || !hdr.checksum_ok || hdr.stored as usize != raw.len() {
            return Err(Error::user(format!("{slot}: invalid Xbox story save.")));
        }
        let report = asav::decrypt_save(&params::SAVE, raw)?;
        if !report.ok || report.tag_ok != Some(true) { return Err(Error::user(format!("{slot}: save integrity failed."))); }
        if files.get("1") != Some(&victory::build_header_file(raw)) || files.get("manifest") != Some(&victory::build_manifest(slot)) {
            return Err(Error::user(format!("{slot}: header or manifest mismatch.")));
        }
    }
    if slots.is_empty() { return Err(Error::user("No story slots to import.")); }
    Ok(slots)
}

fn next_version(path: &Path) -> Result<u64> {
    if !path.exists() { return Ok(1); }
    dir(path)?;
    let mut highest = 0u64;
    for entry in fs::read_dir(path)? {
        let p = entry?.path();
        dir(&p)?;
        let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
        let v = name.strip_prefix('v').filter(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
            .and_then(|n| n.parse::<u64>().ok()).ok_or_else(|| Error::user("An existing save version is unfamiliar or incomplete. No saves changed."))?;
        highest = highest.max(v);
    }
    highest.checked_add(1).ok_or_else(|| Error::user("Save version overflow."))
}

/// Import only story slots, using new version folders. Original profile/settings are untouched.
pub fn import(data: &Path, archive: &Path, log: Log) -> Result<LocalResult> {
    ensure_closed()?;
    let title = title_dir(data)?;
    let saves = title.join("saves");
    let dest = check_tree_layout(&saves)?;
    let slots = read_archive(archive)?;
    log(&format!("Re-verified {} story slots in archive.", slots.len()));
    let stage = unique(&title, "arkadia-import-stage")?;
    let mut plan = Vec::new();
    for (name, files) in &slots {
        let folder = dest.join(victory::slot_folder(name));
        let version = next_version(&folder)?;
        let staged = stage.join(victory::slot_folder(name));
        fs::create_dir(&staged)?;
        for (file, bytes) in files {
            let p = staged.join(file);
            write_new(&p, bytes)?;
            if fs::read(p)? != *bytes { return Err(Error::other("Staged save readback mismatch.")); }
        }
        plan.push((name.clone(), staged, folder, version));
    }
    let (backup, before) = backup_at(&title, log)?;
    ensure_closed()?;
    if inventory(&saves)? != before { return Err(Error::user("VODKA saves changed during preparation. Import stopped.")); }
    for (_, _, folder, version) in &plan {
        if next_version(folder)? != *version { return Err(Error::user("A save version changed. Import stopped.")); }
    }
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (name, staged, folder, version) in &plan {
        let target = folder.join(format!("v{version}"));
        let step = (|| -> Result<()> {
            if !folder.exists() { fs::create_dir(folder)?; }
            dir(folder)?;
            if target.exists() { return Err(Error::user("Destination version already exists.")); }
            fs::rename(staged, &target)?;
            Ok(())
        })();
        if let Err(e) = step {
            let mut rollback_ok = true;
            for (from, to) in moved.iter().rev() {
                if fs::rename(to, from).is_err() { rollback_ok = false; }
            }
            return Err(Error::user(format!("Import stopped: {e}. Rollback {}. Verified backup: {}", if rollback_ok {"completed"} else {"incomplete; do not start VODKA until restored"}, crate::show_path(&backup))));
        }
        moved.push((staged.clone(), target));
        log(&format!("{name}: installed as v{version}"));
    }
    let _ = fs::remove_dir(&stage); // our own empty staging directory only
    Ok(LocalResult { backup, message: format!("Installed {} verified story slots. Original save versions and profile retained.", plan.len()) })
}

/// Restore a checksummed Arkadia local backup as a complete save set. Keep both a verified
/// current backup and the original displaced active save tree. A failed rename is rolled back.
pub fn restore(data: &Path, selected: &Path, log: Log) -> Result<LocalResult> {
    ensure_closed()?;
    let title = title_dir(data)?;
    let saves = title.join("saves");
    let selected = fs::canonicalize(selected)?;
    dir(&selected)?;
    if selected.starts_with(&saves) { return Err(Error::user("Choose a backup outside the active saves folder.")); }
    let original = selected.join("saves");
    check_tree_layout(&original)?;
    let mf = selected.join(MANIFEST);
    if !plain(&mf)?.is_file() || fs::metadata(&mf)?.len() > 8 * 1024 * 1024 {
        return Err(Error::user("This is not a verified Arkadia v0.2+ local backup."));
    }
    let expected: Inventory = serde_json::from_slice(&fs::read(mf)?).map_err(|_| Error::user("Invalid local backup manifest."))?;
    if inventory(&original)? != expected { return Err(Error::user("Backup files do not match their SHA-256 manifest.")); }
    let stage = unique(&title, "arkadia-restore-stage")?;
    let staged = stage.join("saves");
    copy_verified(&original, &staged, &expected)?;
    let (backup, before) = backup_at(&title, log)?;
    let displaced = unique(&title, "arkadia-displaced")?;
    let old = displaced.join("saves");
    ensure_closed()?;
    if inventory(&saves)? != before { return Err(Error::user("VODKA saves changed during preparation. Restore stopped.")); }
    fs::rename(&saves, &old)?;
    if let Err(e) = fs::rename(&staged, &saves) {
        let rolled_back = fs::rename(&old, &saves).is_ok();
        return Err(Error::user(format!("Restore failed: {e}. Rollback {}. Original: {}. Verified backup: {}", if rolled_back {"completed"} else {"failed; do not start VODKA"}, crate::show_path(&old), crate::show_path(&backup))));
    }
    log(&format!("Previous active save tree retained: {}", crate::show_path(&old)));
    let _ = fs::remove_dir(&stage);
    Ok(LocalResult { backup, message: "Restored verified backup. Previous save set preserved.".into() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arkadia;
    fn fixture() -> (PathBuf, PathBuf) {
        let base = unique(&std::env::temp_dir(), "arkadia-local-test").unwrap();
        let data = base.join("data");
        let dest = slot_root(&data.join(victory::TITLE_ID).join("saves"));
        let old = dest.join(victory::slot_folder("SARC0015")).join("v42");
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("0"), b"old autosave").unwrap();
        let profile = dest.join("Player~333dc56ddffd8ea0").join("v8");
        fs::create_dir_all(&profile).unwrap();
        fs::write(profile.join("0"), b"profile").unwrap();
        let mut raw = vec![0; asav::HDR];
        raw[..4].copy_from_slice(b"ASAV");
        asav::put_u32(&mut raw, 4, 2);
        asav::put_u32(&mut raw, 0x10, 0x180);
        asav::put_u32(&mut raw, 0x14, asav::HDR as u32);
        asav::put_u32(&mut raw, 0x168, asav::HDR as u32);
        raw[0x128..0x130].copy_from_slice(b"SARC0015");
        let mut jsav = b"JSAV".to_vec();
        jsav.extend_from_slice(&3u32.to_le_bytes());
        jsav.extend_from_slice(&[0; 8]);
        jsav.extend_from_slice(br#"{"CodeSaveBlocks":[],"ScriptSaveBlocks":[]}"#);
        let bytes = asav::rebuild(&params::SAVE, &raw, &jsav).unwrap();
        let header = victory::build_header_file(&bytes);
        let c = xbox::CloudFile {
            file_name: "synthetic".into(), display_name: "synthetic".into(), entry: serde_json::json!({}),
            manifest: serde_json::json!({}), etag: "test".into(),
            atoms: vec![(xbox::DATA.into(), "a".into(), bytes), (xbox::HEADER.into(), "b".into(), header)],
        };
        let result = arkadia::export_snapshot(&[c], &base, victory::Emu::Vodka, &mut |_| {}).unwrap();
        (data, result.dir.join("PC-story-saves.zip"))
    }
    #[test]
    fn versioned_import_restore_preserves_profile_and_previous_saves() {
        let (data, archive) = fixture();
        let title = title_dir(&data).unwrap();
        let saves = title.join("saves");
        let dest = slot_root(&saves);
        let initial = inventory(&saves).unwrap();
        let report = import(&data, &archive, &mut |_| {}).unwrap();
        let old = dest.join(victory::slot_folder("SARC0015")).join("v42").join("0");
        assert_eq!(fs::read(&old).unwrap(), b"old autosave");
        assert!(dest.join(victory::slot_folder("SARC0015")).join("v43").join("0").is_file());
        assert_eq!(fs::read(dest.join("Player~333dc56ddffd8ea0/v8/0")).unwrap(), b"profile");
        let imported = inventory(&saves).unwrap();
        let restored = restore(&data, &report.backup, &mut |_| {}).unwrap();
        assert_eq!(inventory(&saves).unwrap(), initial);
        assert_eq!(inventory(&restored.backup.join("saves")).unwrap(), imported);
        fs::remove_dir_all(data.parent().unwrap()).unwrap();
    }
    #[test]
    fn bad_backup_and_bad_archive_do_not_change_active_saves() {
        let (data, _archive) = fixture();
        let saves = title_dir(&data).unwrap().join("saves");
        let before = inventory(&saves).unwrap();
        let report = backup_now(&data, &mut |_| {}).unwrap();
        let old = slot_root(&report.backup.join("saves")).join(victory::slot_folder("SARC0015")).join("v42").join("0");
        fs::write(old, b"tampered").unwrap();
        assert!(restore(&data, &report.backup, &mut |_| {}).is_err());
        let bad = data.parent().unwrap().join("bad.zip");
        fs::write(&bad, b"not a zip").unwrap();
        assert!(import(&data, &bad, &mut |_| {}).is_err());
        assert_eq!(inventory(&saves).unwrap(), before);
        fs::remove_dir_all(data.parent().unwrap()).unwrap();
    }
}
