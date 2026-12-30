use app_lib::{Vault, VaultStore};
use std::fs;
use std::path::Path;

fn vault(root: &Path) -> Vault {
    Vault {
        store: VaultStore::create(root.join("private/vault.db"), b"test").unwrap(),
        generation: 1,
    }
}

#[test]
fn imports_mixed_selection_under_destination_and_keeps_empty_folders() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut vault = vault(root);
    let target = vault.create_folder(None, "Projects").unwrap();
    vault.create_folder(Some(&target), "photos").unwrap();
    let photos = root.join("Photos");
    fs::create_dir_all(photos.join("Trip/Empty")).unwrap();
    let content = vec![42; 131_075];
    fs::write(photos.join("Trip/image.bin"), &content).unwrap();
    let note = root.join("note.txt");
    fs::write(&note, []).unwrap();
    let summary = vault
        .import_paths(vec![photos.clone(), note.clone()], Some(&target))
        .unwrap();
    assert_eq!((summary.folders, summary.files, summary.skipped), (3, 2, 0));
    assert!(note.exists());
    assert_eq!(fs::read(photos.join("Trip/image.bin")).unwrap(), content);
    drop(vault);
    let vault = Vault {
        store: VaultStore::open(root.join("private/vault.db"), b"test").unwrap(),
        generation: 2,
    };
    let folders = vault.list_folders().unwrap();
    let folder = |name: &str| folders.iter().find(|item| item.name == name).unwrap();
    assert_eq!(folder("Photos (2)").parent_id.as_ref(), Some(&target));
    assert_eq!(
        folder("Trip").parent_id.as_ref(),
        Some(&folder("Photos (2)").id)
    );
    assert_eq!(folder("Empty").parent_id.as_ref(), Some(&folder("Trip").id));
    let files = vault.list_files().unwrap();
    let image = files.iter().find(|item| item.name == "image.bin").unwrap();
    let text = files.iter().find(|item| item.name == "note.txt").unwrap();
    assert_eq!(image.folder_id.as_ref(), Some(&folder("Trip").id));
    assert_eq!(text.folder_id, Some(target));
    assert_eq!(vault.read_file(&image.id).unwrap(), content);
    assert!(vault.read_file(&text.id).unwrap().is_empty());
}

#[test]
fn failed_batch_rolls_back_and_vault_storage_is_excluded() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut vault = vault(root);
    fs::create_dir(root.join("work")).unwrap();
    fs::write(root.join("work/file.txt"), b"data").unwrap();
    for bad in [
        "missing",
        "private",
        "private/vault.db",
        "private/vault.db-wal",
    ] {
        assert!(
            vault
                .import_paths(vec![root.join("work"), root.join(bad)], None)
                .is_err()
        );
        assert!(vault.list_files().unwrap().is_empty());
        assert!(vault.list_folders().unwrap().is_empty());
    }
    assert!(
        vault
            .import_paths(vec![root.join("work")], Some(&[1; 32]))
            .is_err()
    );
    assert!(vault.import_paths(vec![root.join("work")], None).is_ok());
}

#[test]
fn moving_folder_keeps_contents_and_rejects_cycles_and_name_collisions() {
    let dir = tempfile::tempdir().unwrap();
    let mut vault = vault(dir.path());
    let a = vault.create_folder(None, "A").unwrap();
    let b = vault.create_folder(Some(&a), "B").unwrap();
    let c = vault.create_folder(Some(&b), "C").unwrap();
    let other = vault.create_folder(None, "Other").unwrap();
    vault.create_folder(Some(&other), "a").unwrap();
    assert!(vault.move_folder(&a, Some(&a)).is_err());
    assert!(vault.move_folder(&a, Some(&c)).is_err());
    assert!(vault.move_folder(&a, Some(&other)).is_err());
    assert!(vault.move_folder(&a, Some(&[0; 32])).is_err());
    vault.move_folder(&b, Some(&other)).unwrap();
    let folders = vault.list_folders().unwrap();
    assert_eq!(
        folders.iter().find(|f| f.id == b).unwrap().parent_id,
        Some(other)
    );
    assert_eq!(
        folders
            .iter()
            .find(|f| f.id == c)
            .unwrap()
            .parent_id
            .as_ref(),
        Some(&b)
    );
    vault.move_folder(&b, None).unwrap();
    assert!(
        vault
            .list_folders()
            .unwrap()
            .iter()
            .any(|f| f.id == b && f.parent_id.is_none())
    );
}

#[test]
fn skips_directory_links_without_following_loops() {
    let dir = tempfile::tempdir().unwrap();
    let mut vault = vault(dir.path());
    let work = dir.path().join("work");
    fs::create_dir(&work).unwrap();
    let link = work.join("loop");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&work, &link).unwrap();
    #[cfg(windows)]
    {
        if let Err(error) = std::os::windows::fs::symlink_dir(&work, &link) {
            // Creating symbolic links needs a Windows privilege or developer mode.
            if error.raw_os_error() == Some(1314) {
                eprintln!("Skipping symlink fixture: Windows privilege unavailable");
                return;
            }
            panic!("{error}");
        }
    }
    let summary = vault.import_paths(vec![work], None).unwrap();
    assert_eq!((summary.files, summary.folders, summary.skipped), (0, 1, 1));
}
