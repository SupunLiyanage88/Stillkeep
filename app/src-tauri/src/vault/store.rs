use std::fs::OpenOptions;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

use crate::vault::crypto;

pub use crate::vault::VaultError as VaultError;

mod organization;
mod links;
pub use links::LinkInfo;
mod profiles;
pub use profiles::{PhotoCrop, ProfileInfo, ProfileOptions};
mod imports;
mod media;
pub use media::{MediaInfo, RANGE_LIMIT};
pub use imports::{ImportProgress, ImportSummary};
pub use organization::FolderInfo;


pub struct VaultStore {
    streams: std::collections::HashMap<String, media::Stream>,
    pub path: PathBuf,
    conn: rusqlite::Connection,
    pub master_key_key: crypto::SecretKey,
    pub secretstream_key_key: crypto::sodium::crypto_secretstream::xchacha20poly1305::Key,
    pub vault_id_key: [u8; 32],
    salt_key: [u8; 16],
    kdf_opslimit_key: u32,
    kdf_memlimit_key: u32,
}

impl VaultStore {
    pub fn create(path: PathBuf, passphrase: &[u8]) -> Result<Self, VaultError> {
        if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        OpenOptions::new().write(true).create_new(true).open(&path).map_err(|error| {
            if error.kind() == ErrorKind::AlreadyExists {
                VaultError::DamagedVault("a vault already exists at this path".into())
            } else {
                error.into()
            }
        })?;
        let result = Self::new(path.clone()).and_then(|mut vault| {
            vault.init_header(passphrase)?;
            vault.init_organization()?;
            Ok(vault)
        });
        if result.is_err() {
            std::fs::remove_file(&path)?;
        }
        result
    }

    pub fn open(path: PathBuf, passphrase: &[u8]) -> Result<Self, VaultError> {
        let mut vault = Self::new(path)?;
        vault.unlock(passphrase)?;
        vault.init_organization()?;
        Ok(vault)
    }

    fn new(path: PathBuf) -> Result<Self, VaultError> {
        let conn = rusqlite::Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)
            .map_err(|e| VaultError::IoError(e.to_string()))?;
        conn.pragma_update(None, "foreign_keys", true)?;
        Ok(Self {
            streams: Default::default(),
            path,
            conn,
            master_key_key: crypto::SecretKey::new_best_effort([0u8; 32]),
            secretstream_key_key: crypto::sodium::crypto_secretstream::xchacha20poly1305::Key::from_bytes(&[0u8; 32]).map_err(|e| VaultError::SodiumError(e))?,
            vault_id_key: [0u8; 32],
            salt_key: [0u8; 16],
            kdf_opslimit_key: 0,
            kdf_memlimit_key: 0,
        })
    }

    fn unlock(&mut self, passphrase: &[u8]) -> Result<(), VaultError> {
        let (master_key_bytes, vault_id, salt, kdf_opslimit, kdf_memlimit) = unlock_from_db(&self.conn, passphrase)?;
        let master_key_key = crypto::SecretKey::new(master_key_bytes)?;
        let stream_key = crypto::derive_stream_key(&master_key_key)?;
        let secretstream_key_key = crypto::sodium::crypto_secretstream::xchacha20poly1305::Key::from_bytes(stream_key.as_array())
            .map_err(|e| VaultError::SodiumError(e))?;
        self.master_key_key = master_key_key;
        self.secretstream_key_key = secretstream_key_key;
        self.vault_id_key = vault_id;
        self.salt_key = salt;
        self.kdf_opslimit_key = kdf_opslimit;
        self.kdf_memlimit_key = kdf_memlimit;
        Ok(())
    }

    fn init_header(&mut self, passphrase: &[u8]) -> Result<(), VaultError> {
        crypto::ensure_sodium()?;
        let vault_id = crypto::random_bytes(32);
        let vault_id_arr: [u8; 32] = <[u8; 32]>::try_from(vault_id.clone()).map_err(|_| VaultError::IoError("bad vault_id".into()))?;
        let salt = crypto::random_bytes(16);
        let salt_arr: [u8; 16] = <[u8; 16]>::try_from(salt.clone()).map_err(|_| VaultError::IoError("bad salt".into()))?;
        // Generate a real random master key (32 bytes).
        let master_key_arr = crypto::random_bytes(32);
        let master_key_arr: [u8; 32] = <[u8; 32]>::try_from(master_key_arr).map_err(|_| VaultError::IoError("bad master_key".into()))?;
        let wrap_key = crypto::derive_wrap_key(passphrase, &salt_arr)?;
        let (wrapped, wrap_nonce) = crypto::wrap_master_key(
            &master_key_arr,
            &wrap_key,
            crypto::FORMAT_VERSION,
            &vault_id_arr,
            &salt_arr,
            crypto::KDF_OPSLIMIT_V1 as u32,
            crypto::KDF_MEMLIMIT_V1 as u32,
        )?;
        // Store the wrapped master key (NOT the plaintext). The plaintext master
        // key is never persisted.
        let mut stmt = self.conn.prepare("CREATE TABLE IF NOT EXISTS vault_header (vault_id BLOB, salt BLOB, kdf_opslimit INTEGER, kdf_memlimit INTEGER, wrap_nonce BLOB, wrapped_master_key BLOB)").map_err(|e| VaultError::IoError(e.to_string()))?;
        stmt.execute([]).map_err(|e| VaultError::IoError(e.to_string()))?;
        let mut stmt = self.conn.prepare("INSERT INTO vault_header (vault_id, salt, kdf_opslimit, kdf_memlimit, wrap_nonce, wrapped_master_key) VALUES (?1, ?2, ?3, ?4, ?5, ?6)").map_err(|e| VaultError::IoError(e.to_string()))?;
        stmt.execute([
            &vault_id_arr as &dyn rusqlite::ToSql,
            &salt_arr as &dyn rusqlite::ToSql,
            &(crypto::KDF_OPSLIMIT_V1 as i64) as &dyn rusqlite::ToSql,
            &(crypto::KDF_MEMLIMIT_V1 as i64) as &dyn rusqlite::ToSql,
            &wrap_nonce as &dyn rusqlite::ToSql,
            &wrapped as &dyn rusqlite::ToSql,
        ]).map_err(|e| VaultError::IoError(e.to_string()))?;
        let mut stmt = self.conn.prepare("CREATE TABLE IF NOT EXISTS files (file_id BLOB PRIMARY KEY, name_nonce BLOB, name_ciphertext BLOB, meta_ciphertext BLOB, stream_header BLOB)").map_err(|e| VaultError::IoError(e.to_string()))?;
        stmt.execute([]).map_err(|e| VaultError::IoError(e.to_string()))?;
        let mut stmt = self.conn.prepare("CREATE TABLE IF NOT EXISTS chunks (file_id BLOB, chunk_seq INTEGER, ciphertext BLOB, PRIMARY KEY (file_id, chunk_seq))").map_err(|e| VaultError::IoError(e.to_string()))?;
        stmt.execute([]).map_err(|e| VaultError::IoError(e.to_string()))?;
        self.vault_id_key = vault_id_arr;
        self.salt_key = salt_arr;
        self.kdf_opslimit_key = crypto::KDF_OPSLIMIT_V1 as u32;
        self.kdf_memlimit_key = crypto::KDF_MEMLIMIT_V1 as u32;
        // Stash the plaintext master key in memory (locked) for session use.
        self.master_key_key = crypto::SecretKey::new(master_key_arr)?;
        let stream_key = crypto::derive_stream_key(&self.master_key_key)?;
        self.secretstream_key_key = crypto::sodium::crypto_secretstream::xchacha20poly1305::Key::from_bytes(stream_key.as_array())
            .map_err(|e| VaultError::SodiumError(e))?;
        Ok(())
    }

    pub fn master_key(&self) -> &crypto::SecretKey {
        &self.master_key_key
    }
    pub fn secretstream_key(&self) -> &crypto::sodium::crypto_secretstream::xchacha20poly1305::Key {
        &self.secretstream_key_key
    }
    pub fn vault_id(&self) -> &[u8; 32] {
        &self.vault_id_key
    }

    pub fn master_key_bytes(&self) -> [u8; 32] {
        self.master_key_key.as_array().clone()
    }
}

pub fn unlock_from_db(conn: &rusqlite::Connection, passphrase: &[u8]) -> Result<([u8; 32], [u8; 32], [u8; 16], u32, u32), VaultError> {
    let mut stmt = conn.prepare("SELECT vault_id, salt, kdf_opslimit, kdf_memlimit, wrap_nonce, wrapped_master_key FROM vault_header LIMIT 1").map_err(|e| VaultError::IoError(e.to_string()))?;
    let mut rows = stmt.query([]).map_err(|e| VaultError::IoError(e.to_string()))?;
    let row = rows.next()?.ok_or_else(|| VaultError::DamagedVault("Missing vault header.".into()))?;
    let vault_id: Vec<u8> = row.get(0)?;
    let salt: Vec<u8> = row.get(1)?;
    let kdf_opslimit: i64 = row.get(2)?;
    let kdf_memlimit: i64 = row.get(3)?;
    let wrap_nonce: Vec<u8> = row.get(4)?;
    let wrapped: Vec<u8> = row.get(5)?;
    if vault_id.len() != 32 || salt.len() != 16 || wrap_nonce.len() != 24 || wrapped.len() != 48 {
        return Err(VaultError::DamagedVault("bad header".into()));
    }
    let vault_id: [u8; 32] = <[u8; 32]>::try_from(vault_id.clone()).map_err(|_| VaultError::IoError("bad vault_id".into()))?;
    let salt: [u8; 16] = <[u8; 16]>::try_from(salt.clone()).map_err(|_| VaultError::IoError("bad salt".into()))?;
    let wrap_nonce: [u8; 24] = <[u8; 24]>::try_from(wrap_nonce.clone()).map_err(|_| VaultError::IoError("bad wrap_nonce".into()))?;
    let wrapped: &[u8] = wrapped.as_slice();
    let wrap_key = crypto::derive_wrap_key(passphrase, &salt)?;
    let master_key_bytes = crypto::unwrap_master_key(
        wrapped,
        &wrap_nonce,
        &wrap_key,
        crypto::FORMAT_VERSION,
        &vault_id,
        &salt,
        kdf_opslimit as u32,
        kdf_memlimit as u32,
    )?;
    Ok((master_key_bytes, vault_id, salt, kdf_opslimit as u32, kdf_memlimit as u32))
}

pub struct Vault {
    pub store: VaultStore,
    pub generation: u64,
}

impl Vault {
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn list_files(&self) -> Result<Vec<FileInfo>, VaultError> {
        let conn = &self.store.conn;
        let mut stmt = conn.prepare(
            "SELECT files.file_id, name_ciphertext, meta_ciphertext, folder_id
             FROM files LEFT JOIN file_folders ON files.file_id = file_folders.file_id
             ORDER BY files.file_id",
        )?;
        let rows = stmt.query([]).map_err(|e| VaultError::IoError(e.to_string()))?;
        let out = rows
            .mapped(|row| {
                Ok((
                    row.get::<_, Vec<u8>>(0)?,
                    row.get::<_, Vec<u8>>(1)?,
                    row.get::<_, Vec<u8>>(2)?,
                    row.get::<_, Option<Vec<u8>>>(3)?,
                ))
            })
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| VaultError::DamagedVault(e.to_string()))?;
        let mut files = Vec::with_capacity(out.len());
        for (file_id, name_nonce, meta_ciphertext, folder_id) in out {
            if file_id.len() != 32 {
                return Err(VaultError::FileCorrupt);
            }
            let file_id_arr: [u8; 16] = file_id[..16].try_into().map_err(|_| VaultError::FileCorrupt)?;
            let name_nonce_arr: [u8; 24] = name_nonce.try_into().map_err(|_| VaultError::FileCorrupt)?;
            let _meta = crypto::decrypt_metadata(
                self.store.master_key(),
                &self.store.vault_id(),
                &file_id_arr,
                &name_nonce_arr,
                &meta_ciphertext,
            )?;
            files.push(FileInfo {
                id: file_id.clone(),
                name: _meta.name,
                folder_id,
                version: 1,
                chunk_count: ((_meta.byte_count as usize + crypto::CHUNK_BLOCK_SIZE - 1) / crypto::CHUNK_BLOCK_SIZE) as u32,
                stored_size: _meta.byte_count,
                preview_cap: crypto::TEXT_PREVIEW_MAX_BYTES as u64,
            });
        }
        Ok(files)
    }

    pub fn import_file(&mut self, file_path: &Path, file_name: &str) -> Result<FileInfo, VaultError> {
        self.import_file_into(file_path, file_name, None)
    }

    pub fn import_file_into(
        &mut self,
        file_path: &Path,
        file_name: &str,
        folder_id: Option<&[u8]>,
    ) -> Result<FileInfo, VaultError> {
        let transaction = self.store.conn.unchecked_transaction()?;
        let info = self.insert_file(file_path, file_name, folder_id, |_| Ok(()))?;
        transaction.commit()?;
        Ok(info)
    }

    // The caller owns the transaction, which can include a whole directory tree.
    fn insert_file(
        &self,
        file_path: &Path,
        file_name: &str,
        folder_id: Option<&[u8]>,
        mut on_bytes: impl FnMut(u64) -> Result<(), VaultError>,
    ) -> Result<FileInfo, VaultError> {
        let mut source = std::fs::File::open(file_path)?;
        if !source.metadata()?.is_file() {
            return Err(VaultError::IoError("Only regular files can be imported.".into()));
        }
        let file_id = crypto::random_bytes(32);
        let file_id_arr: [u8; 16] = file_id[..16].try_into().map_err(|_| VaultError::IoError("bad file_id".into()))?;
        let name_nonce = crypto::random_bytes(24);
        let stream_key = crypto::derive_stream_key(self.store.master_key())?;
        let mut push_state = crypto::init_stream_push(&stream_key)?;
        let stream_header = push_state.0;
        let chunk_aad = crypto::stream_aad(&self.store.vault_id(), &file_id_arr);
        let conn = &self.store.conn;
        let mut chunk_seq = 0u64;
        let mut stored_size = 0;
        let mut block = Vec::with_capacity(crypto::CHUNK_BLOCK_SIZE);
        loop {
            block.clear();
            let len = (&mut source).take(crypto::CHUNK_BLOCK_SIZE as u64).read_to_end(&mut block)?;
            if len == 0 { break; }
            let ct = crypto::push_chunk(&mut push_state.1, &block, &chunk_aad, crypto::TAG_MESSAGE)?;
            store_chunk(conn, &file_id_arr, chunk_seq, &ct)?;
            chunk_seq += 1;
            stored_size += len as u64;
            on_bytes(stored_size)?;
        }
        let final_ct = crypto::finalize_stream(&mut push_state.1, &chunk_aad)?;
        store_chunk(conn, &file_id_arr, chunk_seq, &final_ct)?;
        let (meta_ciphertext, nonce) = crypto::encrypt_metadata(
            self.store.master_key(), self.store.vault_id(), &file_id_arr, file_name, stored_size,
        )?;
        conn.execute("INSERT INTO files (file_id, name_nonce, name_ciphertext, meta_ciphertext, stream_header) VALUES (?1, ?2, ?3, ?4, ?5)", [
            &file_id as &dyn rusqlite::ToSql,
            &name_nonce as &dyn rusqlite::ToSql,
            &nonce as &dyn rusqlite::ToSql,
            &meta_ciphertext as &dyn rusqlite::ToSql,
            &stream_header as &dyn rusqlite::ToSql,
        ])?;
        if folder_id.is_some() {
            organization::set_file_folder(conn, &file_id, folder_id)?;
        }
        Ok(FileInfo {
            id: file_id,
            name: file_name.into(),
            folder_id: folder_id.map(<[u8]>::to_vec),
            version: 1,
            chunk_count: chunk_seq as u32,
            stored_size,
            preview_cap: crypto::TEXT_PREVIEW_MAX_BYTES as u64,
        })
    }

    pub fn read_file(&self, file_id: &[u8]) -> Result<Vec<u8>, VaultError> {
        self.read_media(file_id, usize::MAX)
    }

    pub fn read_media(&self, file_id: &[u8], limit: usize) -> Result<Vec<u8>, VaultError> {
        let conn = &self.store.conn;
        let file_id_16: [u8; 16] = file_id.get(..16).and_then(|id| id.try_into().ok())
            .ok_or_else(|| VaultError::InvalidData("bad file_id".into()))?;
        let mut stmt = conn.prepare("SELECT stream_header FROM files WHERE file_id = ?1").map_err(|e| VaultError::IoError(e.to_string()))?;
        let mut rows = stmt.query([&file_id as &dyn rusqlite::ToSql]).map_err(|e| VaultError::IoError(e.to_string()))?;
        let header: Vec<u8> = match rows.next().map_err(|e| VaultError::IoError(e.to_string()))? {
            Some(row) => row.get(0).map_err(|e| VaultError::IoError(e.to_string()))?,
            None => return Err(VaultError::FileNotFound),
        };
        let header_arr: [u8; 24] = header.try_into().map_err(|_| VaultError::DamagedVault("bad stream header".into()))?;
        let stream_key = crypto::derive_stream_key(self.store.master_key())?;
        let mut pull_state = crypto::init_stream_pull(&header_arr, &stream_key)?;
        let chunk_aad = crypto::stream_aad(&self.store.vault_id(), &file_id_16);
        let mut out = Vec::new();
        let mut chunk_seq = 0u64;
        loop {
            let ct = read_chunk(&self.store, &file_id_16, chunk_seq)?
                .ok_or(VaultError::FileCorrupt)?;
            let (plaintext, tag) = crypto::pull_chunk(&mut pull_state, &ct, &chunk_aad)?;
            if tag == crypto::TAG_FINAL {
                if !plaintext.is_empty() || read_chunk(&self.store, &file_id_16, chunk_seq + 1)?.is_some() {
                    return Err(VaultError::FileCorrupt);
                }
                return Ok(out);
            }
            crypto::validate_data_tag(tag)?;
            if plaintext.len() > limit - out.len() {
                return Err(VaultError::PreviewUnavailable);
            }
            out.extend_from_slice(&plaintext);
            chunk_seq += 1;
        }
    }

    pub fn preview_file(&self, file_id: &[u8]) -> Result<Option<Vec<u8>>, VaultError> {
        let data = self.read_file(file_id)?;
        if data.len() > crypto::TEXT_PREVIEW_MAX_BYTES {
            Ok(Some(data[..crypto::TEXT_PREVIEW_MAX_BYTES].into()))
        } else {
            Ok(Some(data))
        }
    }

    pub fn export_file(&self, file_id: &[u8], out_path: &Path) -> Result<(), VaultError> {
        let data = self.read_file(file_id)?;
        let mut file = OpenOptions::new().write(true).create_new(true).open(out_path)?;
        if let Err(error) = file.write_all(&data).and_then(|()| file.sync_all()) {
            drop(file);
            std::fs::remove_file(out_path)?;
            return Err(error.into());
        }
        Ok(())
    }

    /// Change the vault passphrase by re-authenticating with the current one and
    /// atomically rewrapping the existing master key under a fresh salt and
    /// nonce. The vault master key (and therefore all encrypted data) is unchanged.
    pub fn change_passphrase(&mut self, old_passphrase: &[u8], new_passphrase: &[u8]) -> Result<(), VaultError> {
        if new_passphrase.is_empty() {
            return Err(VaultError::EmptyPassphrase);
        }

        // Re-authenticate against the stored header with the current passphrase.
        let (master_key_bytes, vault_id, _old_salt, kdf_opslimit, kdf_memlimit) =
            unlock_from_db(&self.store.conn, old_passphrase)?;
        if master_key_bytes != *self.store.master_key().as_array() {
            return Err(VaultError::IncorrectPassphrase);
        }

        // Rewrap the same master key with a fresh salt and nonce.
        let new_salt_arr: [u8; 16] = crypto::random_bytes(16)
            .try_into()
            .map_err(|_| VaultError::IoError("bad salt".into()))?;
        let new_wrap_key = crypto::derive_wrap_key(new_passphrase, &new_salt_arr)?;
        let (new_wrapped, new_wrap_nonce) = crypto::wrap_master_key(
            &master_key_bytes,
            &new_wrap_key,
            crypto::FORMAT_VERSION,
            &vault_id,
            &new_salt_arr,
            kdf_opslimit,
            kdf_memlimit,
        )?;

        let transaction = self.store.conn.transaction()?;
        let updated = transaction.execute(
            "UPDATE vault_header SET salt = ?1, wrap_nonce = ?2, wrapped_master_key = ?3",
            [
                &new_salt_arr as &dyn rusqlite::ToSql,
                &new_wrap_nonce as &dyn rusqlite::ToSql,
                &new_wrapped as &dyn rusqlite::ToSql,
            ],
        )?;
        if updated != 1 {
            return Err(VaultError::DamagedVault(
                "Expected exactly one vault header row.".into(),
            ));
        }
        transaction.commit()?;

        self.store.salt_key = new_salt_arr;
        self.store.kdf_opslimit_key = kdf_opslimit;
        self.store.kdf_memlimit_key = kdf_memlimit;
        Ok(())
    }

    pub fn backup(&self, _dest_path: &Path) -> Result<(), VaultError> {
        Ok(())
    }
}

#[derive(serde::Serialize)]
pub struct FileInfo {
    pub id: Vec<u8>,
    pub name: String,
    pub folder_id: Option<Vec<u8>>,
    pub version: u32,
    pub chunk_count: u32,
    pub stored_size: u64,
    pub preview_cap: u64,
}

fn store_chunk(conn: &rusqlite::Connection, file_id: &[u8; 16], seq: u64, data: &[u8]) -> Result<(), VaultError> {
    let mut stmt = conn.prepare("INSERT INTO chunks (file_id, chunk_seq, ciphertext) VALUES (?1, ?2, ?3)").map_err(|e| VaultError::IoError(e.to_string()))?;
    stmt.execute([file_id as &dyn rusqlite::ToSql, &(seq as i64) as &dyn rusqlite::ToSql, &data as &dyn rusqlite::ToSql]).map_err(|e| VaultError::IoError(e.to_string()))?;
    Ok(())
}

fn read_chunk(store: &VaultStore, file_id: &[u8; 16], seq: u64) -> Result<Option<Vec<u8>>, VaultError> {
    let mut stmt = store.conn.prepare("SELECT ciphertext FROM chunks WHERE file_id = ?1 AND chunk_seq = ?2").map_err(|e| VaultError::IoError(e.to_string()))?;
    let mut rows = stmt.query([file_id as &dyn rusqlite::ToSql, &(seq as i64) as &dyn rusqlite::ToSql]).map_err(|e| VaultError::IoError(e.to_string()))?;
    match rows.next().map_err(|e| VaultError::IoError(e.to_string()))? {
        Some(row) => row.get(0).map(Some).map_err(|e| VaultError::IoError(e.to_string())),
        None => Ok(None),
    }
}

impl Drop for VaultStore {
    fn drop(&mut self) {
        // Connection closes on process exit; no explicit close needed for v1.
    }
}
