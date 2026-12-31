use app_lib::{PhotoCrop, ProfileOptions, Vault, VaultStore};
use rusqlite::Connection;
use std::path::Path;

const PASS: &[u8] = b"profile fixture";

fn vault(path: &Path) -> Vault {
    let store = if path.exists() {
        VaultStore::open(path.to_owned(), PASS)
    } else {
        VaultStore::create(path.to_owned(), PASS)
    }
    .unwrap();
    Vault {
        store,
        generation: 1,
    }
}

#[test]
fn old_vault_and_profile_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault.db");
    let photo = dir.path().join("a.jpg");
    std::fs::write(&photo, b"fixture").unwrap();
    let mut v = vault(&path);
    let folder = v.create_folder(None, "Travel").unwrap();
    let file = v
        .import_file_into(&photo, "a.jpg", Some(&folder))
        .unwrap()
        .id;
    drop(v);
    Connection::open(&path)
        .unwrap()
        .execute_batch("DROP TABLE IF EXISTS profile_crops; DROP TABLE IF EXISTS profile_files; DROP TABLE IF EXISTS profiles;")
        .unwrap();
    let mut v = vault(&path);
    assert!(v.list_profiles().unwrap().is_empty());
    let id = v.save_profile(None, "A", None, Some(&file)).unwrap();
    assert_eq!(v.list_profiles().unwrap()[0].cover_id.as_ref(), Some(&file));
    v.save_profile(Some(&id), " Alex ", Some(&file), None)
        .unwrap();
    drop(v);

    let ciphertext: Vec<u8> = Connection::open(&path)
        .unwrap()
        .query_row("SELECT name_ciphertext FROM profiles", [], |row| row.get(0))
        .unwrap();
    assert!(!ciphertext.windows(4).any(|w| w == b"Alex"));
    let v = vault(&path);
    let after = v.list_profiles().unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].id, id);
    assert_eq!(after[0].name, "Alex");
    assert_eq!(after[0].cover_id, None);
    assert_eq!(after[0].avatar_id.as_ref(), Some(&file));
    assert_eq!(v.list_folders().unwrap()[0].id, folder);
    let saved = &v.list_files().unwrap()[0];
    assert_eq!(saved.id, file);
    assert_eq!(saved.folder_id.as_ref(), Some(&folder));
}

#[test]
fn invalid_profile_edit_is_atomic() {
    let dir = tempfile::tempdir().unwrap();
    let mut v = vault(&dir.path().join("vault.db"));
    let video = dir.path().join("clip.mp4");
    std::fs::write(&video, b"video").unwrap();
    let movie = v.import_file(&video, "clip.mp4").unwrap().id;
    let id = v.save_profile(None, "Alex", None, None).unwrap();
    v.save_profile(None, "Sam", None, None).unwrap();
    for name in [" ", "SAm", "x\ny", &"é".repeat(128)] {
        assert!(v.save_profile(Some(&id), name, None, None).is_err());
    }
    assert!(v.save_profile(Some(&[1; 32]), "A", None, None).is_err());
    assert!(v.save_profile(Some(&id), "A", None, Some(&movie)).is_err());
    assert!(
        v.save_profile(Some(&id), "A", Some(&[0; 32]), None)
            .is_err()
    );
    let profiles = v.list_profiles().unwrap();
    assert_eq!(profiles.len(), 2);
    assert_eq!(profiles.iter().find(|p| p.id == id).unwrap().name, "Alex");
}

#[test]
fn convert_folder_and_persist_independent_crops() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault.db");
    let mut v = vault(&path);
    let parent = v.create_folder(None, "Trip").unwrap();
    let nested = v.create_folder(Some(&parent), "Day 1").unwrap();
    let source = dir.path().join("sample");
    std::fs::write(&source, b"fixture").unwrap();
    let photo = v
        .import_file_into(&source, "photo.jpg", Some(&nested))
        .unwrap()
        .id;
    let video = v
        .import_file_into(&source, "movie.mp4", Some(&parent))
        .unwrap()
        .id;
    let pdf = v
        .import_file_into(&source, "guide.pdf", Some(&nested))
        .unwrap()
        .id;
    let other = v.import_file(&source, "unrelated.png").unwrap().id;
    let crop = PhotoCrop {
        x: 0.25,
        y: 0.75,
        zoom: 2.5,
        fit: false,
    };
    let fit = PhotoCrop {
        x: 0.5,
        y: 0.5,
        zoom: 1.,
        fit: true,
    };
    let options = ProfileOptions {
        folder: Some(&parent),
        avatar_crop: Some(crop),
        cover_crop: Some(fit),
    };
    assert!(
        v.save_profile_with_options(None, "Bad", Some(&other), Some(&photo), options)
            .is_err()
    );
    assert!(
        v.save_profile_with_options(
            None,
            "Bad",
            None,
            None,
            ProfileOptions {
                folder: Some(&[0; 32]),
                ..Default::default()
            }
        )
        .is_err()
    );
    assert!(v.list_profiles().unwrap().is_empty());
    let id = v
        .save_profile_with_options(None, "My trip", Some(&photo), Some(&photo), options)
        .unwrap();
    v.move_file(&pdf, None).unwrap();
    v.import_file_into(&source, "late.txt", Some(&nested))
        .unwrap();
    drop(v);
    let mut v = vault(&path);
    let p = v.list_profiles().unwrap().pop().unwrap();
    assert_eq!(p.name, "My trip");
    assert_eq!(p.file_ids.len(), 3);
    assert!(
        [&photo, &video, &pdf]
            .iter()
            .all(|file| p.file_ids.contains(file))
    );
    assert_eq!(p.avatar_crop, Some(crop));
    assert_eq!(p.cover_crop, Some(fit));
    assert_eq!(v.list_folders().unwrap().len(), 2);
    assert!(
        v.save_profile_with_options(
            Some(&id),
            "Bad",
            Some(&photo),
            None,
            ProfileOptions {
                avatar_crop: Some(PhotoCrop { zoom: 20., ..crop }),
                ..Default::default()
            }
        )
        .is_err()
    );
    assert_eq!(v.list_profiles().unwrap()[0].name, "My trip");
    v.delete_file(&photo).unwrap();
    let p = v.list_profiles().unwrap().pop().unwrap();
    assert!(p.avatar_crop.is_none() && p.cover_crop.is_none());
    v.delete_profile(&id).unwrap();
    assert_eq!(v.read_file(&video).unwrap(), b"fixture");
}

#[test]
fn existing_profiles_gain_optional_crops_and_empty_folders_can_convert() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault.db");
    let mut v = vault(&path);
    v.save_profile(None, "Manual", None, None).unwrap();
    drop(v);
    Connection::open(&path)
        .unwrap()
        .execute("DROP TABLE IF EXISTS profile_crops", [])
        .unwrap();
    let mut v = vault(&path);
    assert_eq!(v.list_profiles().unwrap()[0].avatar_crop, None);
    let empty = v.create_folder(None, "Empty").unwrap();
    v.save_profile_with_options(
        None,
        "Empty",
        None,
        None,
        ProfileOptions {
            folder: Some(&empty),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(v.list_profiles().unwrap().len(), 2);
}

#[test]
fn shared_items_survive_move_and_unlink() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault.db");
    let mut v = vault(&path);
    let source = dir.path().join("clip.mp4");
    std::fs::write(&source, b"video").unwrap();
    let id = v.import_file(&source, "clip.mp4").unwrap().id;
    let alex = v.save_profile(None, "Alex", None, None).unwrap();
    let sam = v.save_profile(None, "Sam", None, None).unwrap();
    v.set_profile_items(&alex, &[id.clone(), id.clone()], true)
        .unwrap();
    v.set_profile_items(&sam, std::slice::from_ref(&id), true)
        .unwrap();
    let folder = v.create_folder(None, "Films").unwrap();
    v.move_file(&id, Some(&folder)).unwrap();
    drop(v);
    let mut v = vault(&path);
    for p in v.list_profiles().unwrap() {
        assert_eq!(p.file_ids, std::slice::from_ref(&id));
    }
    v.set_profile_items(&alex, std::slice::from_ref(&id), false)
        .unwrap();
    v.delete_profile(&sam).unwrap();
    assert!(
        v.set_profile_items(&sam, std::slice::from_ref(&id), true)
            .is_err()
    );
    let profiles = v.list_profiles().unwrap();
    assert_eq!(profiles.len(), 1);
    assert!(profiles[0].file_ids.is_empty());
    assert_eq!(v.read_file(&id).unwrap(), b"video");
    assert_eq!(v.list_files().unwrap()[0].folder_id.as_ref(), Some(&folder));
}

#[test]
fn batch_and_source_deletion() {
    let dir = tempfile::tempdir().unwrap();
    let mut v = vault(&dir.path().join("vault.db"));
    let source = dir.path().join("photo.jpg");
    std::fs::write(&source, b"photo").unwrap();
    let photo = v.import_file(&source, "photo.jpg").unwrap().id;
    for name in ["Alex", "Sam"] {
        let id = v
            .save_profile(None, name, Some(&photo), Some(&photo))
            .unwrap();
        assert!(
            v.set_profile_items(&id, &[photo.clone(), vec![0; 32]], true)
                .is_err()
        );
        let p = v
            .list_profiles()
            .unwrap()
            .into_iter()
            .find(|p| p.id == id)
            .unwrap();
        assert!(p.file_ids.is_empty());
        v.set_profile_items(&id, std::slice::from_ref(&photo), true)
            .unwrap();
    }
    v.delete_file(&photo).unwrap();
    let profiles = v.list_profiles().unwrap();
    assert_eq!(profiles.len(), 2);
    for p in profiles {
        assert!(p.avatar_id.is_none() && p.cover_id.is_none() && p.file_ids.is_empty());
    }
}
