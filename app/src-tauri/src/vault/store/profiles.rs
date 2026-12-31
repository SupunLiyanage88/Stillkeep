use super::{crypto, media::media_type, organization::metadata_id, Vault, VaultError};
use rusqlite::params;
use std::collections::HashMap;

#[derive(serde::Serialize)]
pub struct ProfileInfo {
    pub id: Vec<u8>,
    pub name: String,
    pub avatar_id: Option<Vec<u8>>,
    pub cover_id: Option<Vec<u8>>,
    pub file_ids: Vec<Vec<u8>>,
}

fn missing_profile() -> VaultError {
    VaultError::InvalidData("Profile not found in the vault.".into())
}

impl Vault {
    pub fn list_profiles(&self) -> Result<Vec<ProfileInfo>, VaultError> {
        let mut profiles = self.profile_headers()?;
        let mut by_id: HashMap<&[u8], _> = profiles
            .iter_mut()
            .map(|p| (p.id.as_slice(), &mut p.file_ids))
            .collect();
        let mut statement = self
            .store
            .conn
            .prepare("SELECT profile_id, file_id FROM profile_files")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let id: Vec<u8> = row.get(0)?;
            if let Some(items) = by_id.get_mut(id.as_slice()) {
                items.push(row.get(1)?);
            }
        }
        Ok(profiles)
    }

    fn profile_headers(&self) -> Result<Vec<ProfileInfo>, VaultError> {
        let key = crypto::derive_metadata_key(self.store.master_key())?;
        let mut statement = self.store.conn.prepare(
            "SELECT profile_id, name_nonce, name_ciphertext, avatar_id, cover_id FROM profiles",
        )?;
        let mut rows = statement.query([])?;
        let mut profiles = Vec::new();
        while let Some(row) = rows.next()? {
            let id: Vec<u8> = row.get(0)?;
            let nonce = row.get(1)?;
            let ciphertext: Vec<u8> = row.get(2)?;
            let metadata = crypto::decrypt_metadata(
                &key,
                self.store.vault_id(),
                &metadata_id(&id)?,
                &nonce,
                &ciphertext,
            )?;
            profiles.push(ProfileInfo {
                id,
                name: metadata.name,
                avatar_id: row.get(3)?,
                cover_id: row.get(4)?,
                file_ids: Vec::new(),
            });
        }
        Ok(profiles)
    }

    pub fn save_profile(
        &mut self,
        id: Option<&[u8]>,
        name: &str,
        avatar: Option<&[u8]>,
        cover: Option<&[u8]>,
    ) -> Result<Vec<u8>, VaultError> {
        let name = name.trim();
        if name.is_empty() || name.len() > 255 || name.chars().any(char::is_control) {
            return Err(VaultError::InvalidData(
                "Enter a profile name up to 255 bytes without control characters.".into(),
            ));
        }
        let tx = self.store.conn.unchecked_transaction()?;
        let folded = name.to_lowercase();
        if self
            .profile_headers()?
            .iter()
            .any(|p| Some(p.id.as_slice()) != id && p.name.to_lowercase() == folded)
        {
            return Err(VaultError::InvalidData(
                "A profile with that name already exists.".into(),
            ));
        }
        if avatar.is_some() || cover.is_some() {
            let files = self.list_files()?;
            for photo in [avatar, cover].into_iter().flatten() {
                let file = files
                    .iter()
                    .find(|f| f.id == photo)
                    .ok_or(VaultError::FileNotFound)?;
                if !media_type(&file.name).is_some_and(|mime| mime.starts_with("image/")) {
                    return Err(VaultError::InvalidData(
                        "Choose a supported vault image.".into(),
                    ));
                }
            }
        }
        let profile_id = id.map_or_else(|| crypto::random_bytes(32), |id| id.to_vec());
        let key = crypto::derive_metadata_key(self.store.master_key())?;
        let (ciphertext, nonce) = crypto::encrypt_metadata(
            &key,
            self.store.vault_id(),
            &metadata_id(&profile_id)?,
            name,
            0,
        )?;
        let values = params![profile_id, nonce, ciphertext, avatar, cover];
        if id.is_some() {
            if tx.execute(
                "UPDATE profiles SET name_nonce = ?2, name_ciphertext = ?3,
                avatar_id = ?4, cover_id = ?5 WHERE profile_id = ?1",
                values,
            )? == 0
            {
                return Err(missing_profile());
            }
        } else {
            tx.execute("INSERT INTO profiles (profile_id, name_nonce, name_ciphertext, avatar_id, cover_id)
                VALUES (?1, ?2, ?3, ?4, ?5)", values)?;
        }
        tx.commit()?;
        Ok(profile_id)
    }

    pub fn set_profile_items(
        &mut self,
        id: &[u8],
        files: &[Vec<u8>],
        add: bool,
    ) -> Result<(), VaultError> {
        let tx = self.store.conn.transaction()?;
        if !tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM profiles WHERE profile_id = ?1)",
            [id],
            |r| r.get::<_, bool>(0),
        )? {
            return Err(missing_profile());
        }
        {
            let mut exists = tx.prepare("SELECT EXISTS(SELECT 1 FROM files WHERE file_id = ?1)")?;
            let mut change = tx.prepare(if add {
                "INSERT INTO profile_files (profile_id, file_id) VALUES (?1, ?2)
                 ON CONFLICT(profile_id, file_id) DO NOTHING"
            } else {
                "DELETE FROM profile_files WHERE profile_id = ?1 AND file_id = ?2"
            })?;
            for file in files {
                if !exists.query_row([file], |r| r.get::<_, bool>(0))? {
                    return Err(VaultError::FileNotFound);
                }
                change.execute(params![id, file])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn delete_profile(&mut self, id: &[u8]) -> Result<(), VaultError> {
        if self
            .store
            .conn
            .execute("DELETE FROM profiles WHERE profile_id = ?1", [id])?
            == 0
        {
            return Err(missing_profile());
        }
        Ok(())
    }
}
