//! Victory's side: its fixed save layout (from Victory's save_share.rs), the slot files, and reading
//! this PC's Victory saves and profile.

use crate::asav::{joaat_signed, put_u32};
use crate::places::{self, env_dir};
use crate::{Error, Log, Result};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const TITLE_ID: &str = "7952987A";
pub const VICTORY_USER: &str = "0009000000000001"; // Victory's one player
pub const VICTORY_SCID: &str = "00000000-0000-0000-0000-00007952987a"; // GTA VI

pub fn zip_root() -> String {
    format!("saves/{}/{}/", VICTORY_USER, VICTORY_SCID)
}

pub fn fnv1a64(text: &str) -> u64 {
    let mut h: u64 = 0xCBF2_9CE4_8422_2325;
    for c in text.bytes() {
        h = (h ^ c as u64).wrapping_mul(0x0000_0100_0000_01B3);
    }
    h
}

pub fn slot_folder(name: &str) -> String {
    format!("{}~{:016x}", name, fnv1a64(name))
}

pub fn build_manifest(name: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for s in [name, name, "Save Game Data", "Save Game Header"] {
        out.extend_from_slice(&(s.len() as u32).to_le_bytes());
        out.extend_from_slice(s.as_bytes());
    }
    out
}

/// The 296-byte "Save Game Header" (file '1') for a slot whose data file ('0') is f0.
pub fn build_header_file(f0: &[u8]) -> Vec<u8> {
    let mut f1 = vec![0u8; 0x128];
    put_u32(&mut f1, 0x00, 6);
    put_u32(&mut f1, 0x04, f0.len() as u32);
    let h0 = joaat_signed(f0, 0);
    put_u32(&mut f1, 0x08, h0);
    f1[0x10..0x18].copy_from_slice(&f0[0x20..0x28]); // timestamp
    f1[0x18..0x1C].copy_from_slice(&f0[0x154..0x158]); // slot info
    f1[0x1C..0x20].copy_from_slice(&f0[0x18..0x1C]); // compressed size
    f1[0x20..0x24].copy_from_slice(&f0[0x1C..0x20]); // decompressed size
    f1[0x24..0x124].copy_from_slice(&f0[0x28..0x128]); // title (UTF-16)
    let mut h = 0u32;
    for (a, b) in [(0x10, 0x18), (0x24, 0x124), (0x18, 0x1C), (0x1C, 0x20), (0x20, 0x24), (0x08, 0x0C)] {
        h = joaat_signed(&f1[a..b], h);
    }
    put_u32(&mut f1, 0x0C, h);
    f1
}

/// The PC emulators this tool works with. All keep GTA VI's saves in the same Xbox layout
/// (<data>\7952987A\saves\<user>\<scid>\<Name>~<FNV-1a 64>\v<N>\{0, 1, manifest}) with the same files:
/// their save code (xgamesave.rs) is the same in every one of them (container folder names, manifest,
/// file names, and the "highest complete v<N> wins" rule). Only the data folder, the program name and how
/// saves get in differ. LarpCity also keeps a "blobs" file per version (and reads versions without it).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Emu {
    /// VIctory: imports a zip with F1 > IMPORT SAVE (paths start with "saves/")
    Victory,
    /// Mandy (Leonida launcher): Saves > Restore takes a zip whose paths start at the user folder
    Mandy,
    /// VODKA (skuza-oss/vodka): no save import, so saves are written into its save folder (after a backup)
    Vodka,
    /// LarpCity (larpcity/larp): like VODKA (VODKA uses LarpCity's save code), plus a "blobs" file per version
    LarpCity,
    /// MiniXS (Androtim/MiniXS): LarpCity's code, MiniXS.exe
    MiniXs,
    /// larp-amd (iceboerg00/larp-amd): a LarpCity fork for AMD cards
    LarpAmd,
    /// victory-bogdy (ByBogdy/victory-bogdy): a Victory fork; its PLAY_AMD launcher keeps its data in
    /// %LOCALAPPDATA%\VIctoryBogdy\data
    VictoryBogdy,
    /// JustCity (JustNowaa/JustCity): a Darner build with a home of its own, %LOCALAPPDATA%\JustCity (DARNER_DATA_DIR,
    /// DARNER_HOME, or the folder named in ev-klasoru.txt beside JustCity.exe)
    JustCity,
    /// VIctory-xmem (lobomfz/VIctory-xmem): a Victory fork with Victory's data folder
    VictoryXmem,
    /// Darner: Victory's sibling (DARNER_DATA_DIR, %LOCALAPPDATA%\darner\data)
    Darner,
    /// ReVIctory (ReTerryDavis/ReVIctory): a Victory fork with its own data folder,
    /// %LOCALAPPDATA%\revictory\data (VICTORY_DATA_DIR). Its default profile keeps the saves in data\...\saves.
    ReVictory,
    /// ReVictory-RDNA3 (VGLALALA/ReVictory-RDNA3): LarpCity's code without the blobs file (like VODKA); its
    /// launchers set LARP_DATA_DIR to the data folder in its own folder
    ReVictoryRdna3,
    /// kestrel-next (niansi12580/kestrel-next): larp-amd's save code; KN_DATA_DIR (its start script: the data
    /// folder in its own folder), else %LOCALAPPDATA%\kestrel-next\data (or an older %LOCALAPPDATA%\larp\data)
    KestrelNext,
    /// victory-rx580 (bymsec/victory-rx580): a victory-bogdy relative with Victory's data folder
    VictoryRx580,
    /// Leila (tshadofr/Leila): LarpCity's code renamed to leila; its launcher sets LEILA_DATA_DIR to
    /// <install folder>\data (default %LOCALAPPDATA%\Leila, set in %APPDATA%\Leila\config.json)
    Leila,
    /// ReVive (VictoryX-dev/Revive, formerly VictoryX): Victory's save code; its launcher sets VICTORYX_DATA_DIR
    /// to %LOCALAPPDATA%\VictoryX\game\data, or to game_data_dir in %LOCALAPPDATA%\VictoryX\launcher.toml
    ReVive,
    /// vodka-rdna (VGLALALA/vodka-rdna): VODKA for AMD cards, with VODKA's save code; its launcher keeps the data
    /// folder in %APPDATA%\app.vglalala.vodka-rdna, or where its launcher-config.json says
    VodkaRdna,
    /// DarlingLucia (Praisser/DarlingLucia): MiniXS's save code; its launcher keeps the data folder in
    /// %LOCALAPPDATA%\DarlingLucia, or where its launcher-settings.json says
    DarlingLucia,
    /// Gimmzy (GIMZZY larp): a LarpCity build given out privately; its V4 source has LarpCity's data folder and
    /// VODKA's save layout (no "blobs" file)
    Gimmzy,
    /// Kelvaroq (fablinoo/kelvaroq): VODKA's save layout; its launcher keeps the data folder in
    /// %LOCALAPPDATA%\Kelvaroq, or where its settings file says (a folder, or the player profile in use)
    Kelvaroq,
    /// yotikz (Kosko4578/yotikz): VODKA's save layout; its launcher keeps the data folder beside Yotikz.exe
    Yotikz,
    /// clancy-larp (ka1qux/clancy-larp, "Clancy"): VODKA's save layout with LarpCity's "blobs" file; its launcher
    /// keeps the data folder beside Clancy Launcher.exe, or where launcher.ini says (data_dir)
    ClancyLarp,
    /// PengVIn (a native Linux build, on Radicle): the same saves in ~/.local/share/PengVIn/saves, or where its
    /// config.toml says (paths.saves, also per profile)
    PengVin,
    /// larp-more-better (larp-more-better/larp-more-better): a LarpCity fork; its launcher keeps the data folder
    /// beside larp-launcher.exe
    LarpMoreBetter,
    /// Palmline (DismalWraps/Palmline): a LarpCity fork with the "blobs" file and a data folder of its own,
    /// %LOCALAPPDATA%\palmline\data
    Palmline,
    /// TEQUILA (neon-agi/tequila): VODKA's save layout; its launch.exe keeps the data folder in runner\data of its
    /// install folder (C:\Games\TEQUILA by default), tequila.exe on its own in %LOCALAPPDATA%\tequila\data
    Tequila,
    /// Any other build with the same save files: the user picks its data folder, and the saves already in it
    /// must read with this layout before anything is written
    Other,
}

impl Emu {
    /// Every emulator, in the order they are offered.
    pub const ALL: [Emu; 27] = [
        Emu::Victory,
        Emu::Mandy,
        Emu::Vodka,
        Emu::LarpCity,
        Emu::MiniXs,
        Emu::LarpAmd,
        Emu::VictoryBogdy,
        Emu::JustCity,
        Emu::VictoryXmem,
        Emu::Darner,
        Emu::ReVictory,
        Emu::ReVictoryRdna3,
        Emu::KestrelNext,
        Emu::VictoryRx580,
        Emu::Leila,
        Emu::ReVive,
        Emu::VodkaRdna,
        Emu::DarlingLucia,
        Emu::Gimmzy,
        Emu::Kelvaroq,
        Emu::Yotikz,
        Emu::ClancyLarp,
        Emu::PengVin,
        Emu::LarpMoreBetter,
        Emu::Palmline,
        Emu::Tequila,
        Emu::Other,
    ];

    /// A short lowercase name for settings and the command line (--from vodka, --to larpcity).
    pub fn key(self) -> &'static str {
        match self {
            Emu::Victory => "victory",
            Emu::Mandy => "mandy",
            Emu::Vodka => "vodka",
            Emu::LarpCity => "larpcity",
            Emu::MiniXs => "minixs",
            Emu::LarpAmd => "larp-amd",
            Emu::VictoryBogdy => "victory-bogdy",
            Emu::JustCity => "justcity",
            Emu::VictoryXmem => "victory-xmem",
            Emu::Darner => "darner",
            Emu::ReVictory => "revictory",
            Emu::ReVictoryRdna3 => "revictory-rdna3",
            Emu::KestrelNext => "kestrel-next",
            Emu::VictoryRx580 => "victory-rx580",
            Emu::Leila => "leila",
            Emu::ReVive => "revive",
            Emu::VodkaRdna => "vodka-rdna",
            Emu::DarlingLucia => "darlinglucia",
            Emu::Gimmzy => "gimmzy",
            Emu::Kelvaroq => "kelvaroq",
            Emu::Yotikz => "yotikz",
            Emu::ClancyLarp => "clancy-larp",
            Emu::PengVin => "pengvin",
            Emu::LarpMoreBetter => "larp-more-better",
            Emu::Palmline => "palmline",
            Emu::Tequila => "tequila",
            Emu::Other => "other",
        }
    }
    /// The emulator for a key (also "larp" for LarpCity, "leonida" for Mandy, "bogdy", "xmem", "rdna3",
    /// "kestrel", "rx580", "victoryx" for ReVive, "vodkardna", "gimzzy" for Gimmzy, "clancy", "lmb").
    pub fn from_key(k: &str) -> Option<Emu> {
        let k = k.trim().trim_start_matches('-').to_lowercase();
        let alias = match k.as_str() {
            "larp" => Some(Emu::LarpCity),
            "leonida" => Some(Emu::Mandy),
            "bogdy" => Some(Emu::VictoryBogdy),
            "xmem" | "vxmem" => Some(Emu::VictoryXmem),
            "rdna3" => Some(Emu::ReVictoryRdna3),
            "kestrel" => Some(Emu::KestrelNext),
            "rx580" => Some(Emu::VictoryRx580),
            "victoryx" => Some(Emu::ReVive),
            "vodkardna" => Some(Emu::VodkaRdna),
            "gimzzy" => Some(Emu::Gimmzy),
            "clancy" | "clancylarp" => Some(Emu::ClancyLarp),
            "lmb" | "larpmorebetter" => Some(Emu::LarpMoreBetter),
            _ => None,
        };
        alias.or_else(|| Emu::ALL.into_iter().find(|e| e.key() == k))
    }
    /// The name as people write it (in messages).
    pub fn display(self) -> &'static str {
        match self {
            Emu::Victory => "Victory",
            Emu::Mandy => "Mandy",
            Emu::Vodka => "VODKA",
            Emu::LarpCity => "LarpCity",
            Emu::MiniXs => "MiniXS",
            Emu::LarpAmd => "larp-amd",
            Emu::VictoryBogdy => "victory-bogdy",
            Emu::JustCity => "JustCity",
            Emu::VictoryXmem => "VIctory-xmem",
            Emu::Darner => "Darner",
            Emu::ReVictory => "ReVIctory",
            Emu::ReVictoryRdna3 => "ReVictory-RDNA3",
            Emu::KestrelNext => "kestrel-next",
            Emu::VictoryRx580 => "victory-rx580",
            Emu::Leila => "Leila",
            Emu::ReVive => "ReVive",
            Emu::VodkaRdna => "vodka-rdna",
            Emu::DarlingLucia => "DarlingLucia",
            Emu::Gimmzy => "Gimmzy",
            Emu::Kelvaroq => "Kelvaroq",
            Emu::Yotikz => "yotikz",
            Emu::ClancyLarp => "clancy-larp",
            Emu::PengVin => "PengVIn",
            Emu::LarpMoreBetter => "larp-more-better",
            Emu::Palmline => "Palmline",
            Emu::Tequila => "TEQUILA",
            Emu::Other => "your emulator",
        }
    }
    /// False for the two with a save import of their own (Victory's F1 > IMPORT SAVE, Mandy's Saves >
    /// Restore), which get a zip. All others get the saves straight into their save folder, after a backup.
    pub fn is_direct(self) -> bool {
        !matches!(self, Emu::Victory | Emu::Mandy)
    }
    /// True when the saves written for it carry LarpCity's "blobs" file (the number of blobs, u32 LE).
    pub fn writes_blobs(self) -> bool {
        matches!(self, Emu::LarpCity | Emu::ClancyLarp | Emu::Palmline)
    }
}
