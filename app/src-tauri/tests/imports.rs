use app_lib::{ImportProgress, Vault, VaultError, VaultStore};
use std::fs;
use std::path::Path;

fn vault(root: &Path) -> Vault {
    Vault {
        store: VaultStore::create(root.join("private/vault.db"), b"test").unwrap(),
        generation: 1,
    }
}

#[test]
fn reports_nested_files_in_order_with_byte_totals_before_commit() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut vault = vault(root);
    fs::create_dir(root.join("videos")).unwrap();
    fs::write(root.join("videos/movie.mp4"), vec![7; 200_000]).unwrap();
    fs::write(root.join("empty.txt"), []).unwrap();
    let mut events = Vec::new();
    let summary = vault.import_with_progress(
        vec![root.join("videos"), root.join("empty.txt")], None, |progress| {
            events.push(progress);
            Ok(())
        },
    ).unwrap();
    assert_eq!((summary.files, summary.folders), (2, 1));
    assert!(matches!(events.first(), Some(ImportProgress::Scanning { found: 0 })));
    assert!(matches!(events.last(), Some(ImportProgress::Saving)));
    let mut seen = Vec::new();
    for event in events {
        if let ImportProgress::File { index, total, name, next, bytes, size, completed_bytes, total_bytes } = event {
            assert_eq!((total, total_bytes), (2, 200_000));
            if index == 1 {
                assert_eq!(name, "movie.mp4");
                assert_eq!(next.as_deref(), Some("empty.txt"));
                assert_eq!((completed_bytes, size), (0, 200_000));
            } else {
                assert_eq!(name, "empty.txt");
                assert!(next.is_none());
                assert_eq!((completed_bytes, size), (200_000, 0));
            }
            seen.push((index, bytes));
        }
    }
    assert_eq!(seen.first(), Some(&(1, 0)));
    assert!(seen.contains(&(1, 200_000)));
    assert_eq!(seen.last(), Some(&(2, 0)));
    assert!(seen.windows(2).all(|pair| pair[0] <= pair[1]));
}

#[test]
fn cancelling_during_a_file_rolls_back_prior_files_and_folders() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut vault = vault(root);
    fs::create_dir(root.join("photos")).unwrap();
    fs::write(root.join("photos/a.jpg"), b"first").unwrap();
    let movie = root.join("movie.mp4");
    fs::write(&movie, vec![9; 200_000]).unwrap();
    let paths = vec![root.join("photos"), movie.clone()];
    let result = vault.import_with_progress(paths.clone(), None, |event| {
        if matches!(event, ImportProgress::File { index: 2, bytes: 1.., .. }) {
            return Err(VaultError::Cancelled);
        }
        Ok(())
    });
    assert!(matches!(result, Err(VaultError::Cancelled)));
    assert!(vault.list_files().unwrap().is_empty());
    assert!(vault.list_folders().unwrap().is_empty());
    assert_eq!(fs::metadata(movie).unwrap().len(), 200_000);
    assert_eq!(vault.import_paths(paths, None).unwrap().files, 2);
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
