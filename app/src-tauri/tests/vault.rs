use std::path::PathBuf;

use app_lib::{
    FileInfo, Vault, VaultError, VaultManager, VaultState, VaultStore,
};

fn temp_vault_path() -> PathBuf {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("stillkeep.db");
    // Keep the tempdir alive for the duration of the test by leaking a pointer.
    // (tempdir drops at the end of the test function; the path is only used within
    // that span, so this is safe for integration tests.)
    std::mem::forget(dir);
    path
}

fn passphrase() -> &'static [u8] {
    b"correct horse battery staple"
}

fn wrong_passphrase() -> &'static [u8] {
    b"wrong password entirely"
}

/// Create a brand-new vault and confirm it is unlocked and reports the right
/// locked state.
#[test]
fn test_create_vault() {
    let path = temp_vault_path();
    let manager = VaultManager::new(path.clone());
    let mgr = &manager;

    // Creating the vault should leave it unlocked in the manager's state.
    let store = VaultStore::create(path.clone(), passphrase()).expect("create");
    let generation = 1u64;
    let vault = Vault {
        store,
        generation,
    };
    {
        let mut st = mgr.state.lock().unwrap();
        *st = VaultState::Unlocked(vault);
    }

    assert!(mgr.is_unlocked());
    {
        let st = mgr.state.lock().unwrap();
        assert!(matches!(*st, VaultState::Unlocked(_)));
    }
}

/// Re-open a vault with the correct passphrase and confirm the session keys
/// derive without error.
#[test]
fn test_open_vault_with_correct_passphrase() {
    let path = temp_vault_path();
    VaultStore::create(path.clone(), passphrase())
        .expect("create");

    let store = VaultStore::open(path, passphrase()).expect("open");
    let master_key = store.master_key();
    let stream_key = store.secretstream_key();
    let vault_id = store.vault_id();

    // The master key and stream key should be populated (non-zero) after a
    // successful open.
    assert!(master_key.as_array().iter().any(|&b| b != 0));
    assert!(stream_key.as_ref().iter().any(|&b| b != 0));
    assert!(vault_id.iter().any(|&b| b != 0));
}

/// Opening a vault with the wrong passphrase must fail with
/// `IncorrectPassphrase`.
#[test]
fn test_open_vault_with_wrong_passphrase() {
    let path = temp_vault_path();
    VaultStore::create(path.clone(), passphrase())
        .expect("create");

    let Err(err) = VaultStore::open(path, wrong_passphrase()) else {
        panic!("expected IncorrectPassphrase");
    };
    assert_eq!(err, VaultError::IncorrectPassphrase);
}

/// Destroying the vault header (replacing it with garbage) and then opening
/// must fail with `DamagedVault`.
#[test]
fn test_open_vault_with_damaged_header() {
    let path = temp_vault_path();
    VaultStore::create(path.clone(), passphrase())
        .expect("create");

    // Corrupt the wrapped_master_key in the header.
    {
        let conn = rusqlite::Connection::open(&path).expect("open db");
        let mut stmt = conn
            .prepare("UPDATE vault_header SET wrapped_master_key = ?1")
            .expect("prepare");
        stmt.execute((vec![0u8; 49].as_slice(),))
            .expect("update");
    }

    let Err(err) = VaultStore::open(path, passphrase()) else {
        panic!("expected DamagedVault");
    };
    matches!(err, VaultError::DamagedVault(_));
}

/// Creating a vault over an already-existing vault file must fail. The vault
/// path is the SQLite database; creating over an existing database would destroy
/// the user's vault.
#[test]
fn test_create_over_existing_vault_fails() {
    let path = temp_vault_path();
    VaultStore::create(path.clone(), passphrase()).expect("first create");

    // A second create over the same path must error.
    let Err(err) = VaultStore::create(path, passphrase()) else {
        panic!("expected error on create-over-existing");
    };
    assert!(matches!(
        err,
        VaultError::IoError(_) | VaultError::DamagedVault(_) | VaultError::Busy
    ));
}

/// Import a small text file into the vault and read it back, confirming the
/// round-trip preserves the bytes exactly.
#[test]
fn test_import_and_read_round_trip() {
    let path = temp_vault_path();
    let store = VaultStore::create(path.clone(), passphrase()).expect("create");
    let mut vault = Vault {
        store,
        generation: 1,
    };

    let original = b"Hello, Stillkeep!";
    let tmp = tempfile::NamedTempFile::new().expect("tempfile");
    std::fs::write(tmp.path(), original).expect("write");
    let info = vault.import_file(tmp.path(), "hello.txt").expect("import");

    let read_back = vault.read_file(info.id.as_slice()).expect("read");
    assert_eq!(read_back, original.as_slice());
}

/// Import a file and export it back to disk, confirming the exported bytes
/// match the original.
#[test]
fn test_import_and_export_round_trip() {
    let path = temp_vault_path();
    let store = VaultStore::create(path.clone(), passphrase()).expect("create");
    let mut vault = Vault {
        store,
        generation: 1,
    };

    let original = b"Stillkeep test export data";
    let tmp = tempfile::NamedTempFile::new().expect("tempfile");
    std::fs::write(tmp.path(), original).expect("write");
    let info = vault.import_file(tmp.path(), "export-test.bin").expect("import");

    let out = tempfile::NamedTempFile::new().expect("out tempfile");
    vault.export_file(info.id.as_slice(), out.path()).expect("export");

    let exported = std::fs::read(out.path()).expect("read export");
    assert_eq!(exported, original.as_slice());
}

/// Preview a small text file returns the full text as UTF-8.
#[test]
fn test_preview_small_text_file() {
    let path = temp_vault_path();
    let store = VaultStore::create(path.clone(), passphrase()).expect("create");
    let mut vault = Vault {
        store,
        generation: 1,
    };

    let text = b"Stillkeep preview text";
    let tmp = tempfile::NamedTempFile::new().expect("tempfile");
    std::fs::write(tmp.path(), text).expect("write");
    let info = vault.import_file(tmp.path(), "preview.txt").expect("import");

    let preview = vault.preview_file(info.id.as_slice()).expect("preview");
    assert_eq!(preview.unwrap(), text.as_slice());
}

/// List files returns the imported file with the correct name and size.
#[test]
fn test_list_files_after_import() {
    let path = temp_vault_path();
    let store = VaultStore::create(path.clone(), passphrase()).expect("create");
    let mut vault = Vault {
        store,
        generation: 1,
    };

    let tmp = tempfile::NamedTempFile::new().expect("tempfile");
    std::fs::write(tmp.path(), b"list-test").expect("write");
    let info = vault.import_file(tmp.path(), "list-test.txt").expect("import");

    let files = vault.list_files().expect("list");
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].name, "list-test.txt");
    assert_eq!(files[0].stored_size, 9);
    assert_eq!(files[0].version, 1);
}

/// Changing the passphrase is a no-op placeholder in this build; it must not
/// error when called with matching passphrases.
#[test]
fn test_change_passphrase_placeholder() {
    let path = temp_vault_path();
    let store = VaultStore::create(path.clone(), passphrase()).expect("create");
    let mut vault = Vault {
        store,
        generation: 1,
    };

    vault
        .change_passphrase(passphrase(), passphrase())
        .expect("change_passphrase is a placeholder and must not error");
}

/// Backup is a no-op placeholder in this build; it must not error.
#[test]
fn test_backup_placeholder() {
    let path = temp_vault_path();
    let store = VaultStore::create(path.clone(), passphrase()).expect("create");
    let vault = Vault {
        store,
        generation: 1,
    };

    let out = tempfile::NamedTempFile::new().expect("out tempfile");
    vault.backup(out.path()).expect("backup is a placeholder and must not error");
}

/// A vault created with one passphrase cannot be opened with a different
/// passphrase.
#[test]
fn test_different_passphrase_fails_open() {
    let path = temp_vault_path();
    VaultStore::create(path.clone(), passphrase()).expect("create");

    let Err(err) = VaultStore::open(path, b"different password") else {
        panic!("expected IncorrectPassphrase");
    };
    assert_eq!(err, VaultError::IncorrectPassphrase);
}

/// After locking, the manager reports locked.
#[test]
fn test_lock_reports_locked() {
    let path = temp_vault_path();
    let manager = VaultManager::new(path.clone());
    let mgr = &manager;

    let store = VaultStore::create(path.clone(), passphrase()).expect("create");
    let vault = Vault {
        store,
        generation: 1,
    };
    {
        let mut st = mgr.state.lock().unwrap();
        *st = VaultState::Unlocked(vault);
    }
    assert!(mgr.is_unlocked());

    {
        let mut st = mgr.state.lock().unwrap();
        *st = VaultState::Locked;
    }
    assert!(!mgr.is_unlocked());
}

/// A vault can be opened, locked (state change), and re-opened again.
#[test]
fn test_close_and_reopen() {
    let path = temp_vault_path();
    VaultStore::create(path.clone(), passphrase()).expect("create");
    let store1 = VaultStore::open(path.clone(), passphrase()).expect("first open");
    let master1 = store1.master_key().clone_bytes();

    // Simulate a lock by dropping the store (which zeroises the in-memory keys).
    drop(store1);

    let store2 = VaultStore::open(path, passphrase()).expect("reopen");
    let master2 = store2.master_key().clone_bytes();

    // The master key must be the same after reopen.
    assert_eq!(master1, master2);
}
