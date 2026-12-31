use super::{Vault, VaultError, crypto, organization::metadata_id};
use rusqlite::params;

#[derive(serde::Serialize)]
pub struct LinkInfo {
    pub id: Vec<u8>,
    pub name: String,
    pub url: String,
}

fn missing_link() -> VaultError {
    VaultError::InvalidData("Link not found in the vault.".into())
}

fn validate(name: &str, url: &str) -> Result<(), VaultError> {
    if name.is_empty() || name.chars().count() > 255 || name.chars().any(char::is_control) {
        return Err(VaultError::InvalidData(
            "Enter a display name of up to 255 characters.".into(),
        ));
    }
    if url.len() > 8192
        || url
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
        || !url
            .split_once("://")
            .is_some_and(|(_, host)| !host.starts_with('/'))
        || !tauri::Url::parse(url)
            .is_ok_and(|u| matches!(u.scheme(), "https" | "http") && u.has_host())
    {
        return Err(VaultError::InvalidData(
            "Enter a complete http:// or https:// URL without spaces (up to 8192 bytes).".into(),
        ));
    }
    Ok(())
}

impl Vault {
    pub fn list_links(&self) -> Result<Vec<LinkInfo>, VaultError> {
        let key = crypto::derive_metadata_key(self.store.master_key())?;
        let mut statement = self
            .store
            .conn
            .prepare("SELECT link_id, nonce, ciphertext FROM links ORDER BY rowid DESC")?;
        let mut rows = statement.query([])?;
        let mut links = Vec::new();
        while let Some(row) = rows.next()? {
            let id: Vec<u8> = row.get(0)?;
            let nonce = row.get(1)?;
            let ciphertext: Vec<u8> = row.get(2)?;
            let data = crypto::decrypt_metadata(
                &key,
                self.store.vault_id(),
                &metadata_id(&id)?,
                &nonce,
                &ciphertext,
            )?;
            let (name, url): (String, String) = serde_json::from_str(&data.name)
                .map_err(|_| VaultError::DamagedVault("Invalid link data.".into()))?;
            links.push(LinkInfo { id, name, url });
        }
        Ok(links)
    }

    pub fn save_link(
        &mut self,
        id: Option<&[u8]>,
        name: &str,
        url: &str,
        profiles: &[Vec<u8>],
    ) -> Result<Vec<u8>, VaultError> {
        let (name, url) = (name.trim(), url.trim());
        validate(name, url)?;
        // Preserve the exact URL, including percent escapes, query parameters and fragments.
        let data = serde_json::to_string(&(name, url))
            .map_err(|_| VaultError::InvalidData("Could not save link.".into()))?;
        let link_id = id.map_or_else(|| crypto::random_bytes(32), |id| id.to_vec());
        let key = crypto::derive_metadata_key(self.store.master_key())?;
        let (ciphertext, nonce) = crypto::encrypt_metadata(
            &key,
            self.store.vault_id(),
            &metadata_id(&link_id)?,
            &data,
            0,
        )?;
        let tx = self.store.conn.transaction()?;
        let values = params![link_id, nonce, ciphertext];
        if id.is_some() {
            if tx.execute(
                "UPDATE links SET nonce = ?2, ciphertext = ?3 WHERE link_id = ?1",
                values,
            )? == 0
            {
                return Err(missing_link());
            }
            tx.execute("DELETE FROM profile_links WHERE link_id = ?1", [&link_id])?;
        } else {
            tx.execute(
                "INSERT INTO links (link_id, nonce, ciphertext) VALUES (?1, ?2, ?3)",
                values,
            )?;
        }
        for profile in profiles {
            if !tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM profiles WHERE profile_id = ?1)",
                [profile],
                |row| row.get::<_, bool>(0),
            )? {
                return Err(VaultError::InvalidData(
                    "Profile not found in the vault.".into(),
                ));
            }
            tx.execute(
                "INSERT INTO profile_links (profile_id, link_id) VALUES (?1, ?2)
                ON CONFLICT(profile_id, link_id) DO NOTHING",
                params![profile, link_id],
            )?;
        }
        tx.commit()?;
        Ok(link_id)
    }

    pub fn delete_link(&mut self, id: &[u8]) -> Result<(), VaultError> {
        if self
            .store
            .conn
            .execute("DELETE FROM links WHERE link_id = ?1", [id])?
            == 0
        {
            return Err(missing_link());
        }
        Ok(())
    }
}
