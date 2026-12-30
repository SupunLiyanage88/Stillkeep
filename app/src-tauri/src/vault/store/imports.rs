use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::{Vault, VaultError, organization};

#[derive(Debug, Default, serde::Serialize)]
pub struct ImportSummary {
    pub files: usize,
    pub folders: usize,
    pub skipped: usize,
}

#[derive(Debug, serde::Serialize)]
#[serde(tag = "phase", rename_all = "lowercase")]
pub enum ImportProgress {
    Scanning { found: usize },
    File {
        index: usize,
        total: usize,
        name: String,
        next: Option<String>,
        bytes: u64,
        size: u64,
        completed_bytes: u64,
        total_bytes: u64,
    },
    Saving,
}

struct PendingFile {
    source: PathBuf,
    name: String,
    parent: Option<Vec<u8>>,
    size: u64,
}

const UPDATE_INTERVAL: Duration = Duration::from_millis(100);

fn is_link(path: &Path, metadata: &fs::Metadata) -> bool {
    // Windows junctions can be directory reparse points without being symlinks.
    // Do not reject ordinary cloud-backed files just because they have this flag.
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 && fs::read_link(path).is_ok() {
            return true;
        }
    }
    #[cfg(not(windows))]
    let _ = path;
    metadata.is_symlink()
}

fn unique_name(names: &mut HashSet<String>, name: &str) -> String {
    let mut candidate = name.to_owned();
    let mut index = 2;
    while !names.insert(candidate.to_lowercase()) {
        let suffix = format!(" ({index})");
        let mut stem = name.to_owned();
        while stem.len() + suffix.len() > 255 {
            stem.pop();
        }
        candidate = stem + &suffix;
        index += 1;
    }
    candidate
}

impl Vault {
    /// Import a native selection as one atomic batch. The explicit stack keeps
    /// deeply nested directories off the call stack and closes each reader early.
    pub fn import_paths(
        &mut self,
        paths: Vec<PathBuf>,
        destination: Option<&[u8]>,
    ) -> Result<ImportSummary, VaultError> {
        self.import_with_progress(paths, destination, |_| Ok(()))
    }

    pub fn import_with_progress(
        &mut self,
        paths: Vec<PathBuf>,
        destination: Option<&[u8]>,
        mut report: impl FnMut(ImportProgress) -> Result<(), VaultError>,
    ) -> Result<ImportSummary, VaultError> {
        report(ImportProgress::Scanning { found: 0 })?;
        let mut last_update = Instant::now();
        let mut queue = Vec::new();
        let mut total_bytes = 0u64;
        let vault_path = self.store.path.canonicalize()?;
        let private_dir = vault_path
            .parent()
            .ok_or_else(|| VaultError::IoError("Cannot locate the vault directory.".into()))?;
        let tx = self.store.conn.unchecked_transaction()?;
        if let Some(id) = destination {
            organization::require_folder(&tx, id)?;
        }
        let mut names = HashMap::<Option<Vec<u8>>, HashSet<String>>::new();
        for folder in self.list_folders()? {
            names
                .entry(folder.parent_id)
                .or_default()
                .insert(folder.name.to_lowercase());
        }
        let mut summary = ImportSummary::default();
        let mut stack: Vec<_> = paths
            .into_iter()
            .rev()
            .map(|path| (path, destination.map(<[u8]>::to_vec), None::<PathBuf>))
            .collect();

        while let Some((path, parent, source_parent)) = stack.pop() {
            if last_update.elapsed() >= UPDATE_INTERVAL {
                report(ImportProgress::Scanning { found: queue.len() })?;
                last_update = Instant::now();
            }
            let metadata = fs::symlink_metadata(&path)?;
            if is_link(&path, &metadata) || !(metadata.is_file() || metadata.is_dir()) {
                summary.skipped += 1;
                continue;
            }
            let source = path.canonicalize()?;
            if source.starts_with(private_dir) || private_dir.starts_with(&source) {
                return Err(VaultError::IoError(
                    "Choose files or folders outside the Stillkeep data directory.".into(),
                ));
            }
            if source_parent.is_some() && source.parent() != source_parent.as_deref() {
                summary.skipped += 1;
                continue;
            }
            let name = path.file_name().and_then(|n| n.to_str()).ok_or_else(|| {
                VaultError::InvalidData("Choose a named file or folder with a Unicode name.".into())
            })?;
            if metadata.is_dir() {
                let unique = unique_name(names.entry(parent.clone()).or_default(), name.trim());
                let id = self.insert_folder(parent.as_deref(), &unique)?;
                summary.folders += 1;
                for child in fs::read_dir(&source)? {
                    stack.push((child?.path(), Some(id.clone()), Some(source.clone())));
                    if last_update.elapsed() >= UPDATE_INTERVAL {
                        report(ImportProgress::Scanning { found: queue.len() })?;
                        last_update = Instant::now();
                    }
                }
            } else {
                total_bytes = total_bytes.saturating_add(metadata.len());
                queue.push(PendingFile { source, name: name.to_owned(), parent, size: metadata.len() });
            }
        }
        // Keep only metadata in the queue. Open and stream one file at a time.
        let mut completed_bytes = 0u64;
        for (index, file) in queue.iter().enumerate() {
            let mut update = |bytes| report(ImportProgress::File {
                index: index + 1,
                total: queue.len(),
                name: file.name.clone(),
                next: queue.get(index + 1).map(|next| next.name.clone()),
                bytes,
                size: file.size,
                completed_bytes,
                total_bytes,
            });
            update(0)?;
            // A queued path may have been replaced or redirected since scanning.
            let metadata = fs::symlink_metadata(&file.source)?;
            if !metadata.is_file() || is_link(&file.source, &metadata)
                || file.source.canonicalize()? != file.source || metadata.len() != file.size
            {
                return Err(VaultError::IoError("A source file changed during import.".into()));
            }
            last_update = Instant::now();
            let info = self.insert_file(&file.source, &file.name, file.parent.as_deref(), |bytes| {
                if last_update.elapsed() >= UPDATE_INTERVAL || bytes == file.size {
                    update(bytes)?;
                    last_update = Instant::now();
                }
                Ok(())
            })?;
            if info.stored_size != file.size {
                return Err(VaultError::IoError("A source file changed during import.".into()));
            }
            completed_bytes = completed_bytes.saturating_add(info.stored_size);
            summary.files += 1;
        }
        report(ImportProgress::Saving)?;
        tx.commit()?;
        Ok(summary)
    }
}
