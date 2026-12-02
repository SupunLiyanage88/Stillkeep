# Stillkeep — desktop file vault implementation plan

Build a local desktop vault with Rust and Tauri 2. A user creates a vault, unlocks it with a separate passphrase, imports a file, locks the app, and later opens the file inside Stillkeep. Someone who copies the locked database should need the passphrase to read file contents or filenames.

This is the specification and build order for the implementing agent. Start at step 1. Use disposable files until the release checks pass. Record the exact dependency versions, native platforms tested, and outstanding limitations in the project README.

## Product decisions

- Build and verify on Windows first. Keep the Rust storage core portable. Qualify macOS and Linux on their own runners before advertising support.
- Use a single local vault per OS user. Store it under Tauri's per-user local application data directory, outside the repository and its OneDrive folder. The repository holds source and documentation.
- Import by copying. Show “The original file stays where it is.” Earlier copies, cloud backups, thumbnails created by other programs, and exported files can remain readable.
- Store any regular file. Provide an in-app UTF-8 text viewer in the first release. For other formats show the filename, size and “Preview unavailable”. Provide an explicit user-confirmed Save a copy action so every supported import can be recovered in its original format.
- The passphrase is the only unlock method in this version. Explain during setup that losing it loses access. An encrypted backup protects against disk loss but still requires the passphrase.
- A locked vault can be copied, deleted or replaced with an older valid backup. File sizes, counts and modification patterns may be visible. Someone controlling the unlocked computer can capture input or displayed content. Avoid claims of app-exclusive decryption or guaranteed memory erasure.

## 1. Scaffold and prove the native build

- [ ] On Windows install stable Rust with the MSVC toolchain, Visual Studio C++ Build Tools with the Desktop development with C++ workload and Windows SDK, WebView2 Runtime, and a supported Node.js LTS with npm. Check `rustc -Vv`, `cargo -V`, `node -v` and `npm -v`. On other systems follow the Tauri prerequisites for that host. [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/)
- [ ] From the Stillkeep folder run the following. The app lives in the new child directory so scaffolding preserves this guide. Choose TypeScript, npm and Vanilla if prompted. Set the product name to Stillkeep and choose a stable application identifier before creating real vaults.

~~~powershell
npm create tauri-app@latest app -- --template vanilla-ts
cd app
npm install
npm run tauri dev
~~~

- [ ] Confirm the native window opens, then close it. Commit both npm and Cargo lockfiles. Add rusqlite with bundled SQLite and a safe libsodium binding such as alkali to the Rust crate. Build the cryptography dependency on Windows immediately and document any native prerequisites for that pinned version. Keep secrets in Rust. [Project generator](https://v2.tauri.app/start/create-project/) · [Alkali build options and API](https://docs.rs/alkali/latest/alkali/)

| Path under app/ | Responsibility |
| --- | --- |
| src/main.ts and index.html | Setup, unlock, file list, text preview and lock screens |
| src-tauri/src/lib.rs | App state, narrow commands, lock lifecycle and native dialogs |
| src-tauri/src/vault/crypto.rs | Password derivation, key wrapping and authenticated streams |
| src-tauri/src/vault/store.rs | Schema, transactions, import, read and consistent backup |
| src-tauri/src/vault/mod.rs | Locked/unlocked state and operations exposed to commands |
| src-tauri/tauri.conf.json and capabilities/ | Local window, permissions, CSP and packaging |
| src-tauri/tests/vault.rs | Public vault API tests using temporary directories and synthetic files |

## 2. Create and unlock a vault

- [ ] Write tests for create, close, reopen, wrong passphrase, damaged header and create-over-existing. Reopening with the right passphrase must work after a process restart. A failed unlock must leave the DB untouched and the state locked.
- [ ] Use SQLite with a single creation transaction and exclusive creation of a new destination. Keep a versioned header, one row per file, and a chunk table keyed by file ID and ordinal. Enable foreign keys. Use durable commits. SQLite must only receive public format fields and ciphertext, including in journals. Keep all filenames and MIME/type hints inside encrypted metadata.
- [ ] Generate a random 32-byte vault master key and random vault ID with libsodium. Derive a separate wrapping key from the passphrase and a fresh random salt using Argon2id v1.3. For format v1 fix the KDF profile to opslimit 3 and 64 MiB, record it in the header and benchmark unlock on the minimum target machine. Treat changes as versioned profiles. Reject unknown profiles before allocating memory.
- [ ] Wrap the master key with XChaCha20-Poly1305 authenticated encryption and a fresh random nonce. Authenticate the canonical public header fields as associated data, including version, vault ID, salt and KDF profile. Specify byte order, lengths and field order in a format note beside the implementation. Reject invalid lengths and unknown versions. Map failed authentication to “Incorrect passphrase or damaged vault.” Never recreate a vault after a read error.
- [ ] Hold the master key only for an unlocked session. Use the binding's protected key buffers and clear transient secrets promptly. Preserve passphrase bytes exactly, accept paste and long passphrases, reject empty input and confirm the passphrase on creation. Clear the webview input after submission. Implement passphrase change by reauthenticating and atomically rewrapping the same key with a fresh salt and nonce. Verify the old password fails on the updated vault and document that older backups still accept their previous password. [Password derivation](https://doc.libsodium.org/password_hashing/default_phf) · [Authenticated encryption](https://doc.libsodium.org/secret-key_cryptography/aead)

## 3. Import, authenticate and read files

- [ ] Derive separate metadata and stream keys from the master key using libsodium's subkey derivation API with fixed, documented domains. Assign each import a random 128-bit ID. Encrypt each metadata record with a fresh random nonce, binding the vault ID, file ID and purpose to authentication. Store the original display name and actual byte count inside it. Duplicate filenames must coexist. [Key derivation](https://doc.libsodium.org/key_derivation)
- [ ] Use a native picker owned by Rust. Open the selected source once, verify the opened handle is a regular file, and reject the vault database and its sidecars as sources. Stream 64 KiB blocks through libsodium secretstream with a fresh stream header per import. Bind vault ID and file ID as associated data for each record. Finish every stream with a separate empty FINAL record, including empty files. Write metadata, stream header and encrypted chunks inside one transaction. Commit only after successful finalization. Keep memory bounded independently of file size. [Encrypted streams](https://doc.libsodium.org/secret-key_cryptography/secretstream)
- [ ] Read chunks in ordinal order, check continuity, authenticate each record, require exactly one FINAL at the end and match the decoded byte count to authenticated metadata. Bound row and chunk lengths before allocation. Reject truncation, appended chunks, reordered records, cross-file swaps and malformed metadata. Treat stored display names as untrusted labels everywhere.
- [ ] Test empty files, exact chunk boundaries, binary bytes, Unicode and duplicate names, a file larger than memory buffers, disk-full errors and cancellation. Inject a failure mid-import and reopen the DB. Earlier files must be readable and the interrupted entry absent. Try two writers and verify clean serialization or a recoverable busy error.

## 4. Connect the desktop interface

- [ ] Expose only operations for vault status, create, unlock, lock, passphrase change, list, pick-and-import, preview by ID, pick-and-export by ID, and encrypted backup. Validate session state, ID and calling window in Rust on every sensitive request. Keep filesystem paths selected by native dialogs on the Rust side. Run long operations off the UI thread.
- [ ] Use a local, bundled frontend. Limit capabilities to the main window, configure application command permissions explicitly, and remove unused demo commands and plugins. Disable remote navigation. Apply a restrictive content security policy compatible with Tauri IPC. Exclude broad filesystem, shell and network access from the renderer. [Tauri capabilities](https://v2.tauri.app/security/capabilities/) · [Content security policy](https://v2.tauri.app/security/csp/)
- [ ] Start locked on every launch. Use keyboard-accessible controls, labelled passphrase fields, visible errors and focus restoration. List names only after unlock. Render preview text using textContent after authenticating the entire file. Cap text previews at 1 MiB and reject invalid UTF-8. Avoid creating plaintext temp files for preview, opening external viewers, or persisting previews, names or secrets in logs, local storage or crash reports.
- [ ] Export only after an explicit “Save an unencrypted copy” confirmation and native save dialog. Use a new destination, reject existing files and vault paths, and sanitize any suggested basename. Fully authenticate the stream in a stable read transaction before writing. Rewind within the same snapshot and write to an exclusively created destination, cleaning up incomplete output on handled errors. Explain that an interrupted export can leave plaintext at the selected location. Test that corrupt input creates no output and that cancellation preserves existing files.

## 5. Lock safely, including during an operation

- [ ] Add a manual Lock button, a five-minute inactivity deadline enforced in Rust, and immediate lock on OS session lock or suspend. Monitor actual user interaction rather than a heartbeat that keeps an unattended window unlocked. On Windows connect session and power notifications to the same lock operation. Before qualifying macOS or Linux, implement and test their corresponding native events.
- [ ] On lock invalidate the session generation, cancel workers, roll back pending imports, release keys and clear filenames and previews. Make preview responses and list results carry a generation. Discard stale results in the frontend even if they arrive after lock or after a new unlock. Block further sensitive operations until the previous session's workers finish cleanup. Handle close and restart as locked.
- [ ] Test with a fake clock, then lock Windows during preview and mid-import. Resume and verify the passphrase screen, no stale preview and no partial import. Repeat with manual lock while a preview response is in flight. Verify diagnostics contain neither a distinctive test filename nor its contents.

## 6. Back up and recover

- [ ] Create an encrypted backup through SQLite's online backup API to a new user-selected destination. Complete and close it before reporting success. Remove partial backups on handled failures. Keep backups encrypted under the current vault credentials. [SQLite backup API](https://sqlite.org/backup.html)
- [ ] Document restore for an empty installation. Quit Stillkeep, preserve any existing vault and its sidecars as a separate set, and place the completed backup at the documented local vault path in a clean directory. Never mix a backup with another database's journal or WAL files. Test restore on a clean OS user account with the correct passphrase and compare exported bytes with the source fixture. Also verify a wrong passphrase leaves the backup intact.

## 7. Verify and package

From app/ run the following after closing the development app. In automated builds use npm ci with the committed lockfile.

~~~powershell
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
cargo clippy --manifest-path src-tauri/Cargo.toml --locked --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml --locked
npm run build
npm run tauri build
~~~

- [ ] Install the generated bundle on a clean Windows machine. Exercise setup → import → preview → lock → restart → unlock → export → encrypted backup → restore. Compare SHA-256 hashes of the original and exported fixture with PowerShell Get-FileHash. Use a distinctive plaintext marker and filename and inspect the vault, sidecars, app logs and webview storage for accidental persistence. An absent marker is a regression check, not proof of security.
- [ ] Keep a synthetic v1 fixture with a public test passphrase and verify later builds can open it. Test damaged files, an unknown version and storage permission denial. Never migrate or overwrite an unrecognized vault on startup.
- [ ] Document installer location, tested OS versions, actual data path, format version, backup steps and what each test verified. Before distributing for sensitive real-world use, review the storage format, command permissions and key lifetime independently, check dependency advisories, and sign release packages with the publisher's own credentials. Record untested platforms explicitly.

**Completion evidence:** a clean install can recover every imported byte after restart and backup restore. A locked copy reveals neither original names nor readable content under the stated threat model. Wrong credentials, tampering, interruption and session-lock races produce the documented outcomes.
