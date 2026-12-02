// v1 on-disk format note
//
// Canonical field order (little-endian where applicable):
//   version         u32 LE  = 1
//   vault_id        32 bytes, random (NaCl randombytes)
//   salt            16 bytes, random (NaCl randombytes), Argon2id salt
//   kdf_opslimit    u32 LE  = 3   (Argon2id opslimit; deliberately NOT the
//                               predefined OPSLIMIT_INTERACTIVE constant, which
//                               is 2 — see the build guide KDF profile)
//   kdf_memlimit    u32 LE  = 67108864 (64 MiB)
//   wrap_nonce      24 bytes, random (XChaCha20-Poly1305 nonce, NPUBBYTES)
//   wrapped_master_key  AEAD ciphertext: plaintext 32 bytes + ABYTES(16) = 48 bytes
//
// Key wrapping (create):
//   wrap_key = argon2id::pwhash(out_len=32, passphrase, salt, opslimit=3, memlimit=64MiB)
//   wrapped  = xchacha20poly1305 AEAD-encrypt(
//       master_key, aad = header_fields, nonce = wrap_nonce, key = wrap_key)
//     header_fields = version || vault_id || salt || kdf_opslimit || kdf_memlimit
//                    (4 + 32 + 16 + 4 + 4 = 60 bytes, LE)
//
// Key wrapping (unlock):
//   wrap_key = argon2id::pwhash(...) identical parameters
//   master_key = AEAD-decrypt(wrapped, aad = header_fields, nonce = wrap_nonce, key = wrap_key)
//     AuthenticationError -> "Incorrect passphrase or damaged vault."
//
// Subkeys (from master_key via crypto_kdf::derive_from_key):
//   metadata_key = derive_from_key(32, SUBKEY_ID_META=1,  context=b"metadata",  master_key)
//   stream_key   = derive_from_key(32, SUBKEY_ID_STREAM=2, context=b"stream01", master_key)
//
// Metadata (per file, AEAD xchacha20poly1305, random nonce, AAD-bound):
//   metadata_aad = vault_id || file_id || b"filemeta"   (32 + 16 + 8 = 56 bytes)
//   metadata_plaintext =
//       name_len: u32 LE || name: name_len bytes || byte_count: u64 LE
//   metadata_ciphertext = AEAD-encrypt(plaintext, aad=metadata_aad,
//                                       nonce=random_24, key=metadata_key)
//     ciphertext length = plaintext + 17
//
// File stream (per file, secretstream xchacha20poly1305):
//   stream_key = derived above (32 bytes) -> Key::from_slice
//   (header, push_state) = PushState::init_push(&stream_key);  header = 24 bytes
//   chunk aad = vault_id || file_id  (48 bytes), identical for every chunk of a file
//   for each 64 KiB block of source: push(block, Some(chunk_aad), TAG_MESSAGE)
//   finalize: push(empty, Some(chunk_aad), TAG_FINAL)   (empty file = exactly this)
//   store: files.stream_header = header; chunks.ciphertext = each push output
//     (push output length = block_len + 17)
//
// Read / export:
//   pull_state = PullState::init_pull(&header, &stream_key)
//   for each chunk in ordinal order:
//       (decrypted, tag) = pull_state.pull(&ciphertext, Some(chunk_aad))
//       tag must be MESSAGE(0)/PUSH(1) for data records, FINAL(3) for the last
//         and only the last; REKEY(2) is rejected as tampering
//   sum of decrypted data bytes (excluding the empty FINAL) must equal metadata.byte_count
//
// Bounds:
//   CHUNK_BLOCK_SIZE        = 64 KiB
//   MAX_CHUNK_CIPHERTEXT    = CHUNK_BLOCK_SIZE + 2048   (checked before allocation)
//   TEXT_PREVIEW_MAX_BYTES  = 1 MiB

pub use libsodium_rs as sodium;

use super::VaultError;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

pub const FORMAT_VERSION: u32 = 1;
pub const MASTER_KEY_LEN: usize = 32;
pub const VAULT_ID_LEN: usize = 32;
pub const SALT_LEN: usize = 16;
pub const WRAP_NONCE_LEN: usize = 24; // XChaCha20-Poly1305 NPUBBYTES
pub const AEAD_ABYTES: usize = 17;
pub const HEADERBYTES: usize = 24; // secretstream header
pub const SUBKEY_ID_META: u64 = 1;
pub const SUBKEY_ID_STREAM: u64 = 2;
pub const META_CONTEXT: &[u8; 8] = b"metadata";
pub const STREAM_CONTEXT: &[u8; 8] = b"stream01";
pub const META_AAD_PURPOSE: &[u8] = b"filemeta"; // 8 bytes
pub const KDF_OPSLIMIT_V1: u64 = 3;
pub const KDF_MEMLIMIT_V1: usize = 64 * 1024 * 1024; // 64 MiB
pub const CHUNK_BLOCK_SIZE: usize = 64 * 1024;
pub const MAX_CHUNK_CIPHERTEXT: usize = CHUNK_BLOCK_SIZE + 2048;
pub const TEXT_PREVIEW_MAX_BYTES: usize = 1024 * 1024;

// header_fields aad = version(4) || vault_id(32) || salt(16) || opslimit(4) || memlimit(4) = 60 bytes
const HEADER_AAD_LEN: usize = 4 + VAULT_ID_LEN + SALT_LEN + 4 + 4;

// ---------------------------------------------------------------------------
// Sodium initialisation
// ---------------------------------------------------------------------------

/// Call once before any libsodium-rs operation. Idempotent.
pub fn ensure_sodium() -> Result<(), VaultError> {
    sodium::ensure_init().map_err(|e| {
        if matches!(e, sodium::SodiumError::InitializationError) {
            VaultError::SodiumInitFailed
        } else {
            VaultError::DamagedVault(e.to_string())
        }
    })?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Secure memory (mlock / VirtualLock on the master-key-sized buffer)
// ---------------------------------------------------------------------------

#[cfg(unix)]
mod os_lock {
    use super::VaultError;
    pub fn lock(buf: &mut [u8]) -> Result<(), VaultError> {
        let ret = unsafe { libc::mlock(buf.as_ptr() as *const _, buf.len()) };
        if ret == 0 {
            Ok(())
        } else {
            Err(VaultError::MemoryLockFailed)
        }
    }
    pub fn unlock(buf: &mut [u8]) {
        unsafe { libc::munlock(buf.as_ptr() as *const _, buf.len()); }
    }
}

#[cfg(windows)]
mod os_lock {
    use super::VaultError;
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn VirtualLock(lpAddress: *mut c_void, dwSize: usize) -> i32;
        fn VirtualUnlock(lpAddress: *mut c_void, dwSize: usize) -> i32;
    }

    pub fn lock(buf: &mut [u8]) -> Result<(), VaultError> {
        let ret = unsafe { VirtualLock(buf.as_mut_ptr() as *mut _, buf.len()) };
        if ret != 0 {
            Ok(())
        } else {
            Err(VaultError::MemoryLockFailed)
        }
    }
    pub fn unlock(buf: &mut [u8]) {
        unsafe { VirtualUnlock(buf.as_mut_ptr() as *mut _, buf.len()); }
    }
}

/// A secret key buffer that is memory-locked where the OS allows it and
/// zeroised (and unlocked) on drop. The inner value is `[u8; 32]`.
pub struct SecretKey([u8; 32]);

impl SecretKey {
    pub fn new(bytes: [u8; 32]) -> Result<Self, VaultError> {
        let mut inner = bytes;
        os_lock::lock(&mut inner)?;
        Ok(Self(inner))
    }

    /// Best-effort constructor: locks when the OS allows it, never fails for
    /// the key material itself.
    pub fn new_best_effort(bytes: [u8; 32]) -> Self {
        let mut inner = bytes;
        let _ = os_lock::lock(&mut inner);
        Self(inner)
    }

    pub fn as_array(&self) -> &[u8; 32] {
        &self.0
    }

    pub fn as_mut_array(&mut self) -> &mut [u8; 32] {
        &mut self.0
    }

    /// Extract a plain copy. The caller owns the copy; the original remains
    /// locked and will be zeroised on drop.
    pub fn clone_bytes(&self) -> [u8; 32] {
        self.0
    }

    pub fn clear(&mut self) {
        self.0 = [0u8; 32];
        os_lock::unlock(&mut self.0);
    }
}

impl Drop for SecretKey {
    fn drop(&mut self) {
        self.0 = [0u8; 32];
        os_lock::unlock(&mut self.0);
    }
}

// ---------------------------------------------------------------------------
// Random generation
// ---------------------------------------------------------------------------

pub fn random_bytes(len: usize) -> Vec<u8> {
    sodium::random::bytes(len)
}

pub fn random_fill(buf: &mut [u8]) {
    sodium::random::fill_bytes(buf);
}

// ---------------------------------------------------------------------------
// Password -> wrapping key (Argon2id, fixed v1 profile)
// ---------------------------------------------------------------------------

/// Derive the 32-byte XChaCha20-Poly1305 wrapping key from the passphrase and
/// the vault salt using the v1 Argon2id profile (opslimit 3, memlimit 64 MiB).
pub fn derive_wrap_key(passphrase: &[u8], salt: &[u8]) -> Result<SecretKey, VaultError> {
    let out = sodium::crypto_pwhash::argon2id::pwhash(
        MASTER_KEY_LEN as usize,
        passphrase,
        salt,
        KDF_OPSLIMIT_V1,
        KDF_MEMLIMIT_V1,
    )
    .map_err(|e| VaultError::SodiumError(e))?;

    if out.len() != MASTER_KEY_LEN {
        return Err(VaultError::DamagedVault(
            "Argon2id key derivation returned an unexpected length.".into(),
        ));
    }

    let mut arr = [0u8; 32];
    arr.copy_from_slice(&out);
    Ok(SecretKey::new_best_effort(arr))
}

// ---------------------------------------------------------------------------
// Master-key wrapping / unwrapping (XChaCha20-Poly1305 AEAD)
// ---------------------------------------------------------------------------

pub(crate) fn header_aad(
    version: u32,
    vault_id: &[u8; 32],
    salt: &[u8; 16],
    kdf_opslimit: u32,
    kdf_memlimit: u32,
) -> [u8; HEADER_AAD_LEN] {
    let mut aad = [0u8; HEADER_AAD_LEN];
    let mut pos = 0;
    pos += crate::vault::crypto::write_u32_le(&mut aad, pos, version);
    pos += copy_bytes(&mut aad, pos, vault_id);
    pos += copy_bytes(&mut aad, pos, salt);
    pos += crate::vault::crypto::write_u32_le(&mut aad, pos, kdf_opslimit);
    pos += crate::vault::crypto::write_u32_le(&mut aad, pos, kdf_memlimit);
    aad
}

fn write_u32_le(buf: &mut [u8], pos: usize, v: u32) -> usize {
    buf[pos..pos + 4].copy_from_slice(&v.to_le_bytes());
    4
}

fn copy_bytes(dst: &mut [u8], pos: usize, src: &[u8]) -> usize {
    dst[pos..pos + src.len()].copy_from_slice(src);
    src.len()
}

pub fn wrap_master_key(
    master_key: &[u8; 32],
    wrap_key: &SecretKey,
    version: u32,
    vault_id: &[u8; 32],
    salt: &[u8; 16],
    kdf_opslimit: u32,
    kdf_memlimit: u32,
) -> Result<(Vec<u8>, [u8; WRAP_NONCE_LEN]), VaultError> {
    let aad = header_aad(version, vault_id, salt, kdf_opslimit, kdf_memlimit);

    let mut nonce = [0u8; WRAP_NONCE_LEN];
    sodium::random::fill_bytes(&mut nonce);
    let nonce_key = sodium::crypto_aead::xchacha20poly1305::Nonce::from_bytes(nonce);

    let key = sodium::crypto_aead::xchacha20poly1305::Key::from_bytes(wrap_key.as_array())
        .map_err(|e| VaultError::SodiumError(e))?;

    let ciphertext = sodium::crypto_aead::xchacha20poly1305::encrypt(
        master_key,
        Some(&aad),
        &nonce_key,
        &key,
    )
    .map_err(|e| VaultError::SodiumError(e))?;

    Ok((ciphertext, nonce))
}

pub fn unwrap_master_key(
    wrapped: &[u8],
    nonce: &[u8; WRAP_NONCE_LEN],
    wrap_key: &SecretKey,
    version: u32,
    vault_id: &[u8; 32],
    salt: &[u8; 16],
    kdf_opslimit: u32,
    kdf_memlimit: u32,
) -> Result<[u8; 32], VaultError> {
    let aad = header_aad(version, vault_id, salt, kdf_opslimit, kdf_memlimit);

    let nonce_key = sodium::crypto_aead::xchacha20poly1305::Nonce::from_bytes(*nonce);

    let key = sodium::crypto_aead::xchacha20poly1305::Key::from_bytes(wrap_key.as_array())
        .map_err(|e| VaultError::SodiumError(e))?;

    let plaintext = sodium::crypto_aead::xchacha20poly1305::decrypt(
        wrapped,
        Some(&aad),
        &nonce_key,
        &key,
    )
    .map_err(|e| match e {
        sodium::SodiumError::AuthenticationError => {
            VaultError::IncorrectPassphrase
        }
        sodium::SodiumError::DecryptionError(_) => {
            VaultError::IncorrectPassphrase
        }
        sodium::SodiumError::OperationError(_) => {
            // libsodium-rs's xchacha20poly1305 returns OperationError("decryption failed")
            // for any AEAD verification failure (wrong key OR tampered ciphertext). By the
            // time this function is called the header lengths have already been verified, so a
            // failure here is treated as an incorrect passphrase.
            VaultError::IncorrectPassphrase
        }
        _ => VaultError::DamagedVault(e.to_string()),
    })?;

    if plaintext.len() != MASTER_KEY_LEN {
        return Err(VaultError::DamagedVault(
            "Decrypted master key has an unexpected length.".into(),
        ));
    }

    let mut arr = [0u8; 32];
    arr.copy_from_slice(&plaintext);
    Ok(arr)
}

// ---------------------------------------------------------------------------
// Subkey derivation (crypto_kdf)
// ---------------------------------------------------------------------------

pub fn derive_metadata_key(master_key: &SecretKey) -> Result<SecretKey, VaultError> {
    let mk = sodium::crypto_kdf::Key::from_slice(master_key.as_array())
        .map_err(|e| VaultError::SodiumError(e))?;
    let out = sodium::crypto_kdf::derive_from_key(
        MASTER_KEY_LEN as usize,
        SUBKEY_ID_META,
        META_CONTEXT,
        &mk,
    )
    .map_err(|e| VaultError::SodiumError(e))?;
    if out.len() != MASTER_KEY_LEN {
        return Err(VaultError::DamagedVault(
            "Metadata subkey has an unexpected length.".into(),
        ));
    }
    let mut arr = [0u8; 32];
    arr.copy_from_slice(&out);
    Ok(SecretKey::new_best_effort(arr))
}

pub fn derive_stream_key(master_key: &SecretKey) -> Result<SecretKey, VaultError> {
    let mk = sodium::crypto_kdf::Key::from_slice(master_key.as_array())
        .map_err(|e| VaultError::SodiumError(e))?;
    let out = sodium::crypto_kdf::derive_from_key(
        MASTER_KEY_LEN as usize,
        SUBKEY_ID_STREAM,
        STREAM_CONTEXT,
        &mk,
    )
    .map_err(|e| VaultError::SodiumError(e))?;
    if out.len() != MASTER_KEY_LEN {
        return Err(VaultError::DamagedVault(
            "Stream subkey has an unexpected length.".into(),
        ));
    }
    let mut arr = [0u8; 32];
    arr.copy_from_slice(&out);
    Ok(SecretKey::new_best_effort(arr))
}

// ---------------------------------------------------------------------------
// Metadata AEAD
// ---------------------------------------------------------------------------

/// metadata_aad = vault_id || file_id || b"filemeta"
pub fn metadata_aad(vault_id: &[u8; 32], file_id: &[u8; 16]) -> Vec<u8> {
    let mut aad = Vec::with_capacity(VAULT_ID_LEN + 16 + META_AAD_PURPOSE.len());
    aad.extend_from_slice(vault_id);
    aad.extend_from_slice(file_id);
    aad.extend_from_slice(META_AAD_PURPOSE);
    aad
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Metadata {
    pub name: String,
    pub byte_count: u64,
}

/// Encrypt the file metadata (display name + actual byte count) with the
/// metadata key. Returns (ciphertext, nonce).
pub fn encrypt_metadata(
    meta_key: &SecretKey,
    vault_id: &[u8; 32],
    file_id: &[u8; 16],
    name: &str,
    byte_count: u64,
) -> Result<(Vec<u8>, [u8; WRAP_NONCE_LEN]), VaultError> {
    if name.len() > u32::MAX as usize {
        return Err(VaultError::NameTooLong(name.len()));
    }
    let mut plaintext = Vec::with_capacity(4 + name.len() + 8);
    plaintext.extend_from_slice(&(name.len() as u32).to_le_bytes());
    plaintext.extend_from_slice(name.as_bytes());
    plaintext.extend_from_slice(&byte_count.to_le_bytes());

    let mut nonce = [0u8; WRAP_NONCE_LEN];
    sodium::random::fill_bytes(&mut nonce);
    let nonce_key = sodium::crypto_aead::xchacha20poly1305::Nonce::from_bytes(nonce);

    let key = sodium::crypto_aead::xchacha20poly1305::Key::from_bytes(meta_key.as_array())
        .map_err(|e| VaultError::SodiumError(e))?;

    let aad = metadata_aad(vault_id, file_id);

    let ciphertext = sodium::crypto_aead::xchacha20poly1305::encrypt(
        &plaintext,
        Some(&aad),
        &nonce_key,
        &key,
    )
    .map_err(|e| VaultError::SodiumError(e))?;

    Ok((ciphertext, nonce))
}

/// Decrypt file metadata. Returns (display_name, byte_count).
pub fn decrypt_metadata(
    meta_key: &SecretKey,
    vault_id: &[u8; 32],
    file_id: &[u8; 16],
    nonce: &[u8; WRAP_NONCE_LEN],
    ciphertext: &[u8],
) -> Result<Metadata, VaultError> {
    let nonce_key = sodium::crypto_aead::xchacha20poly1305::Nonce::from_bytes(*nonce);

    let key = sodium::crypto_aead::xchacha20poly1305::Key::from_bytes(meta_key.as_array())
        .map_err(|e| VaultError::SodiumError(e))?;

    let aad = metadata_aad(vault_id, file_id);

    let plaintext = sodium::crypto_aead::xchacha20poly1305::decrypt(
        ciphertext,
        Some(&aad),
        &nonce_key,
        &key,
    )
    .map_err(|e| match e {
        sodium::SodiumError::AuthenticationError => VaultError::FileCorrupt,
        _ => VaultError::DamagedVault(e.to_string()),
    })?;

    if plaintext.len() < 4 + 8 {
        return Err(VaultError::DamagedVault(
            "Metadata record is too short.".into(),
        ));
    }
    let name_len = u32::from_le_bytes(plaintext[0..4].try_into().unwrap()) as usize;
    if plaintext.len() != 4 + name_len + 8 {
        return Err(VaultError::DamagedVault(
            "Metadata record length does not match its declared name length.".into(),
        ));
    }
    let name_bytes = &plaintext[4..4 + name_len];
    let name = String::from_utf8(name_bytes.to_vec())
        .map_err(|_| VaultError::DamagedVault("File name is not valid UTF-8.".into()))?;
    let byte_count = u64::from_le_bytes(plaintext[4 + name_len..].try_into().unwrap());

    Ok(Metadata { name, byte_count })
}

// ---------------------------------------------------------------------------
// Secretstream file encryption / decryption
// ---------------------------------------------------------------------------

pub type StreamHeader = [u8; HEADERBYTES];
pub type ChunkAad = Vec<u8>; // vault_id || file_id

pub fn stream_aad(vault_id: &[u8; 32], file_id: &[u8; 16]) -> Vec<u8> {
    let mut aad = Vec::with_capacity(VAULT_ID_LEN + 16);
    aad.extend_from_slice(vault_id);
    aad.extend_from_slice(file_id);
    aad
}

/// Initialise a secretstream for a new file. Returns (header, push_state).
pub fn init_stream_push(
    stream_key: &SecretKey,
) -> Result<(StreamHeader, sodium::crypto_secretstream::xchacha20poly1305::PushState), VaultError>
{
    let key =
        sodium::crypto_secretstream::xchacha20poly1305::Key::from_bytes(stream_key.as_array())
            .map_err(|e| VaultError::SodiumError(e))?;
    let (push_state, header) =
        sodium::crypto_secretstream::xchacha20poly1305::PushState::init_push(&key)
            .map_err(|e| VaultError::SodiumError(e))?;
    Ok((header, push_state))
}

/// Encrypt one chunk (a single 64 KiB block, or the empty FINAL). Returns the
/// ciphertext to store in the chunks table.
pub fn push_chunk(
    push_state: &mut sodium::crypto_secretstream::xchacha20poly1305::PushState,
    message: &[u8],
    aad: &[u8],
    tag: u8,
) -> Result<Vec<u8>, VaultError> {
    let ciphertext = push_state
        .push(message, Some(aad), tag)
        .map_err(|e| VaultError::SodiumError(e))?;
    Ok(ciphertext)
}

/// Finalize the stream with an empty FINAL record. Returns the FINAL ciphertext.
pub fn finalize_stream(
    push_state: &mut sodium::crypto_secretstream::xchacha20poly1305::PushState,
    aad: &[u8],
) -> Result<Vec<u8>, VaultError> {
    let ciphertext = push_chunk(push_state, b"", aad, TAG_FINAL)
        .map_err(|e| match e {
            VaultError::SodiumError(_) => VaultError::SodiumError(sodium::SodiumError::AuthenticationError),
            other => other,
        })?;
    Ok(ciphertext)
}

/// Initialise a secretstream pull for an existing file.
pub fn init_stream_pull(
    header: &StreamHeader,
    stream_key: &SecretKey,
) -> Result<
    sodium::crypto_secretstream::xchacha20poly1305::PullState,
    VaultError,
> {
    let key =
        sodium::crypto_secretstream::xchacha20poly1305::Key::from_bytes(stream_key.as_array())
            .map_err(|e| VaultError::SodiumError(e))?;
    let pull_state = sodium::crypto_secretstream::xchacha20poly1305::PullState::init_pull(header, &key)
        .map_err(|e| VaultError::SodiumError(e))?;
    Ok(pull_state)
}

/// Decrypt one chunk. Returns (decrypted_bytes, tag).
pub fn pull_chunk(
    pull_state: &mut sodium::crypto_secretstream::xchacha20poly1305::PullState,
    ciphertext: &[u8],
    aad: &[u8],
) -> Result<(Vec<u8>, u8), VaultError> {
    let (decrypted, tag) = pull_state
        .pull(ciphertext, Some(aad))
        .map_err(|e| match e {
            sodium::SodiumError::AuthenticationError => VaultError::FileCorrupt,
            _ => VaultError::DamagedVault(e.to_string()),
        })?;
    Ok((decrypted, tag))
}

/// Validate a pulled tag for a data record (not the terminator).
pub fn validate_data_tag(tag: u8) -> Result<(), VaultError> {
    match tag {
        TAG_MESSAGE | TAG_PUSH => Ok(()),
        TAG_REKEY => Err(VaultError::FileCorrupt),
        TAG_FINAL => Err(VaultError::FileCorrupt),
        _ => Err(VaultError::DamagedVault(format!(
            "Unknown secretstream tag: {tag}"
        ))),
    }
}

pub use sodium::crypto_secretstream::xchacha20poly1305::{
    TAG_MESSAGE, TAG_PUSH, TAG_REKEY, TAG_FINAL,
};
