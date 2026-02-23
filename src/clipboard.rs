use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::snapshot::EntryKind;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ClipboardMode {
    Copy,
    Cut,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipboardItem {
    pub item_id: String,
    pub name: String,
    pub kind: EntryKind,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipboardManifest {
    pub batch_id: String,
    pub mode: ClipboardMode,
    pub created_at: String,
    pub items: Vec<ClipboardItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchItemAction {
    Copy,
    Cut,
}

#[derive(Debug, Clone)]
pub struct BatchItem {
    pub item_id: String,
    pub source_path: PathBuf,
    pub name: String,
    pub kind: EntryKind,
    pub action: BatchItemAction,
}

#[derive(Debug, Clone)]
pub struct ClipboardManager {
    root: PathBuf,
}

impl ClipboardManager {
    pub fn global() -> Self {
        Self {
            root: std::env::temp_dir().join("redact").join("mv"),
        }
    }

    pub fn at_root(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn payload_dir(&self) -> PathBuf {
        self.root.join("payload")
    }

    pub fn item_payload_path(&self, item_id: &str) -> PathBuf {
        self.payload_dir().join(item_id)
    }

    pub fn manifest_path(&self) -> PathBuf {
        self.root.join("manifest.json")
    }

    pub fn load_manifest(&self) -> Result<Option<ClipboardManifest>> {
        let manifest_path = self.manifest_path();
        if !manifest_path.exists() {
            return Ok(None);
        }

        let raw = fs::read_to_string(&manifest_path)
            .with_context(|| format!("failed to read manifest {}", manifest_path.display()))?;
        let manifest: ClipboardManifest = serde_json::from_str(&raw)
            .with_context(|| format!("failed to parse manifest {}", manifest_path.display()))?;
        Ok(Some(manifest))
    }

    pub fn clear(&self) -> Result<()> {
        if self.root.exists() {
            fs::remove_dir_all(&self.root)
                .with_context(|| format!("failed to clear stash {}", self.root.display()))?;
        }
        Ok(())
    }

    pub fn prepare_batch(&self, items: &[BatchItem]) -> Result<Option<ClipboardManifest>> {
        if items.is_empty() {
            return Ok(None);
        }

        self.clear()?;
        fs::create_dir_all(self.payload_dir())
            .with_context(|| format!("failed to create payload dir {}", self.payload_dir().display()))?;

        let mut has_cut = false;
        let mut manifest_items = Vec::with_capacity(items.len());

        for item in items {
            let to_path = self.item_payload_path(&item.item_id);
            match item.action {
                BatchItemAction::Copy => copy_path(&item.source_path, &to_path, &item.kind)
                    .with_context(|| {
                        format!(
                            "failed to copy {} into stash",
                            item.source_path.display()
                        )
                    })?,
                BatchItemAction::Cut => {
                    has_cut = true;
                    move_path(&item.source_path, &to_path, &item.kind).with_context(|| {
                        format!("failed to move {} into stash", item.source_path.display())
                    })?
                }
            }

            manifest_items.push(ClipboardItem {
                item_id: item.item_id.clone(),
                name: item.name.clone(),
                kind: item.kind.clone(),
            });
        }

        let created_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs().to_string())
            .unwrap_or_else(|_| "0".to_string());

        let manifest = ClipboardManifest {
            batch_id: format!(
                "batch-{}",
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            ),
            mode: if has_cut {
                ClipboardMode::Cut
            } else {
                ClipboardMode::Copy
            },
            created_at,
            items: manifest_items,
        };

        let manifest_path = self.manifest_path();
        fs::create_dir_all(self.root())
            .with_context(|| format!("failed to create stash root {}", self.root.display()))?;
        fs::write(&manifest_path, serde_json::to_string_pretty(&manifest)?)
            .with_context(|| format!("failed to write manifest {}", manifest_path.display()))?;

        Ok(Some(manifest))
    }

    pub fn show_human(&self) -> Result<String> {
        let Some(manifest) = self.load_manifest()? else {
            return Ok("stash is empty".to_string());
        };

        let mut out = String::new();
        out.push_str(&format!(
            "batch: {}\nmode: {:?}\ncreated_at: {}\nitems:\n",
            manifest.batch_id, manifest.mode, manifest.created_at
        ));
        for item in manifest.items {
            out.push_str(&format!("- {} ({:?}) id={}\n", item.name, item.kind, item.item_id));
        }
        Ok(out)
    }
}

pub fn copy_path(src: &Path, dst: &Path, kind: &EntryKind) -> Result<()> {
    ensure_absent(dst)?;
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create destination parent {}", parent.display()))?;
    }

    match kind {
        EntryKind::Directory => copy_dir_recursive(src, dst),
        EntryKind::Symlink => copy_symlink(src, dst),
        _ => {
            fs::copy(src, dst).with_context(|| {
                format!(
                    "failed to copy file from {} to {}",
                    src.display(),
                    dst.display()
                )
            })?;
            Ok(())
        }
    }
}

pub fn move_path(src: &Path, dst: &Path, kind: &EntryKind) -> Result<()> {
    ensure_absent(dst)?;
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create destination parent {}", parent.display()))?;
    }

    match fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(_) => {
            copy_path(src, dst, kind)?;
            remove_path(src, kind)
        }
    }
}

pub fn remove_path(path: &Path, kind: &EntryKind) -> Result<()> {
    match kind {
        EntryKind::Directory => {
            fs::remove_dir_all(path)
                .with_context(|| format!("failed to remove directory {}", path.display()))?
        }
        _ => fs::remove_file(path)
            .with_context(|| format!("failed to remove file {}", path.display()))?,
    }
    Ok(())
}

fn ensure_absent(path: &Path) -> Result<()> {
    if path.exists() {
        return Err(anyhow!("destination already exists: {}", path.display()));
    }
    Ok(())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)
        .with_context(|| format!("failed to create directory {}", dst.display()))?;

    for entry in WalkDir::new(src).follow_links(false).min_depth(1) {
        let entry = entry.with_context(|| format!("failed to walk {}", src.display()))?;
        let path = entry.path();
        let rel = path
            .strip_prefix(src)
            .with_context(|| format!("failed to strip prefix {}", src.display()))?;
        let target = dst.join(rel);
        let metadata = fs::symlink_metadata(path)
            .with_context(|| format!("failed to stat {}", path.display()))?;

        if metadata.file_type().is_dir() {
            fs::create_dir_all(&target)
                .with_context(|| format!("failed to create directory {}", target.display()))?;
        } else if metadata.file_type().is_symlink() {
            copy_symlink(path, &target)?;
        } else {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).with_context(|| {
                    format!("failed to create destination parent {}", parent.display())
                })?;
            }
            fs::copy(path, &target).with_context(|| {
                format!(
                    "failed to copy file from {} to {}",
                    path.display(),
                    target.display()
                )
            })?;
        }
    }

    Ok(())
}

fn copy_symlink(src: &Path, dst: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed to create destination parent {}", parent.display()))?;
        }
        let target = fs::read_link(src)
            .with_context(|| format!("failed to read symlink {}", src.display()))?;
        symlink(target, dst)
            .with_context(|| format!("failed to create symlink {}", dst.display()))?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = (src, dst);
        Err(anyhow!("symlink copy is only supported on unix in v1"))
    }
}
