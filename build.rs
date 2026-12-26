//! Puts each app's icon and Windows file details (name, version, author) into its .exe.

use std::path::Path;

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let version = env!("CARGO_PKG_VERSION");
    let nums: Vec<u16> = version.split('.').map(|n| n.parse().unwrap_or(0)).collect();
    let (a, b, c) = (nums.first().copied().unwrap_or(0), nums.get(1).copied().unwrap_or(0), nums.get(2).copied().unwrap_or(0));
    let out = std::env::var("OUT_DIR").unwrap();
    for (bin, desc) in [
        ("Arkadia-Save-Manager", "Arkadia Save Manager - Xbox export and VODKA local save manager"),
    ] {
        let rc = format!(
            r#"1 VERSIONINFO
FILEVERSION {a},{b},{c},0
PRODUCTVERSION {a},{b},{c},0
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "CompanyName", "JT4G"
      VALUE "FileDescription", "{desc}"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "{bin}"
      VALUE "LegalCopyright", "MIT License - made by Noamb15"
      VALUE "OriginalFilename", "{bin}.exe"
      VALUE "ProductName", "Arkadia Save Manager"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        );
        let rc_path = Path::new(&out).join(format!("{}.rc", bin));
        std::fs::write(&rc_path, rc).unwrap();
        embed_resource::compile_for(&rc_path, [bin], embed_resource::NONE).manifest_required().unwrap();
    }
    println!("cargo:rerun-if-changed=build.rs");
}
