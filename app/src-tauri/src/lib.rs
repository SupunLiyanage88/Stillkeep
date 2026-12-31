use std::path::{Path, PathBuf};
use std::sync::{Mutex, atomic::{AtomicU32, Ordering}};
use std::time::Instant;

use tauri_plugin_dialog::DialogExt;
use tauri::{State, command, AppHandle, DragDropEvent, Emitter, Manager, WindowEvent};
use tauri::ipc::Channel;

mod vault;
mod playback;
mod raster;

// Re-export vault types for integration tests.
pub use vault::{VaultManager, VaultState, VaultError};
pub use vault::store::{PhotoCrop, ProfileOptions};
pub use vault::store::{VaultStore, Vault, FileInfo, FolderInfo, ImportProgress, ImportSummary, RANGE_LIMIT};

// ---------------------------------------------------------------------------
// App state
// ---------------------------------------------------------------------------

pub struct AppState {
    pub manager: VaultManager,
    pending: Mutex<Option<PendingDrop>>,
    // Independent of the vault lock, which is held for the entire batch.
    active_import: Mutex<Option<u32>>,
}

// Only a native drop can authorize a batch. The renderer returns its one-use
// ID and the vault destination, never a source path of its choosing.
struct PendingDrop {
    id: u32,
    generation: u64,
    created: Instant,
    paths: Vec<PathBuf>,
}

fn handle_drop(window: &tauri::Window, event: &WindowEvent) {
    let WindowEvent::DragDrop(DragDropEvent::Drop { paths, position }) = event else { return };
    if window.label() != "main" || paths.is_empty() { return; }
    let state = window.state::<AppState>();
    // Never wait on a long vault operation from the window thread.
    let Ok(session) = state.manager.state.try_lock() else {
        let _ = window.emit_to("main", "vault-drop-busy", ());
        return;
    };
    let Some(generation) = session.generation() else { return };
    static NEXT_ID: AtomicU32 = AtomicU32::new(1);
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    *state.pending.lock().unwrap() = Some(PendingDrop {
        id,
        generation,
        created: Instant::now(),
        paths: paths.clone(),
    });
    drop(session);
    let _ = window.emit_to("main", "vault-drop", (id, position.x, position.y));
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

#[command(async)]
fn vault_status(state: State<AppState>) -> Result<StatusOut, VaultError> {
    let mgr = &state.manager;
    let vault = mgr.state.lock().unwrap();
    Ok(StatusOut {
        exists: vault.is_unlocked() || mgr.vault_path().try_exists()?,
        locked: !vault.is_unlocked(),
        generation: vault.generation(),
    })
}

#[command(async)]
fn vault_create(
    state: State<AppState>,
    passphrase: String,
    confirm: String,
) -> Result<CreateOut, VaultError> {
    let mgr = &state.manager;
    let vault = mgr.state.lock().unwrap();
    if vault.is_unlocked() {
        return Err(VaultError::AlreadyUnlocked);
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

#[command(async)]
fn vault_unlock(state: State<AppState>, passphrase: String) -> Result<UnlockOut, VaultError> {
    let mgr = &state.manager;
    let path = mgr.vault_path();
    let mut state = mgr.state.lock().unwrap();
    if state.is_unlocked() {
        return Err(VaultError::AlreadyUnlocked);
    }

    if !path.try_exists()? {
        return Err(VaultError::DamagedVault("No vault found at this location.".into()));
    }

    // Re-open the database and derive the session keys.
    let store = vault::store::VaultStore::open(path.to_path_buf(), passphrase.as_bytes())?;

    // Bump the session generation so any in-flight results from a previous
    // session are discarded by the frontend.
    let mut generation_lock = mgr.generation.lock().unwrap();
    *generation_lock += 1;
    let generation = *generation_lock;

    *state = VaultState::Unlocked(vault::store::Vault { store, generation });

    Ok(UnlockOut { generation })
}

#[command(async)]
fn vault_lock(state: State<AppState>) -> Result<LockOut, VaultError> {
    let mgr = &state.manager;
    let mut st = mgr.state.lock().unwrap();
    match *st {
        VaultState::Locked => return Err(VaultError::Locked),
        VaultState::Unlocked(_) => {
            // Dropping the Vault closes the database and zeroises the keys.
            *st = VaultState::Locked;
            state.pending.lock().unwrap().take();
        }
    }
    Ok(LockOut { ok: true })
}

#[command(async)]
fn vault_change_passphrase(
    state: State<AppState>,
    old_passphrase: String,
    new_passphrase: String,
    confirm: String,
) -> Result<ChangeOut, VaultError> {
    let mgr = &state.manager;
    if old_passphrase.is_empty() || new_passphrase.is_empty() {
        return Err(VaultError::EmptyPassphrase);
    }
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

#[command(async)]
fn vault_list(state: State<AppState>) -> Result<FileListOut, VaultError> {
    let mgr = &state.manager;
    let st = mgr.state.lock().unwrap();
    let vault = match &*st {
        VaultState::Unlocked(v) => v,
        VaultState::Locked => return Err(VaultError::Locked),
    };
    let files = vault.list_files()?;
    let folders = vault.list_folders()?;
    let profiles = vault.list_profiles()?;
    let links = vault.list_links()?;
    Ok(FileListOut { files, folders, profiles, links })
}

#[command(async)]
fn vault_save_link(
    state: State<AppState>,
    id_hex: Option<String>,
    name: String,
    url: String,
    profile_ids_hex: Vec<String>,
) -> Result<String, VaultError> {
    let id = id_hex.as_deref().map(hex_decode).transpose()?;
    let profiles = profile_ids_hex.iter().map(|id| hex_decode(id)).collect::<Result<Vec<_>, _>>()?;
    edit_vault(&state, |vault| {
        let saved = vault.save_link(id.as_deref(), &name, &url, &profiles)?;
        Ok(hex(&saved))
    })
}

#[command(async)]
fn vault_delete_link(state: State<AppState>, id_hex: String) -> Result<(), VaultError> {
    let id = hex_decode(&id_hex)?;
    edit_vault(&state, |vault| vault.delete_link(&id))
}

#[command(async)]
fn vault_save_profile(
    state: State<AppState>,
    id_hex: Option<String>,
    name: String,
    avatar_id_hex: Option<String>,
    cover_id_hex: Option<String>,
    folder_id_hex: Option<String>,
    avatar_crop: Option<PhotoCrop>,
    cover_crop: Option<PhotoCrop>,
) -> Result<String, VaultError> {
    let id = id_hex.as_deref().map(hex_decode).transpose()?;
    let avatar = avatar_id_hex.as_deref().map(hex_decode).transpose()?;
    let cover = cover_id_hex.as_deref().map(hex_decode).transpose()?;
    let folder = folder_id_hex.as_deref().map(hex_decode).transpose()?;
    edit_vault(&state, |vault| {
        let options = ProfileOptions { folder: folder.as_deref(), avatar_crop, cover_crop };
        let saved = vault.save_profile_with_options(id.as_deref(), &name, avatar.as_deref(), cover.as_deref(), options)?;
        Ok(hex(&saved))
    })
}

#[command(async)]
fn vault_set_profile_items(
    state: State<AppState>,
    id_hex: String,
    file_ids_hex: Vec<String>,
    add: bool,
) -> Result<(), VaultError> {
    let id = hex_decode(&id_hex)?;
    let files = file_ids_hex.iter().map(|s| hex_decode(s)).collect::<Result<Vec<_>, _>>()?;
    edit_vault(&state, |vault| vault.set_profile_items(&id, &files, add))
}

#[command(async)]
fn vault_delete_profile(state: State<AppState>, id_hex: String) -> Result<(), VaultError> {
    let id = hex_decode(&id_hex)?;
    edit_vault(&state, |vault| vault.delete_profile(&id))
}

#[command(async)]
fn vault_import(
    state: State<AppState>,
    app: AppHandle,
    folder_id_hex: Option<String>,
    pick_folder: Option<bool>,
    drop_id: Option<u32>,
    progress: Channel<ImportProgress>,
) -> Result<ImportSummary, VaultError> {
    let destination = folder_id_hex.as_deref().map(hex_decode).transpose()?;
    let generation = state.manager.state.lock().unwrap().generation().ok_or(VaultError::Locked)?;
    let paths = if let Some(id) = drop_id {
        let mut pending = state.pending.lock().unwrap();
        if !pending.as_ref().is_some_and(|drop| drop.id == id && drop.generation == generation
            && drop.created.elapsed().as_secs() < 15) {
            return Err(VaultError::IoError("Drop expired. Please drop the items again.".into()));
        }
        pending.take().unwrap().paths
    } else {
        let dialog = app.dialog().file();
        let selection = if pick_folder.unwrap_or(false) {
            dialog.blocking_pick_folder().map(|path| vec![path])
        } else {
            dialog.blocking_pick_files()
        };
        selection.ok_or(VaultError::Cancelled)?.into_iter()
            .map(|file| file.into_path().map_err(|e| VaultError::IoError(e.to_string())))
            .collect::<Result<Vec<_>, _>>()?
    };
    edit_vault(&state, |vault| {
        if vault.generation() != generation {
            return Err(VaultError::Locked);
        }
        let id = progress.id();
        *state.active_import.lock().unwrap() = Some(id);
        let result = vault.import_with_progress(paths, destination.as_deref(), |event| {
            {
                let mut active = state.active_import.lock().unwrap();
                if *active != Some(id) {
                    return Err(VaultError::Cancelled);
                }
                if matches!(event, ImportProgress::Saving) {
                    *active = None;
                }
            }
            progress.send(event).map_err(|_| VaultError::Cancelled)
        });
        *state.active_import.lock().unwrap() = None;
        result
    })
}

#[command]
fn vault_cancel_import(state: State<AppState>, id: u32) -> bool {
    let mut active = state.active_import.lock().unwrap();
    if *active != Some(id) {
        return false;
    }
    *active = None;
    true
}

#[command(async)]
fn vault_move_folder(
    state: State<AppState>,
    id_hex: String,
    folder_id_hex: Option<String>,
) -> Result<(), VaultError> {
    let id = hex_decode(&id_hex)?;
    let parent = folder_id_hex.as_deref().map(hex_decode).transpose()?;
    edit_vault(&state, |vault| vault.move_folder(&id, parent.as_deref()))
}

#[command(async)]
fn vault_create_folder(
    state: State<AppState>,
    parent_id_hex: Option<String>,
    name: String,
) -> Result<String, VaultError> {
    let parent_id = parent_id_hex.as_deref().map(hex_decode).transpose()?;
    edit_vault(&state, |vault| {
        let id = vault.create_folder(parent_id.as_deref(), &name)?;
        Ok(hex(&id))
    })
}

#[command(async)]
fn vault_move_file(
    state: State<AppState>,
    id_hex: String,
    folder_id_hex: Option<String>,
) -> Result<(), VaultError> {
    let id = hex_decode(&id_hex)?;
    let folder_id = folder_id_hex.as_deref().map(hex_decode).transpose()?;
    edit_vault(&state, |vault| vault.move_file(&id, folder_id.as_deref()))
}

#[command(async)]
fn vault_delete_file(state: State<AppState>, id_hex: String) -> Result<(), VaultError> {
    let id = hex_decode(&id_hex)?;
    edit_vault(&state, |vault| vault.delete_file(&id))
}

#[command(async)]
fn vault_delete_folder(state: State<AppState>, id_hex: String) -> Result<(), VaultError> {
    let id = hex_decode(&id_hex)?;
    edit_vault(&state, |vault| vault.delete_folder(&id))
}

fn edit_vault<T>(
    state: &AppState,
    edit: impl FnOnce(&mut Vault) -> Result<T, VaultError>,
) -> Result<T, VaultError> {
    let mut session = state.manager.state.lock().unwrap();
    match &mut *session {
        VaultState::Unlocked(vault) => edit(vault),
        VaultState::Locked => Err(VaultError::Locked),
    }
}

#[command(async)]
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

#[command(async)]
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

    let file = vault.list_files()?.into_iter().find(|file| file.id == id)
        .ok_or(VaultError::FileNotFound)?;
    let name: String = file.name.chars()
        .filter(|c| !c.is_control() && !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .collect();
    let name = name.trim_matches(['.', ' ']);
    let file_dialog = app.dialog().file()
        .set_file_name(if name.is_empty() { "export" } else { name })
        .blocking_save_file();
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

#[command(async)]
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
        return Err(VaultError::InvalidData("Vault item ID must be 64 hex characters.".into()));
    }
    let mut bytes = Vec::with_capacity(32);
    for chunk in hex.as_bytes().chunks(2) {
        let byte = u8::from_str_radix(
            std::str::from_utf8(chunk)
                .map_err(|_| VaultError::InvalidData("Vault item ID contains non-UTF-8 text.".into()))?,
            16,
        )
        .map_err(|_| VaultError::InvalidData("Vault item ID contains invalid hex.".into()))?;
        bytes.push(byte);
    }
    Ok(bytes)
}

fn sidecar_paths(vault_path: &Path) -> [PathBuf; 3] {
    ["-wal", "-shm", "-journal"].map(|suffix| {
        let mut path = vault_path.as_os_str().to_owned();
        path.push(suffix);
        PathBuf::from(path)
    })
}

// ---------------------------------------------------------------------------
// Output types
// ---------------------------------------------------------------------------

#[derive(serde::Serialize)]
pub struct StatusOut {
    pub exists: bool,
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
pub struct FileListOut {
    pub files: Vec<vault::store::FileInfo>,
    pub folders: Vec<FolderInfo>,
    pub profiles: Vec<vault::store::ProfileInfo>,
    pub links: Vec<vault::store::LinkInfo>,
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
        .register_asynchronous_uri_scheme_protocol("stillmedia", |context, request, responder| {
            let app = context.app_handle().clone();
            let main = context.webview_label() == "main";
            tauri::async_runtime::spawn_blocking(move || {
                let state = app.state::<AppState>();
                responder.respond(playback::respond(&state, main, request));
            });
        })
        .manage(AppState {
            manager: VaultManager::new(vault_path),
            pending: Mutex::new(None),
            active_import: Mutex::new(None),
        })
        .on_window_event(handle_drop)
        .invoke_handler(tauri::generate_handler![
            vault_status,
            vault_create,
            vault_unlock,
            vault_lock,
            vault_change_passphrase,
            vault_list,
            vault_save_link,
            vault_delete_link,
            vault_save_profile,
            vault_set_profile_items,
            vault_delete_profile,
            vault_import,
            vault_cancel_import,
            vault_create_folder,
            vault_move_file,
            vault_move_folder,
            vault_delete_file,
            vault_delete_folder,
            vault_preview,
            playback::vault_open_media,
            playback::vault_close_media,
            playback::vault_image_part,
            raster::vault_raster,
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
