//! Authenticated, seekable reads of the existing sequential vault format.
use super::{Vault, VaultError, crypto};
use libsodium_sys as sodium;
use rusqlite::{Connection, OptionalExtension};

const BLOCK: u64 = crypto::CHUNK_BLOCK_SIZE as u64;
const STEP: u64 = 16;
pub const RANGE_LIMIT: u64 = BLOCK * STEP;

#[derive(serde::Serialize, Clone)]
pub struct MediaInfo {
    pub token: String,
    pub size: u64,
    pub mime: &'static str,
    pub dimensions: Option<(usize, usize)>,
}

// libsodium-rs's PullState is not cloneable. Use the same library's public
// C API for its copyable pull state. Never serialize checkpoints or reuse a
// push state. Only verified data records advance the checkpoint index.
#[derive(Clone)]
struct Checkpoint(sodium::crypto_secretstream_xchacha20poly1305_state);

impl Drop for Checkpoint {
    fn drop(&mut self) {
        // SAFETY: the complete owned state is writable until drop returns.
        unsafe {
            sodium::sodium_memzero(std::ptr::from_mut(&mut self.0).cast(), size_of_val(&self.0))
        };
    }
}

impl Checkpoint {
    fn new(header: &[u8; 24], key: &[u8]) -> Result<Self, VaultError> {
        if key.len() != 32 {
            return Err(VaultError::FileCorrupt);
        }
        let mut state = std::mem::MaybeUninit::uninit();
        // SAFETY: sodium is initialized by vault creation/unlock, the input
        // buffers have the exact required sizes, and success initializes state.
        unsafe {
            if sodium::crypto_secretstream_xchacha20poly1305_init_pull(
                state.as_mut_ptr(),
                header.as_ptr(),
                key.as_ptr(),
            ) != 0
            {
                return Err(VaultError::FileCorrupt);
            }
            Ok(Self(state.assume_init()))
        }
    }

    fn pull(&mut self, encrypted: &[u8], aad: &[u8], plain: &mut [u8]) -> Result<u8, VaultError> {
        if encrypted.len() != plain.len() + crypto::AEAD_ABYTES {
            return Err(VaultError::FileCorrupt);
        }
        let mut written = 0;
        let mut tag = 0;
        // SAFETY: output is exactly ciphertext length minus secretstream overhead.
        // The slices are distinct and live throughout this synchronous call.
        let result = unsafe {
            sodium::crypto_secretstream_xchacha20poly1305_pull(
                &mut self.0,
                plain.as_mut_ptr(),
                &mut written,
                &mut tag,
                encrypted.as_ptr(),
                encrypted.len() as u64,
                aad.as_ptr(),
                aad.len() as u64,
            )
        };
        if result != 0 || written != plain.len() as u64 {
            return Err(VaultError::FileCorrupt);
        }
        Ok(tag)
    }
}

pub(super) struct Stream {
    pub(super) id: [u8; 16],
    info: MediaInfo,
    aad: Vec<u8>,
    // Box keeps key material in place when the vector grows.
    checkpoints: Vec<Box<Checkpoint>>,
    thumbnail: bool,
}

pub(super) fn media_type(name: &str) -> Option<&'static str> {
    Some(
        match name.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
            "mp4" | "m4v" => "video/mp4",
            "webm" => "video/webm",
            "mov" => "video/quicktime",
            "mkv" => "video/x-matroska",
            "ogv" => "video/ogg",
            "jpg" | "jpeg" => "image/jpeg",
            "png" => "image/png",
            "bmp" => "image/bmp",
            "webp" => "image/webp",
            "avif" => "image/avif",
            "gif" => "image/gif",
            "ico" => "image/x-icon",
            _ => return None,
        },
    )
}

impl Vault {
    pub fn open_media(&mut self, file_id: &[u8], thumbnail: bool) -> Result<MediaInfo, VaultError> {
        if self.store.streams.len() >= 8 {
            return Err(VaultError::Busy);
        }
        let id: [u8; 16] = file_id
            .get(..16)
            .ok_or(VaultError::FileNotFound)?
            .try_into()
            .unwrap();
        let conn = &self.store.conn;
        let (nonce, encrypted, header) = conn
            .query_row(
                "SELECT name_ciphertext,meta_ciphertext,stream_header FROM files
             WHERE file_id=?1 AND length(meta_ciphertext)<=65536",
                [file_id],
                |row| {
                    Ok((
                        row.get::<_, [u8; 24]>(0)?,
                        row.get::<_, Vec<u8>>(1)?,
                        row.get::<_, [u8; 24]>(2)?,
                    ))
                },
            )
            .optional()?
            .ok_or(VaultError::FileNotFound)?;
        let metadata = crypto::decrypt_metadata(
            self.store.master_key(),
            self.store.vault_id(),
            &id,
            &nonce,
            &encrypted,
        )?;
        let mime = media_type(&metadata.name).ok_or(VaultError::PreviewUnavailable)?;
        let size = metadata.byte_count;
        // Reject missing/extra tails up front without reading the whole file.
        let tail: Option<(i64, i64)> = conn.query_row(
            "SELECT chunk_seq,length(ciphertext) FROM chunks WHERE file_id=?1 ORDER BY chunk_seq DESC LIMIT 1",
            [id], |row| Ok((row.get(0)?, row.get(1)?)),
        ).optional()?;
        if size == 0 || tail != Some((size.div_ceil(BLOCK) as i64, crypto::AEAD_ABYTES as i64)) {
            return Err(VaultError::FileCorrupt);
        }
        let token = crate::hex(&crypto::random_bytes(24));
        let mut info = MediaInfo {
            token: token.clone(),
            size,
            mime,
            dimensions: None,
        };
        let initial = Checkpoint::new(&header, self.store.secretstream_key().as_bytes())?;
        let mut stream = Stream {
            id,
            info: info.clone(),
            aad: crypto::stream_aad(self.store.vault_id(), &id),
            checkpoints: vec![Box::new(initial)],
            thumbnail,
        };
        if mime.starts_with("image/") {
            let prefix = stream
                .read(conn, 0, size.min(BLOCK))?
                .ok_or(VaultError::FileCorrupt)?;
            info.dimensions = imagesize::blob_size(&prefix)
                .ok()
                .map(|d| (d.width, d.height));
            stream.info.dimensions = info.dimensions;
        }
        self.store.streams.insert(token, stream);
        Ok(info)
    }

    pub fn close_media(&mut self, token: &str) {
        self.store.streams.remove(token);
    }

    pub fn media_info(&self, token: &str) -> Result<MediaInfo, VaultError> {
        self.store
            .streams
            .get(token)
            .map(|s| s.info.clone())
            .ok_or(VaultError::FileNotFound)
    }

    /// None means a forward seek needs another step. Release the session lock
    /// between steps so closing a long seek or locking the vault is immediate.
    pub fn media_step(
        &mut self,
        token: &str,
        start: u64,
        end: u64,
    ) -> Result<Option<Vec<u8>>, VaultError> {
        let stream = self
            .store
            .streams
            .get_mut(token)
            .ok_or(VaultError::FileNotFound)?;
        // A background poster request must not scan a multi-GB movie for its trailer.
        if stream.thumbnail && stream.info.mime.starts_with("video/") && end > 8 * RANGE_LIMIT {
            return Err(VaultError::PreviewUnavailable);
        }
        if start >= end || end > stream.info.size || end - start > RANGE_LIMIT {
            return Err(VaultError::PreviewUnavailable);
        }
        stream.read(&self.store.conn, start, end)
    }
}

impl Stream {
    fn read(
        &mut self,
        conn: &Connection,
        start: u64,
        end: u64,
    ) -> Result<Option<Vec<u8>>, VaultError> {
        let index = (start / RANGE_LIMIT).min((self.checkpoints.len() - 1) as u64);
        let mut state = self.checkpoints[index as usize].as_ref().clone();
        let first = index * STEP;
        let seeking = start >= (index + 1) * RANGE_LIMIT;
        let last = if seeking {
            first + STEP
        } else {
            end.div_ceil(BLOCK)
        };
        let final_record = last == self.info.size.div_ceil(BLOCK);
        let mut query = conn.prepare_cached(
            "SELECT chunk_seq,ciphertext FROM chunks
             WHERE file_id=?1 AND chunk_seq BETWEEN ?2 AND ?3 AND length(ciphertext)<=?4 ORDER BY chunk_seq",
        )?;
        let mut rows = query.query(rusqlite::params![
            self.id,
            first as i64,
            last as i64 - 1 + i64::from(final_record),
            crypto::MAX_CHUNK_CIPHERTEXT as i64
        ])?;
        let mut scratch = vec![0u8; BLOCK as usize];
        let mut result = Vec::with_capacity(if seeking { 0 } else { (end - start) as usize });
        for seq in first..last + u64::from(final_record) {
            let row = rows.next()?.ok_or(VaultError::FileCorrupt)?;
            if row.get::<_, i64>(0)? != seq as i64 {
                return Err(VaultError::FileCorrupt);
            }
            let encrypted = row
                .get_ref(1)?
                .as_blob()
                .map_err(|_| VaultError::FileCorrupt)?;
            if seq == last {
                if state.pull(encrypted, &self.aad, &mut [])? != crypto::TAG_FINAL {
                    return Err(VaultError::FileCorrupt);
                }
                break;
            }
            let offset = seq * BLOCK;
            let len = (self.info.size - offset).min(BLOCK);
            let plain = &mut scratch[..len as usize];
            crypto::validate_data_tag(state.pull(encrypted, &self.aad, plain)?)?;
            if seq + 1 == self.checkpoints.len() as u64 * STEP {
                self.checkpoints.push(Box::new(state.clone()));
            }
            if offset + len > start {
                let from = start.saturating_sub(offset) as usize;
                let to = (end - offset).min(len) as usize;
                result.extend_from_slice(&plain[from..to]);
            }
        }
        Ok((!seeking).then_some(result))
    }
}
