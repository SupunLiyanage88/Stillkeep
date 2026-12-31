# Stillkeep

Stillkeep is an offline desktop vault for organizing and previewing private files on one computer. It uses a Tauri 2 shell with a vanilla TypeScript frontend and a Rust backend, and stores imported files in a local SQLite vault.

The app encrypts file contents, file metadata, folder names, profile names, and saved links before they are written to the vault database. It does not use a cloud account or upload data to a remote service.

## Features

- Passphrase-protected vault creation and unlock
- Encrypted import of individual files and complete folders
- Drag-and-drop import with native file and folder dialogs
- Folder hierarchy, search, grid/list views, and file categories
- Profiles for grouping files and links by person or context
- Saved links associated with one or more profiles
- Image and video previews, thumbnails, photo zoom/rotation, and text preview
- Export of a selected item as an unencrypted copy
- Passphrase change for an unlocked vault
- Dark and light appearance
- Native Windows packaging through Tauri/Wix/MSI/NSIS

## Technology

| Area | Technology |
| --- | --- |
| Desktop shell | Tauri 2 |
| Frontend | HTML, CSS, vanilla TypeScript |
| Frontend build | Vite 8 |
| Backend | Rust 2024 edition |
| Local storage | SQLite through bundled `rusqlite` |
| Cryptography | `libsodium-rs` / libsodium |
| Media and images | Tauri media protocol, PNG/raster decoding, WebView2 video playback |

## How it works

### Vault storage

On Windows, the vault database is stored at:

```text
%LOCALAPPDATA%\com.stillkeep.app\stillkeep.db
```

The database contains:

- A vault header with a vault ID, Argon2id parameters, salt, wrap nonce, and wrapped master key
- Encrypted file names and metadata
- Encrypted 64 KiB file chunks
- Encrypted folder and organization metadata
- Encrypted profile and saved-link metadata

The plaintext master key is never stored in the database. The SQLite connection and session keys are held only while the vault is unlocked.

### Cryptography

Stillkeep uses:

- Argon2id to derive a passphrase wrapping key
- XChaCha20-Poly1305 to wrap the random 32-byte master key
- KDF subkeys derived from the master key
- XChaCha20-Poly1305 AEAD for metadata
- libsodium secret streams for chunked file data

The implementation also authenticates file metadata and chunk AAD, detects damaged or tampered records, and zeroises key buffers on supported paths. A lost passphrase cannot be recovered.

## Repository layout

```text
Stillkeep/
├── README.md
├── BUILD_GUIDE.md
├── app/
│   ├── src/                    # Frontend UI and TypeScript modules
│   │   ├── main.ts             # App state and main vault workflows
│   │   ├── media.ts            # Image/video loading and thumbnails
│   │   ├── profiles.ts         # Profile models and tab/crop helpers
│   │   ├── profile-ui.ts       # Profile editors and profile UI
│   │   ├── link-ui.ts          # Saved-link editor
│   │   ├── drag-drop.ts        # Native drag/drop events
│   │   └── styles.css          # Application styles
│   ├── src-tauri/
│   │   ├── src/
│   │   │   ├── lib.rs          # Tauri setup and command registration
│   │   │   ├── playback.rs     # Authenticated media protocol
│   │   │   ├── raster.rs       # Large image raster decoding
│   │   │   └── vault/
│   │   │       ├── crypto.rs   # Cryptographic primitives
│   │   │       ├── mod.rs      # Vault state and error model
│   │   │       └── store/      # SQLite, imports, folders, profiles, links
│   │   ├── tests/              # Rust integration tests
│   │   ├── capabilities/       # Tauri capabilities
│   │   └── tauri.conf.json     # Tauri product and bundle configuration
│   └── tests/                  # Frontend Node test files
└── docs/superpowers/plans/     # Development implementation plans
```

## Prerequisites

On Windows:

- Windows 10 or later
- WebView2 Runtime
- Node.js with npm
- Rust stable with the MSVC toolchain
- Visual Studio C++ Build Tools with Desktop development with C++ and a Windows SDK

On other platforms, install the platform prerequisites listed in the Tauri 2 documentation.

Use an IDE setup similar to VS Code with the Tauri and rust-analyzer extensions.

## Getting started

Install frontend dependencies:

```powershell
cd app
npm ci
```

Start the desktop app in development mode:

```powershell
npm run tauri dev
```

Tauri starts the Vite server on port `1420`, waits for the frontend, and opens the native desktop window.

## Build

Build the frontend and create the native application bundles:

```powershell
cd app
npm run tauri build
```

Frontend-only build:

```powershell
cd app
npm run build
```

Release artifacts are written below `app/src-tauri/target/release/bundle/`.

## Testing

Frontend tests use Node's built-in test runner:

```powershell
cd app
node --test tests/*.test.mjs
```

Rust integration tests:

```powershell
cargo test --manifest-path app/src-tauri/Cargo.toml
```

Rust formatting and lint checks:

```powershell
cargo fmt --manifest-path app/src-tauri/Cargo.toml -- --check
cargo clippy --manifest-path app/src-tauri/Cargo.toml --locked --all-targets -- -D warnings
```

## Development notes

- Frontend-to-Rust calls use Tauri `invoke` commands registered in `app/src-tauri/src/lib.rs`.
- Native drag/drop paths are authorized against a short-lived, one-use drop session before import.
- The vault holds an unlocked state until `vault_lock` or app shutdown closes the database session.
- Export explicitly asks for confirmation because exported copies are unencrypted.
- The vault database is local to the current Windows user profile.
- Import leaves original source files untouched.

## Important limitations

- Losing the passphrase makes the existing vault inaccessible.
- The passphrase is not recoverable from the application or the master key.
- The Rust implementation currently contains a placeholder backup method. It should not be presented as a complete backup/export feature until the method creates a consistent encrypted copy.
- The app is primarily configured and tested for Windows; Tauri's cross-platform shell may require additional platform-specific validation.

## Security guidance

- Choose a strong, unique passphrase.
- Lock the vault when it is not in use.
- Keep a separate, trusted copy of important files.
- Be cautious when exporting encrypted items as unencrypted files.
- Do not share the vault database or passphrase together.
