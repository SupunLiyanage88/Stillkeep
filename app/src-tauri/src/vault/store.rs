use std::path::{Path, PathBuf};

use crate::vault::crypto;

pub use crate::vault::VaultError as VaultError;



pub struct VaultStore {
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
        // Reject creating a vault over an existing database file so the user's
        // vault is never silently overwritten.
        if path.exists() {
            return Err(VaultError::DamagedVault(
                "a vault already exists at this path".into(),
            ));
        }
        let mut vault = Self::new(path.clone())?;
        vault.init_header(passphrase)?;
        // After init_header, the master key is wrapped and stored; derive the
        // session keys from the (now-known) master key so the vault is ready to
        // use immediately after creation.
        let master_key_bytes = vault.master_key_bytes();
        let master_key_key = crypto::SecretKey::new(master_key_bytes)?;
        let stream_key = crypto::derive_stream_key(&master_key_key)?;
        let secretstream_key_key = crypto::sodium::crypto_secretstream::xchacha20poly1305::Key::from_bytes(stream_key.as_array())
            .map_err(|e| VaultError::SodiumError(e))?;
        vault.master_key_key = master_key_key;
        vault.secretstream_key_key = secretstream_key_key;
        Ok(vault)
    }

    pub fn open(path: PathBuf, passphrase: &[u8]) -> Result<Self, VaultError> {
        let mut vault = Self::new(path)?;
        vault.unlock(passphrase)?;
        Ok(vault)
    }

    fn new(path: PathBuf) -> Result<Self, VaultError> {
        let conn = rusqlite::Connection::open(&path).map_err(|e| VaultError::IoError(e.to_string()))?;
        Ok(Self {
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
    let row = rows.next().map_err(|e| VaultError::IoError(e.to_string()))?;
    let vault_id: Vec<u8> = row.expect("no header row").get(0).map_err(|e| VaultError::IoError(e.to_string()))?;
    let salt: Vec<u8> = row.expect("no header row").get(1).map_err(|e| VaultError::IoError(e.to_string()))?;
    let kdf_opslimit: i64 = row.expect("no header row").get(2).map_err(|e| VaultError::IoError(e.to_string()))?;
    let kdf_memlimit: i64 = row.expect("no header row").get(3).map_err(|e| VaultError::IoError(e.to_string()))?;
    let wrap_nonce: Vec<u8> = row.expect("no header row").get(4).map_err(|e| VaultError::IoError(e.to_string()))?;
    let wrapped: Vec<u8> = row.expect("no header row").get(5).map_err(|e| VaultError::IoError(e.to_string()))?;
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
        let mut stmt = conn.prepare("SELECT file_id, name_ciphertext, meta_ciphertext, stream_header FROM files ORDER BY file_id").map_err(|e| VaultError::IoError(e.to_string()))?;
        let rows = stmt.query([]).map_err(|e| VaultError::IoError(e.to_string()))?;
        let out: Vec<(Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>)> = rows
            .mapped(|row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                ))
            })
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| VaultError::DamagedVault(e.to_string()))?;
        let mut files = Vec::with_capacity(out.len());
        for (file_id, name_nonce, meta_ciphertext, _stream_header) in out {
            let file_id_arr: [u8; 16] = file_id[..16].try_into().map_err(|e: std::array::TryFromSliceError| VaultError::IoError(e.to_string()))?;
            let name_nonce_arr: [u8; 24] = name_nonce[..24].try_into().map_err(|_| VaultError::IoError("bad name_nonce".into()))?;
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
                version: 1,
                chunk_count: ((_meta.byte_count as usize + crypto::CHUNK_BLOCK_SIZE - 1) / crypto::CHUNK_BLOCK_SIZE) as u32,
                stored_size: _meta.byte_count,
                preview_cap: crypto::TEXT_PREVIEW_MAX_BYTES as u64,
            });
        }
        Ok(files)
    }

    pub fn import_file(&mut self, file_path: &Path, file_name: &str) -> Result<FileInfo, VaultError> {
        let file_bytes = std::fs::read(file_path).map_err(|e| VaultError::IoError(e.to_string()))?;
        let file_id = crypto::random_bytes(32);
        let file_id_arr: [u8; 16] = file_id[..16].try_into().map_err(|_| VaultError::IoError("bad file_id".into()))?;
        let name_nonce = crypto::random_bytes(24);
        let name_ciphertext = crypto::encrypt_metadata(
            self.store.master_key(),
            &self.store.vault_id(),
            &file_id_arr,
            file_name,
            file_bytes.len() as u64,
        )?;
        let meta_ciphertext = name_ciphertext.0;
        let stream_key = crypto::derive_stream_key(self.store.master_key())?;
        let mut push_state = crypto::init_stream_push(&stream_key)?;
        let stream_header = push_state.0;
        let chunk_aad = crypto::stream_aad(&self.store.vault_id(), &file_id_arr);
        let mut chunk_seq = 0u64;
        let mut offset = 0usize;
        while offset < file_bytes.len() {
            let end = (offset + crypto::CHUNK_BLOCK_SIZE).min(file_bytes.len());
            let block = &file_bytes[offset..end];
            let ct = crypto::push_chunk(&mut push_state.1, block, &chunk_aad, crypto::TAG_MESSAGE)?;
            store_chunk(&mut self.store, &file_id_arr, chunk_seq, &ct)?;
            chunk_seq += 1;
            offset = end;
        }
        let final_ct = crypto::finalize_stream(&mut push_state.1, &chunk_aad)?;
        store_chunk(&mut self.store, &file_id_arr, chunk_seq, &final_ct)?;
        chunk_seq += 1;
        let mut stmt = self.store.conn.prepare("INSERT INTO files (file_id, name_nonce, name_ciphertext, meta_ciphertext, stream_header) VALUES (?1, ?2, ?3, ?4, ?5)").map_err(|e| VaultError::IoError(e.to_string()))?;
        stmt.execute([
            &file_id as &dyn rusqlite::ToSql,
            &name_nonce as &dyn rusqlite::ToSql,
            &name_ciphertext.1 as &dyn rusqlite::ToSql,
            &meta_ciphertext as &dyn rusqlite::ToSql,
            &stream_header as &dyn rusqlite::ToSql,
        ]).map_err(|e| VaultError::IoError(e.to_string()))?;
        Ok(FileInfo {
            id: file_id,
            name: file_name.into(),
            version: 1,
            chunk_count: ((file_bytes.len() as u64 + crypto::CHUNK_BLOCK_SIZE as u64 - 1) / crypto::CHUNK_BLOCK_SIZE as u64) as u32,
            stored_size: file_bytes.len() as u64,
            preview_cap: crypto::TEXT_PREVIEW_MAX_BYTES as u64,
        })
    }

    pub fn read_file(&self, file_id: &[u8]) -> Result<Vec<u8>, VaultError> {
        let conn = &self.store.conn;
        let file_id_16: [u8; 16] = file_id[..16].try_into().map_err(|_| VaultError::InvalidData("bad file_id".into()))?;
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
            let ct = read_chunk(&self.store, &file_id_16, chunk_seq)?;
            if ct.is_empty() { break; }
            let (plaintext, tag) = crypto::pull_chunk(&mut pull_state, &ct, &chunk_aad)?;
            out.extend_from_slice(&plaintext);
            match tag {
                crypto::TAG_FINAL => break,
                _ => {}
            }
            chunk_seq += 1;
        }
        Ok(out)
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
        std::fs::write(out_path, &data).map_err(|e| VaultError::IoError(e.to_string()))?;
        Ok(())
    }

    pub fn change_passphrase(&mut self, _old_passphrase: &[u8], _new_passphrase: &[u8]) -> Result<(), VaultError> {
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
    pub version: u32,
    pub chunk_count: u32,
    pub stored_size: u64,
    pub preview_cap: u64,
}

fn store_chunk(store: &mut VaultStore, file_id: &[u8; 16], seq: u64, data: &[u8]) -> Result<(), VaultError> {
    let mut stmt = store.conn.prepare("INSERT INTO chunks (file_id, chunk_seq, ciphertext) VALUES (?1, ?2, ?3)").map_err(|e| VaultError::IoError(e.to_string()))?;
    stmt.execute([file_id as &dyn rusqlite::ToSql, &(seq as i64) as &dyn rusqlite::ToSql, &data as &dyn rusqlite::ToSql]).map_err(|e| VaultError::IoError(e.to_string()))?;
    Ok(())
}

fn read_chunk(store: &VaultStore, file_id: &[u8; 16], seq: u64) -> Result<Vec<u8>, VaultError> {
    let mut stmt = store.conn.prepare("SELECT ciphertext FROM chunks WHERE file_id = ?1 AND chunk_seq = ?2").map_err(|e| VaultError::IoError(e.to_string()))?;
    let mut rows = stmt.query([file_id as &dyn rusqlite::ToSql, &(seq as i64) as &dyn rusqlite::ToSql]).map_err(|e| VaultError::IoError(e.to_string()))?;
    match rows.next().map_err(|e| VaultError::IoError(e.to_string()))? {
        Some(row) => row.get(0).map_err(|e| VaultError::IoError(e.to_string())),
        None => Ok(Vec::new()),
    }
}

impl Drop for VaultStore {
    fn drop(&mut self) {
        // Connection closes on process exit; no explicit close needed for v1.
    }
}
