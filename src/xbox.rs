//! Arkadia read-only Xbox cloud client, adapted from Noamb15 (MIT).
//! The installed Xbox app sign-in is unofficial and may cease working.
//! There is no cloud mutation, code sign-in, alternate host or fake-cloud entry point in this build.
use crate::{Error, Log, Result};
use crate::victory::VICTORY_SCID;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

pub const SCID: &str = VICTORY_SCID;
pub const PFN: &str = "RockstarGamesInc.28872443D20A7_k2ss7vbb13xte";
const STORAGE: &str = "https://titlestorage.xboxlive.com/connectedstorage";
const CONTRACT: &str = "107";
pub const DATA: &str = "Save Game Data";
pub const HEADER: &str = "Save Game Header";
const XBOX_APP: &str = "Microsoft.GamingApp_8wekyb3d8bbwe";

/// Base64 (standard alphabet, padded).
pub fn b64(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        s.push(A[(n >> 18) as usize & 63] as char);
        s.push(A[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 { A[(n >> 6) as usize & 63] as char } else { '=' });
        s.push(if c.len() > 2 { A[n as usize & 63] as char } else { '=' });
    }
    s
}

/// Base64 back to bytes (whitespace ignored), or None.
pub fn unb64(text: &str) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        } as u32)
    };
    let clean: Vec<u8> = text.bytes().filter(|c| !c.is_ascii_whitespace()).collect();
    let body: Vec<u8> = clean.iter().copied().take_while(|c| *c != b'=').collect();
    let mut out = Vec::with_capacity(body.len() * 3 / 4);
    for c in body.chunks(4) {
        if c.len() == 1 {
            return None;
        }
        let mut n = 0u32;
        for (i, b) in c.iter().enumerate() {
            n |= val(*b)? << (18 - 6 * i);
        }
        out.push((n >> 16) as u8);
        if c.len() > 2 {
            out.push((n >> 8) as u8);
        }
        if c.len() > 3 {
            out.push(n as u8);
        }
    }
    Some(out)
}

/// Percent-encodes everything but letters, digits, "-._~" and `safe`.
pub fn quote(text: &str, safe: &str) -> String {
    let mut s = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) || safe.as_bytes().contains(&b) {
            s.push(b as char);
        } else {
            s.push_str(&format!("%{:02X}", b));
        }
    }
    s
}

/// Random bytes from the OS CSPRNG. Failure stops the operation.
pub fn random_bytes(n: usize) -> Vec<u8> {
    use ring::rand::SecureRandom;
    let mut bytes = vec![0; n];
    ring::rand::SystemRandom::new().fill(&mut bytes).expect("OS randomness unavailable");
    bytes
}

/// An atom reference without its ",binary" ending, lower case (the service writes them either way).
pub fn atom_id(r: &str) -> String {
    r.split(',').next().unwrap_or(r).trim().to_ascii_lowercase()
}

fn is_uuid(s: &str) -> bool {
    let p: Vec<&str> = s.split('-').collect();
    p.len() == 5 && [8, 4, 4, 4, 12].iter().zip(&p).all(|(n, x)| x.len() == *n && x.bytes().all(|c| c.is_ascii_hexdigit()))
}


struct Req {
    url: String,
    headers: Vec<(String, String)>,
    refresh: bool,
    fresh: bool,
}
struct Resp {
    status: u16,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}
trait Transport {
    fn send(&mut self, r: &Req) -> std::result::Result<Resp, String>;
    fn xuid(&self) -> &str;
    fn gamertag(&self) -> &str;
}
pub fn app_installed() -> bool {
    std::env::var_os("LOCALAPPDATA").map(|l| Path::new(&l).join("Packages").join(XBOX_APP).is_dir()).unwrap_or(false)
}

#[cfg(windows)]
mod broker {
    use super::{Req, Resp, Transport};
    use crate::{Error, Log, Result};
    use serde_json::{json, Value};
    use std::io::{BufRead, BufReader, Write};
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;

    const SCRIPT: &str = include_str!("xbox_broker.ps1");
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    pub struct Broker {
        reader: BufReader<std::fs::File>,
        writer: std::fs::File,
        xuid: String,
        gamertag: String,
        dir: PathBuf,
    }

    fn powershell() -> PathBuf {
        let root = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("C:\\Windows"));
        root.join("System32").join("WindowsPowerShell").join("v1.0").join("powershell.exe")
    }

    impl Broker {
        pub fn start(log: Log) -> Result<Broker> {
            if !super::app_installed() {
                return Err(Error::user(
                    "The Xbox app isn't installed on this PC.\nInstall it from the Microsoft Store, sign in with the account you play GTA VI on,\nthen press Convert again.",
                ));
            }
            log("Signing in with the Xbox app on this PC...");
            let id: String = super::random_bytes(16).iter().map(|b| format!("{:02x}", b)).collect();
            let pipe = format!("GTA6SaveToAnything-{}", id);
            let dir = std::env::temp_dir().join(format!("arkadia-save-xbox-{}", id));
            std::fs::create_dir(&dir)?;
            let script = dir.join("xbox-helper.ps1");
            let mut script_file = std::fs::OpenOptions::new().create_new(true).write(true).open(&script)?;
            script_file.write_all(SCRIPT.as_bytes())?;
            drop(script_file);
            let ps = powershell();
            let (s, p) = (script.to_string_lossy().to_string(), ps.to_string_lossy().to_string());
            if s.contains(['\'', '"']) || p.contains(['\'', '"']) {
                let _ = std::fs::remove_dir_all(&dir);
                return Err(Error::user("The temp folder's path has a quote in it, which the Xbox sign-in can't use. Set TEMP to a plain folder."));
            }
            let args = format!("-NoProfile -NonInteractive -ExecutionPolicy Bypass -WindowStyle Hidden -File \"{}\" -PipeName {}", s, pipe);
            let cmd = format!(
                "Invoke-CommandInDesktopPackage -PackageFamilyName '{}' -AppId 'Microsoft.Xbox.App' -Command '{}' -Args '{}' -PreventBreakaway -ErrorAction Stop",
                super::XBOX_APP,
                p,
                args
            );
            let out = std::process::Command::new(&ps)
                .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &cmd])
                .creation_flags(CREATE_NO_WINDOW)
                .output();
            match out {
                Ok(o) if o.status.success() => {}
                Ok(o) => {
                    let _ = std::fs::remove_dir_all(&dir);
                    let err = String::from_utf8_lossy(&o.stderr);
                    let _ = err;
                    let first = "Windows rejected the helper";
                    return Err(Error::user(format!(
                        "Couldn't start the Xbox sign-in inside the Xbox app ({}).\nUpdate the Xbox app and Gaming Services in the Microsoft Store, then try again.",
                        first.trim()
                    )));
                }
                Err(e) => {
                    let _ = std::fs::remove_dir_all(&dir);
                    return Err(Error::user(format!("Couldn't start Windows PowerShell for the Xbox sign-in ({}).", e)));
                }
            }
            let path = format!(r"\\.\pipe\{}", pipe);
            let started = std::time::Instant::now();
            let file = loop {
                match std::fs::OpenOptions::new().read(true).write(true).open(&path) {
                    Ok(f) => break f,
                    Err(_) if started.elapsed() < std::time::Duration::from_secs(45) => std::thread::sleep(std::time::Duration::from_millis(250)),
                    Err(_) => {
                        let _ = std::fs::remove_dir_all(&dir);
                        return Err(Error::user(
                            "The Xbox sign-in didn't start (no answer after 45 seconds).\nIf your PC blocks PowerShell scripts (a work or school PC), this can't work there.\nOtherwise update the Xbox app and try again.",
                        ));
                    }
                }
            };
            let writer = file.try_clone()?;
            let mut b = Broker { reader: BufReader::new(file), writer, xuid: String::new(), gamertag: String::new(), dir };
            let hello = b.read_line().map_err(|e| Error::user(format!("The Xbox sign-in stopped ({}).", e)))?;
            if hello.get("ok").and_then(|v| v.as_bool()) != Some(true) {
                let reason = hello.get("reason").and_then(|v| v.as_str()).unwrap_or("");
                let detail = hello.get("detail").and_then(|v| v.as_str()).unwrap_or("").to_string();
                return Err(Error::user(match reason {
                    "not_signed_in" if detail.contains("0x89245106") || detail.contains("not signed in") => {
                        "The Xbox app on this PC isn't signed in.\nOpen the Xbox app, sign in with the account you play GTA VI on (top left), then press Convert again.".to_string()
                    }
                    "not_signed_in" => format!(
                        "The Xbox app's sign-in didn't work ({}).\nOpen the Xbox app, check you're signed in with the account you play GTA VI on, then try again.",
                        detail
                    ),
                    "xbox_live" => format!("Xbox Live didn't accept the Xbox app's sign-in ({}).\nOpen the Xbox app, check it's signed in and online, then try again.", detail),
                    _ => format!("The Xbox app's sign-in couldn't be loaded ({}).\nUpdate the Xbox app and Gaming Services in the Microsoft Store, then try again.", detail),
                }));
            }
            b.xuid = hello.get("xuid").and_then(|v| v.as_str()).unwrap_or("").to_string();
            b.gamertag = hello.get("gamertag").and_then(|v| v.as_str()).unwrap_or("").to_string();
            if !(1..=20).contains(&b.xuid.len()) || !b.xuid.bytes().all(|c| c.is_ascii_digit()) {
                return Err(Error::other("The Xbox sign-in gave no account."));
            }
            Ok(b)
        }

        fn read_line(&mut self) -> std::result::Result<Value, String> {
            let mut line = String::new();
            match std::io::Read::take(&mut self.reader, 96 * 1024 * 1024).read_line(&mut line) {
                Ok(0) => Err("the helper closed".into()),
                Ok(_) => serde_json::from_str(line.trim()).map_err(|e| format!("bad answer: {}", e)),
                Err(e) => Err(e.to_string()),
            }
        }
    }

    impl Transport for Broker {
        fn send(&mut self, r: &Req) -> std::result::Result<Resp, String> {
            let mut headers = serde_json::Map::new();
            for (k, v) in &r.headers {
                headers.insert(k.clone(), Value::String(v.clone()));
            }
            let q = json!({"method": "GET", "url": r.url, "headers": headers, "body": "",
                           "sign": true, "refresh": r.refresh, "fresh": r.fresh});
            let mut line = q.to_string();
            line.push('\n');
            self.writer.write_all(line.as_bytes()).map_err(|e| format!("the helper stopped ({})", e))?;
            self.writer.flush().map_err(|e| e.to_string())?;
            let a = self.read_line()?;
            if let Some(e) = a.get("error").and_then(|v| v.as_str()) {
                return Err(e.to_string());
            }
            let status = a.get("status").and_then(|v| v.as_u64()).ok_or("an answer without a status")? as u16;
            let mut hs = BTreeMap::new();
            if let Some(h) = a.get("headers").and_then(|v| v.as_object()) {
                for (k, v) in h {
                    hs.insert(k.to_ascii_lowercase(), v.as_str().unwrap_or("").to_string());
                }
            }
            let body = super::unb64(a.get("body").and_then(|v| v.as_str()).unwrap_or("")).ok_or("an answer that isn't base64")?;
            Ok(Resp { status, headers: hs, body })
        }
        fn xuid(&self) -> &str {
            &self.xuid
        }
        fn gamertag(&self) -> &str {
            &self.gamertag
        }
    }

    use std::collections::BTreeMap;

    impl Drop for Broker {
        fn drop(&mut self) {
            let _ = self.writer.write_all(b"{\"close\":true}\n");
            let _ = self.writer.flush();
            // Closing the pipe ends the helper; do not wait for another reply.
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}


struct Cloud {
    t: Box<dyn Transport>,
    root: String,
}
/// One container in the cloud: its list entry, its manifest (name -> atom) and version, and its blobs.
pub struct CloudFile {
    pub file_name: String,
    pub display_name: String,
    pub entry: Value,
    pub manifest: Value,
    pub etag: String,
    /// (blob name, atom reference, bytes)
    pub atoms: Vec<(String, String, Vec<u8>)>,
}

impl CloudFile {
    pub(crate) fn blob(&self, name: &str) -> Option<&Vec<u8>> {
        self.atoms.iter().find(|a| a.0 == name).map(|a| &a.2)
    }
}

/// The (name, atom reference) pairs of a manifest, in either shape the service uses (a map or a list).
pub fn manifest_atoms(m: &Value) -> Result<Vec<(String, String)>> {
    let raw = m.get("atoms").or_else(|| m.get("Atoms")).ok_or_else(|| Error::other("an Xbox cloud save without a file list"))?;
    let mut out: Vec<(String, String)> = Vec::new();
    match raw {
        Value::Object(map) => {
            for (k, v) in map {
                out.push((k.clone(), v.as_str().unwrap_or("").to_string()));
            }
        }
        Value::Array(list) => {
            for item in list {
                let name = item.get("name").or_else(|| item.get("Name")).and_then(|v| v.as_str()).unwrap_or("");
                let atom = item.get("atom").or_else(|| item.get("Atom")).and_then(|v| v.as_str()).unwrap_or("");
                out.push((name.to_string(), atom.to_string()));
            }
        }
        _ => return Err(Error::other("an Xbox cloud save with a file list of an unknown shape")),
    }
    let mut seen = std::collections::BTreeSet::new();
    for (n, a) in &out {
        if n.is_empty() || !seen.insert(n.clone()) || !is_uuid(&atom_id(a)) {
            return Err(Error::other("an Xbox cloud save with a broken file list"));
        }
    }
    Ok(out)
}


impl Cloud {
    pub fn new(t: Box<dyn Transport>) -> Cloud {
        let root = format!("{}/users/xuid({})/scids/{}", STORAGE, t.xuid(), SCID);
        Cloud { t, root }
    }

    pub fn gamertag(&self) -> String {
        self.t.gamertag().to_string()
    }

    /// GET only: no method, request body, lock, or upload interface exists.
    fn call(&mut self, suffix: &str) -> Result<Resp> {
        let url = format!("{}{}", self.root, suffix);
        let headers: Vec<(String, String)> = vec![
            ("x-xbl-contract-version".into(), CONTRACT.into()),
            ("Accept".into(), "application/json, */*".into()),
            ("Accept-Language".into(), "en-US".into()),
            ("x-xbl-pfn".into(), PFN.into()),
            ("Accept-Encoding".into(), "identity".into()),
            ("MS-CV".into(), format!("{}.0", b64(&random_bytes(12)).trim_end_matches('='))),
        ];
        let mut req = Req { url, headers, refresh: false, fresh: false };
        let mut refreshed = false;
        for attempt in 1..=4u64 {
            match self.t.send(&req) {
                Err(e) if attempt < 4 => {
                    std::thread::sleep(std::time::Duration::from_secs(2 * attempt));
                    req.fresh = true;
                    let _ = e;
                }
                Err(e) => return Err(Error::user(format!("No answer from Xbox Live ({}).\nCheck your internet connection and try again.", e))),
                Ok(r) if r.status == 401 && !refreshed => {
                    refreshed = true;
                    req.refresh = true;
                }
                Ok(r) if attempt < 4 && (r.status == 429 || r.status >= 500) => {
                    let wait = r.headers.get("retry-after").and_then(|s| s.trim().parse::<u64>().ok()).unwrap_or(2 * attempt).clamp(1, 10);
                    std::thread::sleep(std::time::Duration::from_secs(wait));
                }
                Ok(r) => return Ok(r),
            }
        }
        Err(Error::user("Xbox Live is busy right now. Try again in a few minutes."))
    }

    fn expect(r: Resp, ok: &[u16], what: &str) -> Result<Resp> {
        if ok.contains(&r.status) {
            Ok(r)
        } else {
            Err(Error::user(format!("Xbox Live refused {} ({}).", what, format!("HTTP {}", r.status))))
        }
    }

    /// Every container in the cloud (their list entries), page by page.
    pub fn list(&mut self) -> Result<Vec<Value>> {
        let (mut out, mut names): (Vec<Value>, BTreeMap<String, Value>) = (Vec::new(), BTreeMap::new());
        let mut token: Option<String> = None;
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..16 {
            let mut q = "?maxItems=100".to_string();
            if let Some(t) = &token {
                q.push_str(&format!("&continuationToken={}", quote(t, "")));
            }
            let r = self.call(&q)?;
            // 404 on the first page: this account has no GTA VI cloud storage at all (it never saved GTA VI on an Xbox)
            if r.status == 404 && token.is_none() {
                return Ok(Vec::new());
            }
            let r = Self::expect(r, &[200], "the list of your cloud saves")?;
            let p: Value = serde_json::from_slice(&r.body).map_err(|_| Error::other("Xbox Live sent a save list this tool can't read"))?;
            let blobs = p.get("blobs").and_then(|b| b.as_array()).ok_or_else(|| Error::other("Xbox Live sent a save list without saves"))?;
            for c in blobs {
                let name = c.get("fileName").and_then(|n| n.as_str()).filter(|n| !n.is_empty()).ok_or_else(|| Error::other("a cloud save without a name"))?;
                match names.get(name) {
                    Some(old) if old == c => continue,
                    Some(_) => return Err(Error::user(format!("Your Xbox cloud has two different saves named {}. Stopping so nothing is mixed up.", name))),
                    None => {
                        names.insert(name.to_string(), c.clone());
                        out.push(c.clone());
                        if out.len() > 128 { return Err(Error::user("Too many cloud containers; stopped.")); }
                    }
                }
            }
            token = p.get("pagingInfo").and_then(|i| i.get("continuationToken")).and_then(|t| t.as_str()).filter(|t| !t.is_empty()).map(String::from);
            match &token {
                None => return Ok(out),
                Some(t) if !seen.insert(t.clone()) => return Err(Error::other("the Xbox cloud's save list repeats itself")),
                _ => {}
            }
        }
        Err(Error::other("the Xbox cloud's save list never ends"))
    }

    /// A container's manifest and version (ETag).
    pub fn manifest(&mut self, file_name: &str) -> Result<(Value, String)> {
        let r = self.call(&format!("/{}", quote(file_name, ",._-")))?;
        let r = Self::expect(r, &[200], &format!("reading the cloud save {}", file_name))?;
        let etag = r.headers.get("etag").cloned().unwrap_or_default();
        let m: Value = serde_json::from_slice(&r.body).map_err(|_| Error::other(format!("Xbox Live sent a file list for {} this tool can't read", file_name)))?;
        manifest_atoms(&m)?;
        Ok((m, etag))
    }

    /// One blob's bytes.
    pub fn download(&mut self, atom: &str) -> Result<Vec<u8>> {
        let id = if atom.contains(',') { atom.to_string() } else { format!("{},binary", atom) };
        let r = self.call(&format!("/{}", quote(&id, ",-")))?;
        Ok(Self::expect(r, &[200], "downloading a cloud save file")?.body)
    }

    /// Every container with all its blobs.
    pub fn snapshot(&mut self, log: Log) -> Result<Vec<CloudFile>> {
        let entries = self.list()?;
        let mut out = Vec::new();
        let mut total = 0usize;
        for entry in entries {
            let file_name = entry.get("fileName").and_then(|n| n.as_str()).unwrap_or("").to_string();
            let display_name = entry.get("displayName").and_then(|n| n.as_str()).unwrap_or("").to_string();
            let (manifest, etag) = self.manifest(&file_name)?;
            let mut atoms = Vec::new();
            let files = manifest_atoms(&manifest)?;
            if files.len() > 64 { return Err(Error::user("Too many files in a cloud container.")); }
            for (name, atom) in files {
                let bytes = self.download(&atom)?;
                total = total.checked_add(bytes.len()).ok_or_else(|| Error::user("Cloud backup too large."))?;
                if total > 256 * 1024 * 1024 { return Err(Error::user("Cloud backup exceeds 256 MiB.")); }
                atoms.push((name, atom, bytes));
            }
            let (after, after_etag) = self.manifest(&file_name)?;
            if after != manifest || after_etag != etag { return Err(Error::user("A cloud save changed during download. Quit the game, allow sync to finish and retry.")); }
            out.push(CloudFile { file_name, display_name, entry, manifest, etag, atoms });
        }
        log(&format!("  {} file(s) in GTA VI's cloud saves", out.len()));
        Ok(out)
    }


}

pub fn snapshot(expected: &str, log: Log) -> Result<Vec<CloudFile>> {
    if expected.trim().is_empty() {
        return Err(Error::user("Enter the gamertag you expect to use."));
    }
    #[cfg(windows)]
    {
        let mut cloud = Cloud::new(Box::new(broker::Broker::start(log)?));
        let actual = cloud.gamertag();
        if !actual.eq_ignore_ascii_case(expected.trim()) {
            return Err(Error::user(format!("The Xbox app is signed in as {} instead. No game saves were read.", actual)));
        }
        log("Gamertag matched. Reading cloud saves (read-only)...");
        let out = cloud.snapshot(log)?;
        if out.is_empty() { return Err(Error::user("No GTA VI cloud saves found. Save and quit on Xbox, then allow the cloud sync to finish.")); }
        Ok(out)
    }
    #[cfg(not(windows))]
    { let _ = log; Err(Error::user("Xbox app sign-in requires Windows.")) }
}
