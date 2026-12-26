# Arkadia Save Manager v0.1 — read-only preview

Created by [JT4G](https://jt4g.com).

A Windows x64 fork of [Noamb15 / GTA 6 Save to Anything](https://github.com/Noamb15/gta6-save-to-anything), based on upstream 4.0.1 / fc62bf3586dec33bb0ed19472dd04b52e853fb88. Original MIT license retained. JT4G's Arkadia preview focuses exclusively on exporting your own Xbox Series X|S GTA VI story saves to a PC emulator staging archive.

**Experimental: the Xbox app sign-in technique from upstream uses an unofficial Xbox Live interface. No guarantee of account or service compatibility. No real Xbox account has been used for the preview's automated tests.**

## Using the preview (Windows 11 x64)

1. Save your story progress on the Xbox and quit the game fully. Allow cloud sync to finish.
2. Sign in to the official Xbox app on Windows using the same account. Do not enter a Microsoft password or device code into Arkadia.
3. Open Arkadia Save Manager as a normal user, enter your expected gamertag, select your emulator (VODKA by default), and choose an existing private backup folder separate from the game/emulator. Read and acknowledge the warning.
4. Download. The app checks the gamertag before reading story saves, creates a unique output directory, stores original container blobs in Xbox-original-backup.zip, validates the story saves, and creates PC-story-saves.zip for staging. READ-ME.txt describes the results.
5. **Do not blindly replace your emulator's saves.** Close it, back up its entire save directory, and stage/import only the verified slot folders. For existing slots, the new version must be above the highest existing version. Retain your emulator profile, settings and other containers. Victory and Mandy's native importer may need the existing profile; the preview archive is not a complete restore package.

The cloud backup is private: container metadata may include account or device information. Do not publish it to GitHub. The program does not request a Microsoft password, code, or administrative elevation. The retained Xbox app helper runs under the installed app's identity and uses a process-scoped PowerShell invocation, with no persistent change to execution policy. It sends only GET requests to a fixed Xbox profile and this account's GTA VI storage; it rejects unsigned requests and all mutation methods. No telemetry, auto-update, automatic website requests, Xbox cloud uploads, deletion, lock management, or device-code sign-in is built into this executable. The JT4G credit opens the fixed homepage in your browser only when clicked. The original fork main branch is unchanged.

## Build

The Windows workflow on arkadia-dev runs cargo test --release --locked --lib, builds the one allowed binary with cargo build --release --locked --bin Arkadia-Save-Manager, and performs a non-network launch smoke test. It publishes the executable, the SHA-256 file, and this documentation as a GitHub Actions artifact.

The source retains the upstream Cargo.lock and dependency declarations to pin the exact upstream dependency graph; legacy frontends and network modules are absent from this branch. No cloud requests occur during automated tests. This is not a full third-party dependency audit or a real-account acceptance test. The executable is unsigned; a hash checks the exact build, not antivirus reputation or signing identity.

MIT © 2026 Noamb15. Arkadia modifications by JT4G.
