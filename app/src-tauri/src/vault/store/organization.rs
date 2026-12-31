use rusqlite::{Connection, params};

use super::{Vault, VaultError, VaultStore, crypto};

#[derive(serde::Serialize)]
pub struct FolderInfo {
    pub id: Vec<u8>,
    pub parent_id: Option<Vec<u8>>,
    pub name: String,
}

impl VaultStore {
    pub(super) fn init_organization(&self) -> Result<(), VaultError> {
        let transaction = self.conn.unchecked_transaction()?;
        transaction.execute_batch(
            "CREATE TABLE IF NOT EXISTS folders (
                folder_id BLOB PRIMARY KEY NOT NULL,
                parent_id BLOB REFERENCES folders(folder_id) ON DELETE RESTRICT,
                name_nonce BLOB NOT NULL,
                name_ciphertext BLOB NOT NULL
            );
            CREATE TABLE IF NOT EXISTS file_folders (
                file_id BLOB PRIMARY KEY NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
                folder_id BLOB NOT NULL REFERENCES folders(folder_id) ON DELETE RESTRICT
            );
            CREATE TABLE IF NOT EXISTS profiles (
                profile_id BLOB PRIMARY KEY NOT NULL,
                name_nonce BLOB NOT NULL,
                name_ciphertext BLOB NOT NULL,
                avatar_id BLOB REFERENCES files(file_id) ON DELETE SET NULL,
                cover_id BLOB REFERENCES files(file_id) ON DELETE SET NULL
            );
            CREATE TABLE IF NOT EXISTS profile_files (
                profile_id BLOB NOT NULL REFERENCES profiles(profile_id) ON DELETE CASCADE,
                file_id BLOB NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
                PRIMARY KEY (profile_id, file_id)
            );
            CREATE INDEX IF NOT EXISTS profile_files_by_file ON profile_files(file_id);
            CREATE TABLE IF NOT EXISTS profile_crops (
                profile_id BLOB NOT NULL REFERENCES profiles(profile_id) ON DELETE CASCADE,
                slot TEXT NOT NULL CHECK (slot IN ('avatar', 'cover')),
                file_id BLOB NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
                x REAL NOT NULL CHECK (x BETWEEN 0 AND 1),
                y REAL NOT NULL CHECK (y BETWEEN 0 AND 1),
                zoom REAL NOT NULL CHECK (zoom BETWEEN 1 AND 5),
                fit INTEGER NOT NULL CHECK (fit IN (0, 1)),
                PRIMARY KEY (profile_id, slot)
            );
            CREATE TABLE IF NOT EXISTS links (
                link_id BLOB PRIMARY KEY NOT NULL,
                nonce BLOB NOT NULL,
                ciphertext BLOB NOT NULL
            );
            CREATE TABLE IF NOT EXISTS profile_links (
                profile_id BLOB NOT NULL REFERENCES profiles(profile_id) ON DELETE CASCADE,
                link_id BLOB NOT NULL REFERENCES links(link_id) ON DELETE CASCADE,
                PRIMARY KEY (profile_id, link_id)
            );
            CREATE INDEX IF NOT EXISTS profile_links_by_link ON profile_links(link_id);",
        )?;
        transaction.commit()?;
        Ok(())
    }
}

impl Vault {
    pub fn list_folders(&self) -> Result<Vec<FolderInfo>, VaultError> {
        read_folders(
            &self.store.conn,
            &crypto::derive_metadata_key(self.store.master_key())?,
            self.store.vault_id(),
        )
    }

    pub fn create_folder(&mut self, parent_id: Option<&[u8]>, name: &str) -> Result<Vec<u8>, VaultError> {
        let name = name.trim();
        let transaction = self.store.conn.unchecked_transaction()?;
        if let Some(parent_id) = parent_id {
            require_folder(&transaction, parent_id)?;
        }
        let folded_name = name.to_lowercase();
        if self.list_folders()?.iter().any(|folder| {
            folder.parent_id.as_deref() == parent_id && folder.name.to_lowercase() == folded_name
        }) {
            return Err(VaultError::InvalidData("A folder with that name already exists here.".into()));
        }
        let id = self.insert_folder(parent_id, name)?;
        transaction.commit()?;
        Ok(id)
    }

    pub(super) fn insert_folder(&self, parent_id: Option<&[u8]>, name: &str) -> Result<Vec<u8>, VaultError> {
        if name.is_empty() || name == "." || name == ".." || name.len() > 255
            || name.chars().any(|ch| ch.is_control() || matches!(ch, '/' | '\\'))
        {
            return Err(VaultError::InvalidData(
                "Enter a folder name up to 255 bytes without slashes or control characters.".into(),
            ));
        }
        let key = crypto::derive_metadata_key(self.store.master_key())?;
        let vault_id = *self.store.vault_id();
        let id = crypto::random_bytes(32);
        let (ciphertext, nonce) = crypto::encrypt_metadata(&key, &vault_id, &metadata_id(&id)?, name, 0)?;
        self.store.conn.execute(
            "INSERT INTO folders (folder_id, parent_id, name_nonce, name_ciphertext) VALUES (?1, ?2, ?3, ?4)",
            params![id, parent_id, nonce, ciphertext],
        )?;
        Ok(id)
    }

    pub fn move_folder(&mut self, id: &[u8], parent_id: Option<&[u8]>) -> Result<(), VaultError> {
        let transaction = self.store.conn.unchecked_transaction()?;
        let folders = self.list_folders()?;
        let folder = folders.iter().find(|entry| entry.id == id)
            .ok_or_else(|| VaultError::InvalidData("Folder not found in the vault.".into()))?;
        if let Some(parent) = parent_id {
            require_folder(&transaction, parent)?;
            let cycle: bool = transaction.query_row(
                "WITH RECURSIVE subtree(id) AS (
                    SELECT ?1 UNION SELECT folder_id FROM folders JOIN subtree ON parent_id = subtree.id
                ) SELECT EXISTS(SELECT 1 FROM subtree WHERE id = ?2)",
                params![id, parent],
                |row| row.get(0),
            )?;
            if cycle {
                return Err(VaultError::InvalidData("A folder cannot be moved inside itself.".into()));
            }
        }
        let name = folder.name.to_lowercase();
        if folders.iter().any(|other| other.id != id && other.parent_id.as_deref() == parent_id
            && other.name.to_lowercase() == name) {
            return Err(VaultError::InvalidData("A folder with that name already exists here.".into()));
        }
        transaction.execute("UPDATE folders SET parent_id = ?1 WHERE folder_id = ?2", params![parent_id, id])?;
        transaction.commit()?;
        Ok(())
    }

    pub fn move_file(&mut self, file_id: &[u8], folder_id: Option<&[u8]>) -> Result<(), VaultError> {
        let transaction = self.store.conn.transaction()?;
        let exists: bool = transaction.query_row(
            "SELECT EXISTS (SELECT 1 FROM files WHERE file_id = ?1)",
            [file_id],
            |row| row.get(0),
        )?;
        if !exists {
            return Err(VaultError::FileNotFound);
        }
        set_file_folder(&transaction, file_id, folder_id)?;
        transaction.commit()?;
        Ok(())
    }

    pub fn delete_file(&mut self, file_id: &[u8]) -> Result<(), VaultError> {
        let stream_id = metadata_id(file_id)?;
        let transaction = self.store.conn.transaction()?;
        if transaction.execute("DELETE FROM files WHERE file_id = ?1", [file_id])? == 0 {
            return Err(VaultError::FileNotFound);
        }
        // Chunk IDs use only the first 16 bytes of a file ID in the existing format.
        transaction.execute(
            "DELETE FROM chunks WHERE file_id = ?1
             AND NOT EXISTS (SELECT 1 FROM files WHERE substr(file_id, 1, 16) = ?1)",
            [stream_id],
        )?;
        transaction.commit()?;
        self.store.streams.retain(|_, stream| stream.id != stream_id);
        Ok(())
    }

    pub fn delete_folder(&mut self, folder_id: &[u8]) -> Result<(), VaultError> {
        let transaction = self.store.conn.transaction()?;
        require_folder(&transaction, folder_id)?;
        let deleted = transaction.execute(
            "DELETE FROM folders WHERE folder_id = ?1
             AND NOT EXISTS (SELECT 1 FROM folders WHERE parent_id = ?1)
             AND NOT EXISTS (SELECT 1 FROM file_folders WHERE folder_id = ?1)",
            [folder_id],
        )?;
        if deleted == 0 {
            return Err(VaultError::InvalidData("Move or delete the contents before deleting this folder.".into()));
        }
        transaction.commit()?;
        Ok(())
    }
}

fn read_folders(
    conn: &Connection,
    key: &crypto::SecretKey,
    vault_id: &[u8; 32],
) -> Result<Vec<FolderInfo>, VaultError> {
    let mut statement = conn.prepare("SELECT folder_id, parent_id, name_nonce, name_ciphertext FROM folders")?;
    let mut rows = statement.query([])?;
    let mut folders = Vec::new();
    while let Some(row) = rows.next()? {
        let id: Vec<u8> = row.get(0)?;
        let parent_id = row.get(1)?;
        let nonce: [u8; 24] = row.get(2)?;
        let ciphertext: Vec<u8> = row.get(3)?;
        let metadata = crypto::decrypt_metadata(key, vault_id, &metadata_id(&id)?, &nonce, &ciphertext)?;
        folders.push(FolderInfo { id, parent_id, name: metadata.name });
    }
    Ok(folders)
}

pub(super) fn metadata_id(id: &[u8]) -> Result<[u8; 16], VaultError> {
    if id.len() != 32 {
        return Err(VaultError::InvalidData("Invalid vault item ID.".into()));
    }
    let mut short_id = [0; 16];
    short_id.copy_from_slice(&id[..16]);
    Ok(short_id)
}

pub(super) fn require_folder(conn: &Connection, id: &[u8]) -> Result<(), VaultError> {
    let exists: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM folders WHERE folder_id = ?1)",
        [id],
        |row| row.get(0),
    )?;
    if !exists {
        return Err(VaultError::InvalidData("Folder not found in the vault.".into()));
    }
    Ok(())
}

pub(super) fn set_file_folder(
    conn: &Connection,
    file_id: &[u8],
    folder_id: Option<&[u8]>,
) -> Result<(), VaultError> {
    if let Some(folder_id) = folder_id {
        require_folder(conn, folder_id)?;
        conn.execute(
            "INSERT INTO file_folders (file_id, folder_id) VALUES (?1, ?2)
             ON CONFLICT (file_id) DO UPDATE SET folder_id = excluded.folder_id",
            params![file_id, folder_id],
        )?;
    } else {
        conn.execute("DELETE FROM file_folders WHERE file_id = ?1", [file_id])?;
    }
    Ok(())
}
