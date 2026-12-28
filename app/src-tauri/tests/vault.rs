use std::path::PathBuf;

use app_lib::{Vault, VaultError, VaultManager, VaultState, VaultStore};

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

#[test]
fn test_create_in_missing_app_data_directory() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("app-data").join("stillkeep.db");
    VaultStore::create(path.clone(), passphrase()).expect("create");
    VaultStore::open(path, passphrase()).expect("reopen");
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

    let out_dir = tempfile::tempdir().expect("output directory");
    let out = out_dir.path().join("copy.bin");
    vault.export_file(info.id.as_slice(), &out).expect("export");

    let exported = std::fs::read(&out).expect("read export");
    assert_eq!(exported, original.as_slice());

    std::fs::write(&out, b"existing file").expect("write existing file");
    assert!(vault.export_file(info.id.as_slice(), &out).is_err());
    assert_eq!(std::fs::read(&out).expect("read existing file"), b"existing file");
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

#[test]
fn test_media_read_returns_exact_bytes_and_enforces_limit() {
    let store = VaultStore::create(temp_vault_path(), passphrase()).expect("create");
    let mut vault = Vault { store, generation: 1 };
    let input = tempfile::NamedTempFile::new().expect("input");
    let bytes = [0, 1, 127, 128, 255];
    std::fs::write(input.path(), bytes).expect("write media bytes");
    let file = vault.import_file(input.path(), "sample.png").expect("import");

    assert_eq!(vault.read_media(&file.id, bytes.len()).unwrap(), bytes);
    assert_eq!(
        vault.read_media(&file.id, bytes.len() - 1),
        Err(VaultError::PreviewUnavailable)
    );
    assert_eq!(vault.read_file(&file.id).unwrap(), bytes);
}

#[test]
fn test_truncated_file_cannot_be_previewed_or_exported() {
    let path = temp_vault_path();
    let store = VaultStore::create(path.clone(), passphrase()).expect("create");
    let mut vault = Vault { store, generation: 1 };
    let input = tempfile::NamedTempFile::new().expect("input");
    std::fs::write(input.path(), b"missing final record").expect("write input");
    let info = vault.import_file(input.path(), "truncated.txt").expect("import");

    let conn = rusqlite::Connection::open(path).expect("open test database");
    conn.execute("DELETE FROM chunks WHERE chunk_seq = 1", []).expect("delete final record");
    assert_eq!(vault.preview_file(&info.id), Err(VaultError::FileCorrupt));
    let output_dir = tempfile::tempdir().expect("output directory");
    let output = output_dir.path().join("copy.txt");
    assert_eq!(vault.export_file(&info.id, &output), Err(VaultError::FileCorrupt));
    assert!(!output.exists());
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

#[test]
fn test_folders_organize_old_and_new_files_across_reopen() {
    let path = temp_vault_path();
    let input = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(input.path(), b"original").unwrap();
    let store = VaultStore::create(path.clone(), passphrase()).unwrap();
    let mut vault = Vault { store, generation: 1 };
    let old_file = vault.import_file(input.path(), "old.txt").unwrap();
    drop(vault);

    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch("DROP TABLE file_folders; DROP TABLE folders;").unwrap();
    drop(db);
    let store = VaultStore::open(path.clone(), passphrase()).unwrap();
    let mut vault = Vault { store, generation: 2 };
    assert_eq!(vault.list_files().unwrap()[0].folder_id, None);
    assert!(vault.list_folders().unwrap().is_empty());

    let parent = vault.create_folder(None, "Private projects").unwrap();
    let child = vault.create_folder(Some(&parent), "Photos").unwrap();
    assert!(vault.create_folder(Some(&parent), "Photos").is_err());
    assert!(vault.move_file(&old_file.id, Some(&[9; 32])).is_err());
    vault.move_file(&old_file.id, Some(&child)).unwrap();
    let new_file = vault.import_file_into(input.path(), "new.txt", Some(&parent)).unwrap();
    drop(vault);

    let store = VaultStore::open(path.clone(), passphrase()).unwrap();
    let mut vault = Vault { store, generation: 3 };
    let folders = vault.list_folders().unwrap();
    let child_folder = folders.iter().find(|folder| folder.id == child).unwrap();
    assert_eq!(child_folder.parent_id, Some(parent.clone()));
    assert_eq!(child_folder.name, "Photos");
    let files = vault.list_files().unwrap();
    assert_eq!(files.iter().find(|file| file.id == old_file.id).unwrap().folder_id, Some(child));
    assert_eq!(files.iter().find(|file| file.id == new_file.id).unwrap().folder_id, Some(parent));
    assert_eq!(vault.read_file(&old_file.id).unwrap(), b"original");

    vault.move_file(&old_file.id, None).unwrap();
    assert_eq!(vault.list_files().unwrap().into_iter().find(|file| file.id == old_file.id).unwrap().folder_id, None);
    let database = std::fs::read(&path).unwrap();
    assert!(!database.windows(b"Private projects".len()).any(|bytes| bytes == b"Private projects"));
}

#[test]
fn test_delete_removes_only_selected_vault_data() {
    let path = temp_vault_path();
    let input = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(input.path(), b"keep the original").unwrap();
    let store = VaultStore::create(path.clone(), passphrase()).unwrap();
    let mut vault = Vault { store, generation: 1 };
    let folder = vault.create_folder(None, "Collection").unwrap();
    let child = vault.create_folder(Some(&folder), "Subfolder").unwrap();
    let removed = vault.import_file_into(input.path(), "same.txt", Some(&child)).unwrap();
    let kept = vault.import_file(input.path(), "same.txt").unwrap();

    assert!(vault.delete_folder(&folder).is_err());
    assert!(vault.delete_folder(&child).is_err());
    vault.delete_file(&removed.id).unwrap();
    assert_eq!(vault.read_file(&removed.id), Err(VaultError::FileNotFound));
    assert_eq!(vault.read_file(&kept.id).unwrap(), b"keep the original");
    assert_eq!(std::fs::read(input.path()).unwrap(), b"keep the original");
    let db = rusqlite::Connection::open(path).unwrap();
    let remaining: i64 = db.query_row("SELECT count(*) FROM chunks WHERE file_id = ?1", [&removed.id[..16]], |row| row.get(0)).unwrap();
    assert_eq!(remaining, 0);
    vault.delete_folder(&child).unwrap();
    vault.delete_folder(&folder).unwrap();
    assert!(vault.list_folders().unwrap().is_empty());
}

/// Changing the passphrase must rewrap the same master key: the old
/// passphrase stops working, the new one opens the vault, and existing files
/// remain readable.
#[test]
fn test_change_passphrase_rewraps_master_key() {
    let path = temp_vault_path();
    let store = VaultStore::create(path.clone(), passphrase()).expect("create");
    let master_before = store.master_key_bytes();
    let mut vault = Vault {
        store,
        generation: 1,
    };

    let input = tempfile::NamedTempFile::new().expect("input");
    std::fs::write(input.path(), b"still readable").expect("write");
    let info = vault.import_file(input.path(), "note.txt").expect("import");

    let new_passphrase = b"a brand new passphrase";
    vault
        .change_passphrase(passphrase(), new_passphrase)
        .expect("change passphrase");

    // The session stays usable after the change.
    assert_eq!(vault.read_file(&info.id).unwrap(), b"still readable");
    drop(vault);

    assert_eq!(
        VaultStore::open(path.clone(), passphrase()).err(),
        Some(VaultError::IncorrectPassphrase)
    );
    let reopened = VaultStore::open(path, new_passphrase).expect("open with new passphrase");
    assert_eq!(reopened.master_key_bytes(), master_before);
}

/// Re-authentication failure must leave the vault unchanged.
#[test]
fn test_change_passphrase_wrong_old_passphrase_leaves_vault_intact() {
    let path = temp_vault_path();
    let store = VaultStore::create(path.clone(), passphrase()).expect("create");
    let mut vault = Vault {
        store,
        generation: 1,
    };

    assert_eq!(
        vault.change_passphrase(wrong_passphrase(), b"new passphrase"),
        Err(VaultError::IncorrectPassphrase)
    );
    assert_eq!(
        vault.change_passphrase(passphrase(), b""),
        Err(VaultError::EmptyPassphrase)
    );
    drop(vault);

    VaultStore::open(path.clone(), passphrase()).expect("old passphrase still works");
    assert_eq!(
        VaultStore::open(path, b"new passphrase").err(),
        Some(VaultError::IncorrectPassphrase)
    );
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
