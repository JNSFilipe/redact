use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::clipboard::{ClipboardManager, copy_path};
use crate::diff::{Plan, PlannedOp};

#[derive(Debug, Clone)]
pub struct ApplyReport {
    pub applied_ops: Vec<String>,
    pub warnings: Vec<String>,
    pub errors: Vec<String>,
}

pub fn apply_plan(plan: Plan, clipboard: &ClipboardManager) -> Result<ApplyReport> {
    let mut report = ApplyReport {
        applied_ops: Vec::new(),
        warnings: plan.warnings.clone(),
        errors: plan.errors.clone(),
    };

    if !report.errors.is_empty() {
        return Ok(report);
    }

    for op in &plan.ops {
        if let PlannedOp::Rename { id, from, to } = op {
            if let Err(e) = apply_rename(from, to) {
                report
                    .errors
                    .push(format!("rename `{id}` failed: {}", e));
            } else {
                report
                    .applied_ops
                    .push(format!("renamed {} -> {}", from.display(), to.display()));
            }
        }
    }

    if !plan.batch_items.is_empty() {
        match clipboard.prepare_batch(&plan.batch_items) {
            Ok(Some(manifest)) => {
                report.applied_ops.push(format!(
                    "updated clipboard batch {} with {} item(s)",
                    manifest.batch_id,
                    manifest.items.len()
                ));
            }
            Ok(None) => {}
            Err(e) => report
                .errors
                .push(format!("failed to prepare clipboard batch: {}", e)),
        }
    }

    for op in &plan.ops {
        match op {
            PlannedOp::Rename { .. } => {}
            PlannedOp::StageCutToClipboard { id, from, to_stash } => {
                report.applied_ops.push(format!(
                    "moved `{}` {} -> {}",
                    id,
                    from.display(),
                    to_stash.display()
                ));
            }
            PlannedOp::PasteFromClipboard {
                item_id,
                from_stash,
                to,
                kind,
            } => match apply_paste(from_stash, to, kind) {
                Ok(final_to) => report
                    .applied_ops
                    .push(format!("pasted `{}` to {}", item_id, final_to.display())),
                Err(e) => report.errors.push(format!(
                    "paste `{}` from {} to {} failed: {}",
                    item_id,
                    from_stash.display(),
                    to.display(),
                    e
                )),
            },
            PlannedOp::CreateFile { path } => {
                if let Err(e) = create_file(path) {
                    report
                        .errors
                        .push(format!("create file {} failed: {}", path.display(), e));
                } else {
                    report
                        .applied_ops
                        .push(format!("created file {}", path.display()));
                }
            }
            PlannedOp::CreateDir { path } => {
                if let Err(e) = create_dir(path) {
                    report
                        .errors
                        .push(format!("create directory {} failed: {}", path.display(), e));
                } else {
                    report
                        .applied_ops
                        .push(format!("created directory {}", path.display()));
                }
            }
            PlannedOp::Noop { reason } => {
                report.warnings.push(format!("noop: {reason}"));
            }
        }
    }

    Ok(report)
}

fn apply_rename(from: &Path, to: &Path) -> Result<()> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create destination parent {}", parent.display()))?;
    }

    fs::rename(from, to).with_context(|| {
        format!(
            "failed to rename {} to {}",
            from.display(),
            to.display()
        )
    })?;
    Ok(())
}

fn apply_paste(from_stash: &Path, desired_to: &Path, kind: &crate::snapshot::EntryKind) -> Result<PathBuf> {
    let final_to = resolve_paste_destination(desired_to);
    copy_path(from_stash, &final_to, kind)?;
    Ok(final_to)
}

fn resolve_paste_destination(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }

    let mut n = 1usize;
    loop {
        let candidate = with_copy_suffix(path, n);
        if !candidate.exists() {
            return candidate;
        }
        n += 1;
    }
}

fn with_copy_suffix(path: &Path, n: usize) -> PathBuf {
    let suffix = if n == 1 {
        "_cpy".to_string()
    } else {
        format!("_cpy{n}")
    };

    let file_name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "item".to_string());

    let virtual_path = Path::new(&file_name);
    let new_name = match (virtual_path.file_stem(), virtual_path.extension()) {
        (Some(stem), Some(ext)) => format!(
            "{}{}.{}",
            stem.to_string_lossy(),
            suffix,
            ext.to_string_lossy()
        ),
        _ => format!("{}{}", file_name, suffix),
    };

    match path.parent() {
        Some(parent) => parent.join(new_name),
        None => PathBuf::from(new_name),
    }
}

fn create_file(path: &Path) -> Result<()> {
    if path.exists() {
        anyhow::bail!("destination already exists");
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create parent {}", parent.display()))?;
    }
    fs::File::create(path).with_context(|| format!("failed to create file {}", path.display()))?;
    Ok(())
}

fn create_dir(path: &Path) -> Result<()> {
    if path.exists() {
        anyhow::bail!("destination already exists");
    }
    fs::create_dir_all(path)
        .with_context(|| format!("failed to create directory {}", path.display()))?;
    Ok(())
}
