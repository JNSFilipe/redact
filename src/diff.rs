use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::buffer::{EditedLine, OpPrefix};
use crate::clipboard::{BatchItem, BatchItemAction, ClipboardManifest};
use crate::snapshot::{EntryKind, EntrySnapshot, is_kind_hint_directory, normalize_rel_for_fs, validate_relative_display};

#[derive(Debug, Clone)]
pub enum PlannedOp {
    Rename {
        id: String,
        from: PathBuf,
        to: PathBuf,
    },
    StageCutToClipboard {
        id: String,
        from: PathBuf,
        to_stash: PathBuf,
    },
    PasteFromClipboard {
        item_id: String,
        from_stash: PathBuf,
        to: PathBuf,
        kind: EntryKind,
    },
    CreateFile {
        path: PathBuf,
    },
    CreateDir {
        path: PathBuf,
    },
    Noop {
        reason: String,
    },
}

#[derive(Debug, Clone)]
pub struct Plan {
    pub ops: Vec<PlannedOp>,
    pub batch_items: Vec<BatchItem>,
    pub warnings: Vec<String>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone)]
struct PasteCandidate {
    item_id: String,
    name: String,
    kind: EntryKind,
}

pub fn build_plan(
    cwd: &Path,
    snapshot: &[EntrySnapshot],
    edited_lines: &[EditedLine],
    existing_manifest: Option<&ClipboardManifest>,
    stash_payload_dir: &Path,
) -> Plan {
    let mut ops = Vec::new();
    let mut warnings = Vec::new();
    let mut errors = Vec::new();

    let by_id: HashMap<&str, &EntrySnapshot> =
        snapshot.iter().map(|entry| (entry.id.as_str(), entry)).collect();
    let original_index_by_id: HashMap<&str, usize> = snapshot
        .iter()
        .enumerate()
        .map(|(idx, entry)| (entry.id.as_str(), idx))
        .collect();

    let mut seen_existing_ids: HashSet<String> = HashSet::new();
    let mut batch_requests: Vec<(String, BatchItemAction)> = Vec::new();

    let mut existing_line_by_id: HashMap<String, &EditedLine> = HashMap::new();
    let mut added_lines: Vec<&EditedLine> = Vec::new();

    for line in edited_lines {
        if let Some(id) = &line.id_opt {
            if !by_id.contains_key(id.as_str()) {
                errors.push(format!(
                    "line {}: unknown id `{}` (entry may have been stale)",
                    line.line_no, id
                ));
                continue;
            }

            if !seen_existing_ids.insert(id.clone()) {
                errors.push(format!("line {}: duplicate id `{}`", line.line_no, id));
                continue;
            }

            match line.op_prefix {
                OpPrefix::Copy => batch_requests.push((id.clone(), BatchItemAction::Copy)),
                OpPrefix::Delete => batch_requests.push((id.clone(), BatchItemAction::Cut)),
                OpPrefix::Paste => errors.push(format!(
                    "line {}: `p` prefix is only valid on new lines",
                    line.line_no
                )),
                OpPrefix::None => {}
            }

            existing_line_by_id.insert(id.clone(), line);
        } else {
            added_lines.push(line);
        }
    }

    for entry in snapshot {
        if !seen_existing_ids.contains(&entry.id) {
            errors.push(format!(
                "entry `{}` was removed from the buffer; use `d ` prefix to move/delete it",
                entry.rel_display
            ));
        }
    }

    let mut existing_lines_in_order: Vec<&EditedLine> = existing_line_by_id.values().copied().collect();
    existing_lines_in_order.sort_by_key(|line| line.line_no);
    let mut actual_index_by_id: HashMap<&str, usize> = HashMap::new();
    for (idx, line) in existing_lines_in_order.iter().enumerate() {
        if let Some(id) = &line.id_opt {
            actual_index_by_id.insert(id.as_str(), idx);
        }
    }

    for (id, line) in &existing_line_by_id {
        let Some(original) = by_id.get(id.as_str()) else {
            continue;
        };

        if line.op_prefix == OpPrefix::Delete {
            if line.rel_display != original.rel_display {
                errors.push(format!(
                    "line {}: `d ` entries cannot be renamed",
                    line.line_no
                ));
            }
            continue;
        }

        if let Err(e) = validate_relative_display(&line.rel_display) {
            errors.push(format!("line {}: {}", line.line_no, e));
            continue;
        }

        if line.op_prefix == OpPrefix::Copy && line.rel_display != original.rel_display {
            errors.push(format!(
                "line {}: copy-marked entry cannot be renamed in the same save",
                line.line_no
            ));
            continue;
        }

        let line_is_dir = is_kind_hint_directory(&line.rel_display);
        if original.kind == EntryKind::Directory && !line_is_dir {
            errors.push(format!(
                "line {}: directory entries must keep trailing '/'",
                line.line_no
            ));
            continue;
        }

        if original.kind != EntryKind::Directory && line_is_dir {
            errors.push(format!(
                "line {}: non-directory entries cannot end with '/'",
                line.line_no
            ));
            continue;
        }

        let normalized = normalize_rel_for_fs(&line.rel_display);
        let destination = cwd.join(&normalized);

        if destination != original.abs_path {
            let expected_index = original_index_by_id.get(id.as_str()).copied().unwrap_or(usize::MAX);
            let actual_index = actual_index_by_id.get(id.as_str()).copied().unwrap_or(usize::MAX);
            if actual_index != expected_index {
                errors.push(format!(
                    "line {}: rename for `{}` must stay on its original entry line position",
                    line.line_no, original.rel_display
                ));
                continue;
            }

            ops.push(PlannedOp::Rename {
                id: id.clone(),
                from: original.abs_path.clone(),
                to: destination,
            });
        }
    }

    let mut batch_items = Vec::new();
    for (id, action) in &batch_requests {
        let Some(entry) = by_id.get(id.as_str()) else {
            continue;
        };

        batch_items.push(BatchItem {
            item_id: id.clone(),
            source_path: entry.abs_path.clone(),
            name: normalize_rel_for_fs(&entry.rel_display),
            kind: entry.kind.clone(),
            action: *action,
        });

        if *action == BatchItemAction::Cut {
            let to_stash = stash_payload_dir.join(id);
            ops.push(PlannedOp::StageCutToClipboard {
                id: id.clone(),
                from: entry.abs_path.clone(),
                to_stash,
            });
        }
    }

    let mut paste_candidates = Vec::new();
    if !batch_items.is_empty() {
        for item in &batch_items {
            paste_candidates.push(PasteCandidate {
                item_id: item.item_id.clone(),
                name: item.name.clone(),
                kind: item.kind.clone(),
            });
        }
    } else if let Some(manifest) = existing_manifest {
        for item in &manifest.items {
            paste_candidates.push(PasteCandidate {
                item_id: item.item_id.clone(),
                name: item.name.clone(),
                kind: item.kind.clone(),
            });
        }
    }

    let mut paste_cursor = 0usize;
    for line in added_lines {
        match line.op_prefix {
            OpPrefix::Paste => {
                if paste_cursor >= paste_candidates.len() {
                    errors.push(format!(
                        "line {}: no clipboard item available for paste",
                        line.line_no
                    ));
                    continue;
                }

                let candidate = &paste_candidates[paste_cursor];
                paste_cursor += 1;

                let rel_target = if line.rel_display.trim().is_empty() {
                    candidate.name.clone()
                } else {
                    line.rel_display.clone()
                };

                if let Err(e) = validate_relative_display(&rel_target) {
                    errors.push(format!("line {}: {}", line.line_no, e));
                    continue;
                }

                let destination = cwd.join(normalize_rel_for_fs(&rel_target));
                let from_stash = stash_payload_dir.join(&candidate.item_id);
                ops.push(PlannedOp::PasteFromClipboard {
                    item_id: candidate.item_id.clone(),
                    from_stash,
                    to: destination,
                    kind: candidate.kind.clone(),
                });
            }
            OpPrefix::None => {
                if let Err(e) = validate_relative_display(&line.rel_display) {
                    errors.push(format!("line {}: {}", line.line_no, e));
                    continue;
                }

                let is_dir = is_kind_hint_directory(&line.rel_display);
                let destination = cwd.join(normalize_rel_for_fs(&line.rel_display));
                if is_dir {
                    ops.push(PlannedOp::CreateDir { path: destination });
                } else {
                    ops.push(PlannedOp::CreateFile { path: destination });
                }
            }
            OpPrefix::Copy | OpPrefix::Delete => {
                errors.push(format!(
                    "line {}: `c ` and `d ` prefixes are only valid on existing lines with `# id:`",
                    line.line_no
                ));
            }
        }
    }

    if batch_requests.iter().any(|(_, a)| *a == BatchItemAction::Copy) {
        let count = batch_requests
            .iter()
            .filter(|(_, a)| *a == BatchItemAction::Copy)
            .count();
        warnings.push(format!(
            "copy batch contains {} entr{}",
            count,
            if count == 1 { "y" } else { "ies" }
        ));
    }

    Plan {
        ops,
        batch_items,
        warnings,
        errors,
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{PlannedOp, build_plan};
    use crate::buffer::{EditedLine, OpPrefix};
    use crate::clipboard::{ClipboardItem, ClipboardManifest, ClipboardMode};
    use crate::snapshot::{EntryKind, EntrySnapshot};

    #[test]
    fn detects_rename_from_id() {
        let cwd = Path::new("/tmp/work");
        let snapshot = vec![EntrySnapshot {
            id: "id1".to_string(),
            abs_path: cwd.join("old.txt"),
            rel_display: "old.txt".to_string(),
            kind: EntryKind::File,
        }];
        let edited = vec![EditedLine {
            line_no: 9,
            op_prefix: OpPrefix::None,
            rel_display: "new.txt".to_string(),
            id_opt: Some("id1".to_string()),
        }];

        let plan = build_plan(cwd, &snapshot, &edited, None, Path::new("/tmp/redact/mv/payload"));
        assert!(plan.errors.is_empty());
        assert!(plan
            .ops
            .iter()
            .any(|op| matches!(op, PlannedOp::Rename { .. })));
    }

    #[test]
    fn classifies_new_dir_by_trailing_slash() {
        let cwd = Path::new("/tmp/work");
        let plan = build_plan(
            cwd,
            &[],
            &[EditedLine {
                line_no: 1,
                op_prefix: OpPrefix::None,
                rel_display: "newdir/".to_string(),
                id_opt: None,
            }],
            None,
            Path::new("/tmp/redact/mv/payload"),
        );
        assert!(plan.errors.is_empty());
        assert!(plan
            .ops
            .iter()
            .any(|op| matches!(op, PlannedOp::CreateDir { .. })));
    }

    #[test]
    fn missing_existing_line_requires_delete_prefix() {
        let cwd = Path::new("/tmp/work");
        let snapshot = vec![EntrySnapshot {
            id: "id1".to_string(),
            abs_path: cwd.join("old.txt"),
            rel_display: "old.txt".to_string(),
            kind: EntryKind::File,
        }];

        let plan = build_plan(cwd, &snapshot, &[], None, Path::new("/tmp/redact/mv/payload"));
        assert!(!plan.errors.is_empty());
    }

    #[test]
    fn paste_without_clipboard_is_error() {
        let cwd = Path::new("/tmp/work");
        let edited = vec![EditedLine {
            line_no: 1,
            op_prefix: OpPrefix::Paste,
            rel_display: String::new(),
            id_opt: None,
        }];

        let plan = build_plan(cwd, &[], &edited, None, Path::new("/tmp/redact/mv/payload"));
        assert!(!plan.errors.is_empty());
    }

    #[test]
    fn paste_consumes_candidates_in_order() {
        let cwd = Path::new("/tmp/work");
        let manifest = ClipboardManifest {
            batch_id: "b1".to_string(),
            mode: ClipboardMode::Copy,
            created_at: "0".to_string(),
            items: vec![
                ClipboardItem {
                    item_id: "a".to_string(),
                    name: "first.txt".to_string(),
                    kind: EntryKind::File,
                },
                ClipboardItem {
                    item_id: "b".to_string(),
                    name: "second.txt".to_string(),
                    kind: EntryKind::File,
                },
            ],
        };

        let edited = vec![
            EditedLine {
                line_no: 1,
                op_prefix: OpPrefix::Paste,
                rel_display: String::new(),
                id_opt: None,
            },
            EditedLine {
                line_no: 2,
                op_prefix: OpPrefix::Paste,
                rel_display: "renamed.txt".to_string(),
                id_opt: None,
            },
        ];

        let plan = build_plan(
            cwd,
            &[],
            &edited,
            Some(&manifest),
            Path::new("/tmp/redact/mv/payload"),
        );
        assert!(plan.errors.is_empty());
        assert!(plan
            .ops
            .iter()
            .any(|op| matches!(op, PlannedOp::PasteFromClipboard { to, .. } if to == &cwd.join("first.txt"))));
        assert!(plan
            .ops
            .iter()
            .any(|op| matches!(op, PlannedOp::PasteFromClipboard { to, .. } if to == &cwd.join("renamed.txt"))));
    }
}
