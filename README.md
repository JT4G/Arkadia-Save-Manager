# Arkadia Save Manager v0.3 — preview

Created by [JT4G](https://jt4g.com).

A Windows x64 fork of [Noamb15 / GTA 6 Save to Anything](https://github.com/Noamb15/gta6-save-to-anything), based on upstream 4.0.1 / fc62bf3586dec33bb0ed19472dd04b52e853fb88. Original MIT license retained. Arkadia exports your own Xbox Series X|S GTA VI story saves to a PC emulator staging archive, and offers explicit, local-only VODKA import, backup and restore.

**Experimental: the Xbox app sign-in technique from upstream uses an unofficial Xbox Live interface. No guarantee of account or service compatibility. No real Xbox account has been used for the preview's automated tests.**

## Guided transfer (Windows 11 x64)

The application opens to **Guided transfer**. Follow five steps: prepare your account, download and verify, confirm the VODKA installation, back up and import, then launch the game. Advanced Download, Import, Backups & restore, and Help & FAQ remain available. Only opt-in gamertag and folder choices are remembered locally in `%LOCALAPPDATA%\ArkadiaSaveManager\preferences.json`; approvals are never saved. Turn off the checkbox or use Forget saved choices in Help to remove them.

### Advanced/manual workflow

1. Save your story progress on the Xbox and quit the game fully. Allow cloud sync to finish.
2. Sign in to the official Xbox app on Windows using the same account. Do not enter a Microsoft password or device code into Arkadia.
3. Open Arkadia Save Manager as a normal user, enter your expected gamertag, select your emulator (VODKA by default), and choose an existing private backup folder separate from the game/emulator. Read and acknowledge the warning.
4. Download. The app checks the gamertag before reading story saves, creates a unique output directory, stores original container blobs in Xbox-original-backup.zip, validates the story saves, and creates PC-story-saves.zip for staging. READ-ME.txt describes the results.
5. For VODKA, open **Import**, confirm the correct data folder and PC-story-saves.zip (the last VODKA export is selected automatically), completely quit VODKA and GTA VI, acknowledge the confirmation and choose **Back up & import saves**. Each archive slot is re-verified; Arkadia copies and hashes the entire existing save tree, then installs each imported story slot as a new version. Matching slots become active, while previous versions, profile and settings are retained. VODKA must have created its initial save layout first. Other emulators remain export-only; use their documented importer and retain the current profile.

## Local VODKA backups and restore

- The normal data folder is detected at `%APPDATA%\\app.skuza.vodka\\data`; choose a custom data folder if necessary. Direct local management is intended for VODKA only (the v0.1 manual import was tested by JT4G on v0.9.1).
- Backups are stored alongside, not inside, the active saves directory: `<data>\\7952987A\\arkadia-backups`. Every backup contains the complete `saves` tree and an SHA-256 inventory. Create a manual backup from **Backups & restore** at any time with VODKA and the game closed. Copy important backups to a separate drive for protection against disk failure.
- Restore only a v0.2+ local backup with its Arkadia manifest. The app verifies the selected backup, backs up the currently active saves, stages the selected save set and swaps it into place. The displaced original set is also retained. Restore includes emulator profile and settings; importing does not. Older manual backups and Xbox-original-backup.zip are not accepted by the restore UI.
- Close VODKA and GTA VI before any local operation and leave them closed until completion. Arkadia checks known process names, but cannot prevent you from relaunching the game or detect every custom executable. Do not force-quit during an import or restore. On error, retain the reported backup/staging folders and do not start the game until you have checked the result.

The cloud backup is private: container metadata may include account or device information. Do not publish it to GitHub. The program does not request a Microsoft password, code, or administrative elevation. The retained Xbox app helper runs under the installed app's identity and uses a process-scoped PowerShell invocation, with no persistent change to execution policy. It sends only GET requests to a fixed Xbox profile and this account's GTA VI storage; it rejects unsigned requests and all mutation methods. No telemetry, auto-update, automatic website requests, Xbox cloud uploads, deletion, lock management, or device-code sign-in is built into this executable. The JT4G credit opens the fixed homepage in your browser only when clicked. The original fork main branch is unchanged.

## Build

The Windows workflow on arkadia-dev runs cargo test --release --locked --lib, builds the one allowed binary with cargo build --release --locked --bin Arkadia-Save-Manager, and performs a non-network launch smoke test. It publishes the executable, the SHA-256 file, and this documentation as a GitHub Actions artifact.

The source retains the upstream Cargo.lock and dependency declarations to pin the exact upstream dependency graph; legacy frontends and network modules are absent from this branch. No cloud requests occur during automated tests. Local import, version preservation, restore, and rejection of invalid archives/backups are tested with synthetic saves. This is not a full third-party dependency audit or a real-account acceptance test; JT4G validated v0.2 download, backup and import on VODKA v0.9.1; the new guided interface requires real-world acceptance testing. The executable is unsigned; a hash checks the exact build, not antivirus reputation or signing identity.

MIT © 2026 Noamb15. Arkadia modifications by JT4G.
