use app_lib::{RANGE_LIMIT, Vault, VaultError, VaultStore};
use std::fs;

fn vault(dir: &tempfile::TempDir) -> Vault {
    let path = dir.path().join("private/vault.db");
    Vault {
        store: VaultStore::create(path, b"test").unwrap(),
        generation: 1,
    }
}

#[test]
fn seeks_across_blocks_without_restarting_and_revokes_on_close_or_delete() {
    let dir = tempfile::tempdir().unwrap();
    let mut vault = vault(&dir);
    let path = dir.path().join("movie.mp4");
    let data: Vec<_> = (0..4 * RANGE_LIMIT + 111)
        .map(|n| (n % 251) as u8)
        .collect();
    fs::write(&path, &data).unwrap();
    let id = vault.import_file(&path, "movie.MP4").unwrap().id;
    let info = vault.open_media(&id, false).unwrap();
    assert_eq!(info.mime, "video/mp4");
    assert_eq!(info.size, data.len() as u64);
    let token = &info.token;
    assert!(vault.media_step(token, 0, RANGE_LIMIT + 1).is_err());
    assert!(vault.media_step(token, info.size, info.size + 1).is_err());
    for (from, to, skips) in [
        (0, 10, 0),
        (info.size - 12, info.size, 4),
        (65530, 65550, 0),
        (RANGE_LIMIT - 3, RANGE_LIMIT * 2 - 3, 0),
        (info.size - 55, info.size, 0),
    ] {
        for _ in 0..skips {
            assert!(vault.media_step(token, from, to).unwrap().is_none());
        }
        let bytes = vault.media_step(token, from, to).unwrap().unwrap();
        assert_eq!(bytes, data[from as usize..to as usize]);
    }
    vault.close_media(token);
    assert!(vault.media_step(token, 0, 1).is_err());
    let other = vault.open_media(&id, false).unwrap();
    assert_ne!(info.token, other.token);
    vault.delete_file(&id).unwrap();
    assert!(vault.media_info(&other.token).is_err());
}

#[test]
fn rejects_damaged_data_and_invalid_or_missing_final_records() {
    let dir = tempfile::tempdir().unwrap();
    let mut vault = vault(&dir);
    let path = dir.path().join("movie.webm");
    fs::write(&path, vec![1; 65_536]).unwrap();
    let id = vault.import_file(&path, "movie.webm").unwrap().id;
    let info = vault.open_media(&id, false).unwrap();
    let db = rusqlite::Connection::open(&vault.store.path).unwrap();
    db.execute(
        "UPDATE chunks SET ciphertext=zeroblob(17) WHERE chunk_seq=1",
        [],
    )
    .unwrap();
    assert!(vault.media_step(&info.token, 0, 1).is_err());
    db.execute("DELETE FROM chunks WHERE chunk_seq=1", [])
        .unwrap();
    assert!(matches!(
        vault.open_media(&id, false),
        Err(VaultError::FileCorrupt)
    ));
    db.execute(
        "UPDATE chunks SET ciphertext=zeroblob(65553) WHERE chunk_seq=0",
        [],
    )
    .unwrap();
    assert!(vault.media_step(&info.token, 0, 1).is_err());
}

#[test]
fn reopens_original_vault_and_restricts_poster_reads() {
    let dir = tempfile::tempdir().unwrap();
    let mut original = vault(&dir);
    let path = dir.path().join("video.mov");
    fs::File::create(&path)
        .unwrap()
        .set_len(10 * RANGE_LIMIT)
        .unwrap();
    let id = original.import_file(&path, "video.mov").unwrap().id;
    let previous = original.open_media(&id, false).unwrap();
    let database = original.store.path.clone();
    drop(original);
    let mut reopened = Vault {
        store: VaultStore::open(database, b"test").unwrap(),
        generation: 2,
    };
    assert!(reopened.media_info(&previous.token).is_err());
    let thumb = reopened.open_media(&id, true).unwrap();
    assert!(reopened.media_step(&thumb.token, 0, 1).unwrap().is_some());
    assert!(
        reopened
            .media_step(&thumb.token, thumb.size - 1, thumb.size)
            .is_err()
    );
}
