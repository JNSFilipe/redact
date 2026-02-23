use std::fs;
use std::path::{Path, PathBuf};

#[cfg(not(unix))]
use std::collections::hash_map::DefaultHasher;
#[cfg(not(unix))]
use std::hash::{Hash, Hasher};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum EntryKind {
    File,
    Directory,
    Symlink,
    Other,
}

#[derive(Debug, Clone)]
pub struct EntrySnapshot {
    pub id: String,
    pub abs_path: PathBuf,
    pub rel_display: String,
    pub kind: EntryKind,
}

pub fn collect_snapshot(dir: &Path, show_hidden: bool) -> Result<Vec<EntrySnapshot>> {
    let mut entries = Vec::new();
    let read_dir = fs::read_dir(dir)
        .with_context(|| format!("failed to read directory {}", dir.display()))?;

    for item in read_dir {
        let item = item.with_context(|| format!("failed to iterate directory {}", dir.display()))?;
        let file_name = item.file_name();
        let file_name = file_name.to_string_lossy().to_string();

        if !show_hidden && file_name.starts_with('.') {
            continue;
        }

        let abs_path = item.path();
        let metadata = fs::symlink_metadata(&abs_path)
            .with_context(|| format!("failed to stat {}", abs_path.display()))?;
        let kind = kind_from_metadata(&metadata);

        let rel_display = if kind == EntryKind::Directory {
            format!("{file_name}/")
        } else {
            file_name
        };

        let id = stable_id(&abs_path, &metadata);

        entries.push(EntrySnapshot {
            id,
            abs_path,
            rel_display,
            kind,
        });
    }

    entries.sort_by(|a, b| {
        let a_dir = a.kind == EntryKind::Directory;
        let b_dir = b.kind == EntryKind::Directory;
        b_dir
            .cmp(&a_dir)
            .then_with(|| a.rel_display.cmp(&b.rel_display))
    });
    Ok(entries)
}

fn kind_from_metadata(metadata: &fs::Metadata) -> EntryKind {
    let file_type = metadata.file_type();
    if file_type.is_dir() {
        EntryKind::Directory
    } else if file_type.is_symlink() {
        EntryKind::Symlink
    } else if file_type.is_file() {
        EntryKind::File
    } else {
        EntryKind::Other
    }
}

#[cfg(unix)]
fn stable_id(_path: &Path, metadata: &fs::Metadata) -> String {
    use std::os::unix::fs::MetadataExt;

    format!("{:032x}", ((metadata.dev() as u128) << 64) | (metadata.ino() as u128))
}

#[cfg(not(unix))]
fn stable_id(path: &Path, metadata: &fs::Metadata) -> String {
    let mut hasher = DefaultHasher::new();
    path.hash(&mut hasher);
    metadata.len().hash(&mut hasher);
    if let Ok(modified) = metadata.modified() {
        if let Ok(duration) = modified.duration_since(std::time::UNIX_EPOCH) {
            duration.as_secs().hash(&mut hasher);
            duration.subsec_nanos().hash(&mut hasher);
        }
    }
    format!("{:016x}", hasher.finish())
}

pub fn normalize_rel_for_fs(raw: &str) -> String {
    if raw.ends_with('/') && raw.len() > 1 {
        raw.trim_end_matches('/').to_string()
    } else {
        raw.to_string()
    }
}

pub fn basename_for_match(raw: &str) -> String {
    let without_trailing = raw.trim_end_matches('/');
    let base = Path::new(without_trailing)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| without_trailing.to_string());
    base
}

pub fn is_kind_hint_directory(raw: &str) -> bool {
    raw.ends_with('/')
}

pub fn validate_relative_display(raw: &str) -> Result<()> {
    let trimmed = raw.trim();
    anyhow::ensure!(!trimmed.is_empty(), "path cannot be empty");

    let path = Path::new(trimmed.trim_end_matches('/'));
    anyhow::ensure!(!path.is_absolute(), "absolute paths are not allowed");

    for component in path.components() {
        use std::path::Component;
        match component {
            Component::Normal(_) => {}
            _ => {
                anyhow::bail!(
                    "path contains unsupported component (only normal relative paths are allowed): {}",
                    trimmed
                );
            }
        }
    }

    Ok(())
}
