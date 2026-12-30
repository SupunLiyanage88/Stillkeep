use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use super::{Vault, VaultError, organization};

#[derive(Debug, Default, serde::Serialize)]
pub struct ImportSummary {
    pub files: usize,
    pub folders: usize,
    pub skipped: usize,
}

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
                }
            } else {
                self.insert_file(&source, name, parent.as_deref())?;
                summary.files += 1;
            }
        }
        tx.commit()?;
        Ok(summary)
    }
}
