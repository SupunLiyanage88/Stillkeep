use app_lib::{Vault, VaultStore};
use rusqlite::Connection;
use std::path::Path;

fn open(path: &Path) -> Vault {
    let store = if path.exists() {
        VaultStore::open(path.to_owned(), b"link-test")
    } else {
        VaultStore::create(path.to_owned(), b"link-test")
    }
    .unwrap();
    Vault {
        store,
        generation: 1,
    }
}

#[test]
fn encrypted_links_survive_reopen_and_do_not_depend_on_one_profile() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault.db");
    let mut v = open(&path);
    let a = v.save_profile(None, "Alex", None, None).unwrap();
    let b = v.save_profile(None, "Sam", None, None).unwrap();
    drop(v);
    // Simulate a vault from before the Links category.
    Connection::open(&path)
        .unwrap()
        .execute_batch("DROP TABLE IF EXISTS profile_links; DROP TABLE IF EXISTS links;")
        .unwrap();
    let mut v = open(&path);
    assert!(v.list_links().unwrap().is_empty());
    let url = "https://example.org/path?q=private-marker%20here#notes";
    let name = "Private reading list";
    let id = v
        .save_link(None, name, url, &[a.clone(), b.clone(), a.clone()])
        .unwrap();
    drop(v);
    let raw = std::fs::read(&path).unwrap();
    for text in [name, "private-marker"] {
        assert!(!raw.windows(text.len()).any(|w| w == text.as_bytes()));
    }
    let mut v = open(&path);
    let links = v.list_links().unwrap();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].name, name);
    assert_eq!(links[0].url, url);
    for p in v.list_profiles().unwrap() {
        assert_eq!(p.link_ids, std::slice::from_ref(&id));
        assert!(p.file_ids.is_empty());
    }
    v.delete_profile(&a).unwrap();
    assert_eq!(v.list_links().unwrap()[0].id, id);
    assert_eq!(v.list_profiles().unwrap()[0].link_ids.len(), 1);
    v.save_link(Some(&id), "Updated", "http://localhost:8080/", &[])
        .unwrap();
    assert!(v.list_profiles().unwrap()[0].link_ids.is_empty());
    assert_eq!(v.list_links().unwrap()[0].name, "Updated");
    v.save_link(Some(&id), "Updated", url, &[b]).unwrap();
    v.delete_link(&id).unwrap();
    assert!(v.list_profiles().unwrap()[0].link_ids.is_empty());
    assert!(v.list_links().unwrap().is_empty());
}

#[test]
fn invalid_link_or_missing_profile_never_partially_saves() {
    let dir = tempfile::tempdir().unwrap();
    let mut v = open(&dir.path().join("vault.db"));
    for url in [
        "",
        "not a URL",
        "javascript:alert(1)",
        "file:///example",
        "https://",
        "https://a.test/\nb",
        "https://a.test/a b",
    ] {
        assert!(v.save_link(None, "Name", url, &[]).is_err(), "{url}");
    }
    let url = "https://example.org";
    assert!(v.save_link(None, "  ", url, &[]).is_err());
    assert!(v.save_link(Some(&[1; 32]), "Name", url, &[]).is_err());
    assert!(v.list_links().unwrap().is_empty());
    let profile = v.save_profile(None, "Alex", None, None).unwrap();
    let id = v
        .save_link(None, "  Home  ", url, std::slice::from_ref(&profile))
        .unwrap();
    assert!(
        v.save_link(Some(&id), "Changed", url, &[profile, vec![1; 32]])
            .is_err()
    );
    assert_eq!(v.list_links().unwrap()[0].name, "Home");
    assert_eq!(v.list_profiles().unwrap()[0].link_ids, vec![id]);
}
