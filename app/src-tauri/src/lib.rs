use std::path::{Path, PathBuf};

use tauri_plugin_dialog::DialogExt;
use tauri::{State, command, AppHandle};

mod vault;

// Re-export vault types for integration tests.
pub use vault::{VaultManager, VaultState, VaultError};
pub use vault::store::{VaultStore, Vault, FileInfo};

// ---------------------------------------------------------------------------
// App state
// ---------------------------------------------------------------------------

pub struct AppState {
    pub manager: VaultManager,
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

#[command]
fn vault_status(state: State<AppState>) -> Result<StatusOut, VaultError> {
    let mgr = &state.manager;
    let generation = mgr.state.lock().unwrap().generation();
    Ok(StatusOut {
        locked: !mgr.is_unlocked(),
        generation,
    })
}

#[command]
fn vault_create(
    state: State<AppState>,
    passphrase: String,
    confirm: String,
) -> Result<CreateOut, VaultError> {
    let mgr = &state.manager;
    {
        let st = mgr.state.lock().unwrap();
        if matches!(*st, VaultState::Unlocked(_)) {
            return Err(VaultError::AlreadyUnlocked);
        }
    }
    if passphrase.is_empty() {
        return Err(VaultError::EmptyPassphrase);
    }
    if passphrase != confirm {
        return Err(VaultError::PassphraseMismatch);
    }
    vault::store::VaultStore::create(mgr.path.clone(), passphrase.as_bytes())?;
    Ok(CreateOut { ok: true })
}

#[command]
fn vault_unlock(state: State<AppState>, passphrase: String) -> Result<UnlockOut, VaultError> {
    let mgr = &state.manager;
    let path = mgr.vault_path();

    if !path.exists() {
        return Err(VaultError::DamagedVault("No vault found at this location.".into()));
    }

    // Re-open the database and derive the session keys.
    let store = vault::store::VaultStore::open(path.to_path_buf(), passphrase.as_bytes())?;

    // Bump the session generation so any in-flight results from a previous
    // session are discarded by the frontend.
    let mut generation_lock = mgr.generation.lock().unwrap();
    *generation_lock += 1;
    let generation = *generation_lock;

    let vault = vault::store::Vault { store, generation };

    {
        let mut st = mgr.state.lock().unwrap();
        *st = VaultState::Unlocked(vault);
    }

    Ok(UnlockOut { generation })
}

#[command]
fn vault_lock(state: State<AppState>) -> Result<LockOut, VaultError> {
    let mgr = &state.manager;
    let mut st = mgr.state.lock().unwrap();
    match *st {
        VaultState::Locked => return Err(VaultError::Locked),
        VaultState::Unlocked(_) => {
            // Dropping the Vault closes the database and zeroises the keys.
            *st = VaultState::Locked;
        }
    }
    Ok(LockOut { ok: true })
}

#[command]
fn vault_change_passphrase(
    state: State<AppState>,
    old_passphrase: String,
    new_passphrase: String,
    confirm: String,
) -> Result<ChangeOut, VaultError> {
    let mgr = &state.manager;
    if new_passphrase != confirm {
        return Err(VaultError::PassphraseMismatch);
    }
    let mut st = mgr.state.lock().unwrap();
    let vault = match &mut *st {
        VaultState::Unlocked(v) => v,
        VaultState::Locked => return Err(VaultError::Locked),
    };
    vault.change_passphrase(
        old_passphrase.as_bytes(),
        new_passphrase.as_bytes(),
    )?;
    Ok(ChangeOut { ok: true })
}

#[command]
fn vault_list(state: State<AppState>) -> Result<FileListOut, VaultError> {
    let mgr = &state.manager;
    let st = mgr.state.lock().unwrap();
    let vault = match &*st {
        VaultState::Unlocked(v) => v,
        VaultState::Locked => return Err(VaultError::Locked),
    };
    let files = vault.list_files()?;
    Ok(FileListOut { files })
}

#[command]
fn vault_import(state: State<AppState>, app: AppHandle) -> Result<ImportOut, VaultError> {
    let mgr = &state.manager;
    let mut st = mgr.state.lock().unwrap();
    let vault = match &mut *st {
        VaultState::Unlocked(v) => v,
        VaultState::Locked => return Err(VaultError::Locked),
    };

    let file_dialog = app.dialog().file().blocking_pick_file();
    let path = match file_dialog {
        Some(f) => f.into_path().map_err(|e| VaultError::IoError(e.to_string()))?,
        None => return Err(VaultError::Cancelled),
    };

    // Reject the vault database and its WAL/-shm sidecars as import sources.
    let vault_path = mgr.vault_path();
    let sidecars = sidecar_paths(vault_path);
    if path.as_path() == vault_path || sidecars.iter().any(|s| s.as_path() == path.as_path()) {
        return Err(VaultError::IoError(
            "Importing the vault database or its sidecars is not allowed.".into(),
        ));
    }

    // Reject any other file under the vault directory (defensive).
    if let Some(parent) = vault_path.parent() {
        if path.starts_with(&parent) {
            return Err(VaultError::IoError(
                "Importing files from the vault directory is not allowed.".into(),
            ));
        }
    }

    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("import").to_string();
    let info = vault.import_file(&path, &file_name)?;
    Ok(ImportOut { id: hex(&info.id), name: info.name })
}

#[command]
fn vault_preview(state: State<AppState>, id_hex: String) -> Result<PreviewOut, VaultError> {
    let mgr = &state.manager;
    let id = hex_decode(&id_hex)?;
    let st = mgr.state.lock().unwrap();
    let vault = match &*st {
        VaultState::Unlocked(v) => v,
        VaultState::Locked => return Err(VaultError::Locked),
    };
    let text = vault.preview_file(&id)?;
    let text_str = match text {
        Some(bytes) => String::from_utf8(bytes)
            .map_err(|_| VaultError::PreviewUnavailable)?,
        None => return Err(VaultError::PreviewUnavailable),
    };
    Ok(PreviewOut { text: text_str })
}

#[command]
fn vault_export(
    state: State<AppState>,
    app: AppHandle,
    id_hex: String,
) -> Result<ExportOut, VaultError> {
    let mgr = &state.manager;
    let st = mgr.state.lock().unwrap();
    let vault = match &*st {
        VaultState::Unlocked(v) => v,
        VaultState::Locked => return Err(VaultError::Locked),
    };

    let id = hex_decode(&id_hex)?;

    // Suggested basename: sanitise the stored name, drop path separators, avoid
    // colliding with the vault path.
    let _suggested = {
        let listing = vault.list_files()?;
        let file = listing.iter().find(|f| f.id == id).ok_or(VaultError::FileNotFound)?;
        let mut name = file.name.clone();
        if name.is_empty() {
            name.push_str("export");
        }
        let stem = name
            .rsplit_once('.')
            .map(|(stem, _)| stem.to_string())
            .unwrap_or_else(|| name.clone());
        let safe_stem: String = stem
            .chars()
            .filter(|c| !c.is_ascii_control() && *c != '/' && *c != '\\' && *c != '\0')
            .collect();
        let mut suggested = PathBuf::from(&safe_stem);
        if suggested.as_path() == mgr.vault_path() {
            suggested = PathBuf::from(format!("{}_export", safe_stem));
        }
        suggested
    };

    let file_dialog = app.dialog().file().blocking_save_file();
    let dest = match file_dialog {
        Some(f) => f.into_path().map_err(|e| VaultError::IoError(e.to_string()))?,
        None => return Err(VaultError::Cancelled),
    };

    // Reject overwriting the vault or its sidecars.
    let vault_path = mgr.vault_path();
    let sidecars = sidecar_paths(vault_path);
    if dest.as_path() == vault_path || sidecars.iter().any(|s| s.as_path() == dest.as_path()) {
        return Err(VaultError::IoError(
            "That destination would overwrite the vault or a sidecar.".into(),
        ));
    }

    vault.export_file(&id, &dest)?;
    Ok(ExportOut {
        path: dest.to_string_lossy().into_owned(),
    })
}

#[command]
fn vault_backup(state: State<AppState>, app: AppHandle) -> Result<BackupOut, VaultError> {
    let mgr = &state.manager;
    let mut st = mgr.state.lock().unwrap();
    let vault = match &mut *st {
        VaultState::Unlocked(v) => v,
        VaultState::Locked => return Err(VaultError::Locked),
    };

    let file_dialog = app.dialog().file().blocking_save_file();
    let dest = match file_dialog {
        Some(f) => f.into_path().map_err(|e| VaultError::IoError(e.to_string()))?,
        None => return Err(VaultError::Cancelled),
    };

    // Do not allow the backup to overwrite the live vault or its sidecars.
    let vault_path = mgr.vault_path();
    let sidecars = sidecar_paths(vault_path);
    if dest.as_path() == vault_path || sidecars.iter().any(|s| s.as_path() == dest.as_path()) {
        return Err(VaultError::IoError(
            "That destination would overwrite the vault or a sidecar.".into(),
        ));
    }

    vault.backup(&dest)?;
    Ok(BackupOut {
        path: dest.to_string_lossy().into_owned(),
    })
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{:02x}", b));
    }
    s
}

fn hex_decode(hex: &str) -> Result<Vec<u8>, VaultError> {
    if hex.len() != 64 {
        return Err(VaultError::InvalidData("File id must be 64 hex characters.".into()));
    }
    let mut bytes = Vec::with_capacity(32);
    for chunk in hex.as_bytes().chunks(2) {
        let byte = u8::from_str_radix(
            std::str::from_utf8(chunk)
                .map_err(|_| VaultError::InvalidData("File id contains non-UTF-8 text.".into()))?,
            16,
        )
        .map_err(|_| VaultError::InvalidData("File id contains invalid hex.".into()))?;
        bytes.push(byte);
    }
    Ok(bytes)
}

fn sidecar_paths(vault_path: &Path) -> Vec<PathBuf> {
    let stem = vault_path
        .file_stem()
        .unwrap_or(std::ffi::OsStr::new("stillkeep"));
    let parent = vault_path
        .parent()
        .unwrap_or_else(|| Path::new("."));
    let mut out = Vec::new();
    for suffix in &["-wal", "-shm"] {
        out.push(parent.join(format!("{}{}", stem.to_string_lossy(), suffix)));
    }
    out
}

// ---------------------------------------------------------------------------
// Output types
// ---------------------------------------------------------------------------

#[derive(serde::Serialize)]
pub struct StatusOut {
    pub locked: bool,
    pub generation: Option<u64>,
}

#[derive(serde::Serialize)]
pub struct CreateOut {
    pub ok: bool,
}

#[derive(serde::Serialize)]
pub struct UnlockOut {
    pub generation: u64,
}

#[derive(serde::Serialize)]
pub struct LockOut {
    pub ok: bool,
}

#[derive(serde::Serialize)]
pub struct ChangeOut {
    pub ok: bool,
}

#[derive(serde::Serialize)]
pub struct ImportOut {
    pub id: String,
    pub name: String,
}

#[derive(serde::Serialize)]
pub struct FileListOut {
    pub files: Vec<vault::store::FileInfo>,
}

#[derive(serde::Serialize)]
pub struct PreviewOut {
    pub text: String,
}

#[derive(serde::Serialize)]
pub struct ExportOut {
    pub path: String,
}

#[derive(serde::Serialize)]
pub struct BackupOut {
    pub path: String,
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Initialise libsodium before any cryptographic operation. This is
    // idempotent and must happen once per process.
    vault::crypto::ensure_sodium().expect("libsodium initialised");

    let vault_path = resolve_vault_path();
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState {
            manager: VaultManager::new(vault_path),
        })
        .invoke_handler(tauri::generate_handler![
            vault_status,
            vault_create,
            vault_unlock,
            vault_lock,
            vault_change_passphrase,
            vault_list,
            vault_import,
            vault_preview,
            vault_export,
            vault_backup,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

/// Resolve the vault path under Tauri's per-user local app data directory.
/// This matches `app.path().app_local_data_dir()` / `<bundle_identifier>` /
/// `stillkeep.db` without needing an `AppHandle` at startup.
fn resolve_vault_path() -> PathBuf {
    const IDENTIFIER: &str = "com.stillkeep.app";
    std_app_local_data_dir().join(IDENTIFIER).join("stillkeep.db")
}

/// Returns the user's local data directory, matching Tauri's
/// `local_data_dir` / `app_local_data_dir` semantics per platform.
fn std_app_local_data_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        use std::env;
        // FOLDERID_LocalAppData
        env::var("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("C:\\Users\\User\\AppData\\Local"))
    }
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/Users/placeholder".into());
        PathBuf::from(home).join("Library/Application Support")
    }
    #[cfg(target_os = "linux")]
    {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/home/placeholder".into());
        let xdg = std::env::var("XDG_DATA_HOME").ok();
        match xdg {
            Some(dir) => PathBuf::from(dir),
            None => PathBuf::from(home).join(".local/share"),
        }
    }
}
