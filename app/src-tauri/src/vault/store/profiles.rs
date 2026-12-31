use super::{
    Vault, VaultError, crypto,
    media::media_type,
    organization::{metadata_id, require_folder},
};
use rusqlite::params;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PhotoCrop {
    pub x: f64,
    pub y: f64,
    pub zoom: f64,
    pub fit: bool,
}

#[derive(Default, Clone, Copy)]
pub struct ProfileOptions<'a> {
    pub folder: Option<&'a [u8]>,
    pub avatar_crop: Option<PhotoCrop>,
    pub cover_crop: Option<PhotoCrop>,
}

fn read_crop(row: &rusqlite::Row<'_>, start: usize) -> rusqlite::Result<Option<PhotoCrop>> {
    let Some(x) = row.get(start)? else {
        return Ok(None);
    };
    Ok(Some(PhotoCrop {
        x,
        y: row.get(start + 1)?,
        zoom: row.get(start + 2)?,
        fit: row.get(start + 3)?,
    }))
}

#[derive(serde::Serialize)]
pub struct ProfileInfo {
    pub id: Vec<u8>,
    pub name: String,
    pub avatar_id: Option<Vec<u8>>,
    pub cover_id: Option<Vec<u8>>,
    pub avatar_crop: Option<PhotoCrop>,
    pub cover_crop: Option<PhotoCrop>,
    pub file_ids: Vec<Vec<u8>>,
    pub link_ids: Vec<Vec<u8>>,
}

fn missing_profile() -> VaultError {
    VaultError::InvalidData("Profile not found in the vault.".into())
}

impl Vault {
    pub fn list_profiles(&self) -> Result<Vec<ProfileInfo>, VaultError> {
        let mut profiles = self.profile_headers()?;
        let mut by_id: HashMap<&[u8], _> = profiles
            .iter_mut()
            .map(|p| (p.id.as_slice(), (&mut p.file_ids, &mut p.link_ids)))
            .collect();
        let mut statement = self
            .store
            .conn
            .prepare("SELECT profile_id, file_id, 0 FROM profile_files
                      UNION ALL SELECT profile_id, link_id, 1 FROM profile_links")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let id: Vec<u8> = row.get(0)?;
            if let Some((files, links)) = by_id.get_mut(id.as_slice()) {
                if row.get::<_, bool>(2)? {
                    links.push(row.get(1)?);
                } else {
                    files.push(row.get(1)?);
                }
            }
        }
        Ok(profiles)
    }

    fn profile_headers(&self) -> Result<Vec<ProfileInfo>, VaultError> {
        let key = crypto::derive_metadata_key(self.store.master_key())?;
        let mut statement = self.store.conn.prepare(
            "SELECT p.profile_id, p.name_nonce, p.name_ciphertext, p.avatar_id, p.cover_id,
                    a.x, a.y, a.zoom, a.fit, c.x, c.y, c.zoom, c.fit
             FROM profiles p
             LEFT JOIN profile_crops a ON a.profile_id = p.profile_id AND a.slot = 'avatar' AND a.file_id = p.avatar_id
             LEFT JOIN profile_crops c ON c.profile_id = p.profile_id AND c.slot = 'cover' AND c.file_id = p.cover_id",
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
                avatar_crop: read_crop(row, 5)?,
                cover_crop: read_crop(row, 9)?,
                file_ids: Vec::new(),
                link_ids: Vec::new(),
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
        self.save_profile_with_options(id, name, avatar, cover, ProfileOptions::default())
    }

    pub fn save_profile_with_options(
        &mut self,
        id: Option<&[u8]>,
        name: &str,
        avatar: Option<&[u8]>,
        cover: Option<&[u8]>,
        options: ProfileOptions<'_>,
    ) -> Result<Vec<u8>, VaultError> {
        let name = name.trim();
        if name.is_empty() || name.len() > 255 || name.chars().any(char::is_control) {
            return Err(VaultError::InvalidData(
                "Enter a profile name up to 255 bytes without control characters.".into(),
            ));
        }
        let tx = self.store.conn.unchecked_transaction()?;
        if let Some(folder) = options.folder {
            if id.is_some() {
                return Err(VaultError::InvalidData(
                    "Choose a folder only when creating a profile.".into(),
                ));
            }
            require_folder(&tx, folder)?;
        }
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
        // Snapshot membership without changing any file's original folder.
        if let Some(folder) = options.folder {
            tx.execute(
                "WITH RECURSIVE subtree(id) AS (
                    SELECT ?1 UNION SELECT folder_id FROM folders JOIN subtree ON parent_id = subtree.id
                 )
                 INSERT INTO profile_files (profile_id, file_id)
                 SELECT ?2, file_id FROM file_folders JOIN subtree ON folder_id = subtree.id",
                params![folder, profile_id],
            )?;
            for photo in [avatar, cover].into_iter().flatten() {
                if !tx.query_row("SELECT EXISTS(SELECT 1 FROM profile_files WHERE profile_id = ?1 AND file_id = ?2)",
                    params![profile_id, photo], |row| row.get::<_, bool>(0))? {
                    return Err(VaultError::InvalidData("Choose a photo from the selected folder.".into()));
                }
            }
        }
        tx.execute(
            "DELETE FROM profile_crops WHERE profile_id = ?1",
            [&profile_id],
        )?;
        for (slot, photo, crop) in [
            ("avatar", avatar, options.avatar_crop),
            ("cover", cover, options.cover_crop),
        ] {
            let Some(crop) = crop else { continue };
            if photo.is_none()
                || !(0.0..=1.0).contains(&crop.x)
                || !(0.0..=1.0).contains(&crop.y)
                || !(1.0..=5.0).contains(&crop.zoom)
                || (crop.fit && crop.zoom != 1.0)
            {
                return Err(VaultError::InvalidData("Invalid photo framing.".into()));
            }
            tx.execute(
                "INSERT INTO profile_crops (profile_id, slot, file_id, x, y, zoom, fit)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![profile_id, slot, photo, crop.x, crop.y, crop.zoom, crop.fit],
            )?;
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
