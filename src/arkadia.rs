//! Local-only export. Nothing here discovers or modifies emulator folders.
use crate::{asav, params, victory, xbox, Error, Log, Result};
use crate::victory::Emu;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use zip::{ZipWriter, write::SimpleFileOptions, CompressionMethod};

pub struct Export {
    pub dir: PathBuf,
    pub count: usize,
    pub skipped: Vec<String>,
}

fn slot_name(s: &str) -> bool {
    s.len() == 8 && s.starts_with("SARC") && s.as_bytes()[4..].iter().all(u8::is_ascii_digit)
}

fn create_run(parent: &Path) -> Result<PathBuf> {
    if !parent.is_dir() { return Err(Error::user("Choose an existing backup folder.")); }
    let stamp = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S");
    let tail: String = xbox::random_bytes(8).iter().map(|b| format!("{b:02x}")).collect();
    let dir = parent.join(format!("Arkadia_{stamp}_{tail}"));
    fs::create_dir(&dir)?;
    Ok(dir)
}

fn zip_file(path: &Path, entries: &[(String, Vec<u8>)]) -> Result<()> {
    // The parent directory was just created, and create_new never truncates a file.
    let part = path.with_extension("part");
    let file = OpenOptions::new().write(true).create_new(true).open(&part)?;
    let mut z = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut names = BTreeSet::new();
    for (name, bytes) in entries {
        if !names.insert(name) { return Err(Error::other("Duplicate archive path.")); }
        z.start_file(name.as_str(), opts)?;
        z.write_all(bytes)?;
    }
    z.finish()?.sync_all()?;
    if path.exists() { return Err(Error::other("Output already exists.")); }
    fs::rename(part, path)?;
    Ok(())
}

/// Exact copy of the original cloud blobs, with a JSON index to preserve original names.
/// Server-supplied names never become paths on disk or in the archive.
fn backup(dir: &Path, snap: &[xbox::CloudFile]) -> Result<()> {
    let mut entries = Vec::new();
    for (i, c) in snap.iter().enumerate() {
        let root = format!("containers/{i:03}/");
        let mut atoms = Vec::new();
        for (j, (name, atom, bytes)) in c.atoms.iter().enumerate() {
            let file = format!("{j:03}.bin");
            atoms.push(serde_json::json!({"name": name, "atom": atom, "file": file}));
            entries.push((format!("{root}{file}"), bytes.clone()));
        }
        let info = serde_json::json!({
            "file_name": c.file_name, "display_name": c.display_name,
            "entry": c.entry, "manifest": c.manifest, "etag": c.etag, "blobs": atoms
        });
        entries.push((format!("{root}index.json"), serde_json::to_vec_pretty(&info).map_err(|e| Error::other(e.to_string()))?));
    }
    zip_file(&dir.join("Xbox-original-backup.zip"), &entries)
}

fn stage(snap: &[xbox::CloudFile], emu: Emu, log: Log) -> (Vec<(String, Vec<u8>)>, Vec<String>, usize) {
    let mut slots: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut rejected = BTreeSet::new();
    let mut skipped = Vec::new();
    for (i, c) in snap.iter().enumerate() {
        let Some(raw) = c.blob(xbox::DATA) else { continue; };
        let Ok(hdr) = asav::parse_header(raw) else {
            skipped.push(format!("Container {i}: unreadable save header"));
            continue;
        };
        if !slot_name(&hdr.slot) { continue; }
        let name = hdr.slot.clone();
        let checked = if hdr.version != 2 || hdr.flags != 0x180 || !hdr.checksum_ok {
            None
        } else {
            asav::decrypt_save(&params::SAVE, raw).ok().filter(|r| r.ok && r.tag_ok == Some(true))
                .and_then(|_| raw.get(..hdr.stored as usize)).map(|b| b.to_vec())
        };
        let Some(data) = checked else {
            skipped.push(format!("{name}: integrity check failed"));
            continue;
        };
        if rejected.contains(&name) { continue; }
        if let Some(old) = slots.get(&name) {
            if old != &data {
                slots.remove(&name);
                rejected.insert(name.clone());
                skipped.push(format!("{name}: conflicting cloud copies"));
            }
            continue;
        }
        // Version 2 is already the target format. Do not decrypt/re-encrypt the saved progress.
        if !c.blob(xbox::HEADER).is_some_and(|h| *h == victory::build_header_file(&data)) {
            log(&format!("{name}: companion header rebuilt from verified save data."));
        }
        slots.insert(name, data);
    }
    let mut entries = Vec::new();
    let root = if emu == Emu::Mandy {
        format!("{}/{}/", victory::VICTORY_USER, victory::VICTORY_SCID)
    } else { victory::zip_root() };
    for (name, data) in &slots {
        let base = format!("{root}{}/v1/", victory::slot_folder(name));
        entries.push((format!("{base}0"), data.clone()));
        entries.push((format!("{base}1"), victory::build_header_file(data)));
        entries.push((format!("{base}manifest"), victory::build_manifest(name)));
        if emu.writes_blobs() { entries.push((format!("{base}blobs"), 2u32.to_le_bytes().to_vec())); }
        log(&format!("{name}: verified"));
    }
    (entries, skipped, slots.len())
}

pub fn export_snapshot(snap: &[xbox::CloudFile], parent: &Path, emu: Emu, log: Log) -> Result<Export> {
    if snap.is_empty() { return Err(Error::user("No cloud containers found.")); }
    let dir = create_run(parent)?;
    backup(&dir, snap)?;
    log(&format!("Original backup saved: {}", crate::show_path(&dir.join("Xbox-original-backup.zip"))));
    let (mut entries, skipped, count) = stage(snap, emu, log);
    if count == 0 {
        return Err(Error::user(format!("No verified Xbox story saves. Original backup retained in {}", crate::show_path(&dir))));
    }
    // Staging package only; not a full restore archive.
    entries.sort_by(|a,b| a.0.cmp(&b.0));
    zip_file(&dir.join("PC-story-saves.zip"), &entries)?;
    let notes = format!(
        "Arkadia Save Manager v0.3 - preview (based on upstream 4.0.1)\r\n\
         Xbox-original-backup.zip: original cloud container blobs and index; keep privately.\r\n\
         PC-story-saves.zip: verified Xbox-format story slots for {}.\r\n\
         The download/export operation did not write any Xbox or emulator saves.\r\n\
         This is a STAGING archive, not a full emulator backup. It contains no emulator profile/settings.\r\n\
         For VODKA: close the emulator and game, then select this archive in Arkadia v0.3's Guided transfer or Import tab. The app verifies and backs up local saves before installing. For manual import, first back up the entire save directory.\r\n\
         Do NOT replace the whole emulator save directory or overwrite existing versions.\r\n\
         Match the existing emulator user/SCID and slot folders. For an existing slot use a new version above its highest version.\r\n\
         For Victory/Mandy verify importer requirements and retain the current profile before importing.\r\n\
         Verified slots: {count}\r\nSkipped: {}\r\n",
        emu.display(), if skipped.is_empty() { "none".into() } else { skipped.join("; ") });
    let mut f = OpenOptions::new().create_new(true).write(true).open(dir.join("READ-ME.txt"))?;
    f.write_all(notes.as_bytes())?;
    f.sync_all()?;
    Ok(Export { dir, count, skipped })
}

pub fn download_and_export(expected: &str, parent: &Path, emu: Emu, log: Log) -> Result<Export> {
    if !parent.is_dir() { return Err(Error::user("Choose an existing backup folder.")); }
    let snap = xbox::snapshot(expected, log)?;
    export_snapshot(&snap, parent, emu, log)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> xbox::CloudFile {
        let mut raw = vec![0; asav::HDR];
        raw[..4].copy_from_slice(b"ASAV");
        asav::put_u32(&mut raw, 4, 2);
        asav::put_u32(&mut raw, 0x10, 0x180);
        asav::put_u32(&mut raw, 0x14, asav::HDR as u32);
        asav::put_u32(&mut raw, 0x168, asav::HDR as u32);
        raw[0x128..0x130].copy_from_slice(b"SARC0000");
        let mut jsav = b"JSAV".to_vec();
        jsav.extend_from_slice(&3u32.to_le_bytes());
        jsav.extend_from_slice(&[0; 8]);
        jsav.extend_from_slice(br#"{"CodeSaveBlocks":[],"ScriptSaveBlocks":[]}"#);
        let data = asav::rebuild(&params::SAVE, &raw, &jsav).unwrap();
        let header = victory::build_header_file(&data);
        xbox::CloudFile {
            file_name: "../../malicious".to_string(), display_name: "Synthetic story".into(),
            entry: serde_json::json!({}), manifest: serde_json::json!({}), etag: "test".into(),
            atoms: vec![(xbox::DATA.into(), "a".into(), data), (xbox::HEADER.into(), "b".into(), header), ("../test".into(), "c".into(), vec![1,2,3])],
        }
    }
    #[test]
    fn verified_data_is_unchanged_and_corruption_is_rejected() {
        let mut c = fixture();
        let (files, skipped, count) = stage(std::slice::from_ref(&c), Emu::Vodka, &mut |_| {});
        assert_eq!(count, 1);
        assert!(skipped.is_empty());
        assert_eq!(&files.iter().find(|x| x.0.ends_with("/0")).unwrap().1, c.blob(xbox::DATA).unwrap());
        let last = c.atoms[0].2.len() - 1;
        c.atoms[0].2[last] ^= 1;
        assert_eq!(stage(&[c], Emu::Vodka, &mut |_| {}).2, 0);
    }
    #[test]
    fn backup_paths_are_generated_and_existing_files_unchanged() {
        let temp = std::env::temp_dir();
        let base = create_run(&temp).unwrap();
        fs::write(base.join("sentinel"), b"do not touch").unwrap();
        let out = export_snapshot(&[fixture()], &base, Emu::Vodka, &mut |_| {}).unwrap();
        let f = fs::File::open(out.dir.join("Xbox-original-backup.zip")).unwrap();
        let z = zip::ZipArchive::new(f).unwrap();
        assert!(z.file_names().all(|n| n.is_ok_and(|s| !s.contains("..") && s.starts_with("containers/"))));
        assert!(out.dir.join("PC-story-saves.zip").is_file());
        assert_eq!(fs::read(base.join("sentinel")).unwrap(), b"do not touch");
        fs::remove_dir_all(base).unwrap();
    }
    #[test]
    fn slot_paths_strict() {
        for s in ["SARC..01","SARC/000","SARC00001","sarc0000","SARC000X"] { assert!(!slot_name(s)); }
        assert!(slot_name("SARC0000"));
    }
}
