use std::fs;

use anyhow::Result;
use tempfile::tempdir;

use redact::apply::apply_plan;
use redact::buffer::{EditedLine, OpPrefix};
use redact::clipboard::ClipboardManager;
use redact::diff::build_plan;
use redact::snapshot::collect_snapshot;

fn id_for(snapshot: &[redact::snapshot::EntrySnapshot], rel_display: &str) -> String {
    snapshot
        .iter()
        .find(|e| e.rel_display == rel_display)
        .expect("entry should exist")
        .id
        .clone()
}

#[test]
fn rename_file_in_same_directory() -> Result<()> {
    let tmp = tempdir()?;
    let root = tmp.path();
    let clipboard = ClipboardManager::at_root(root.join("stash"));

    fs::write(root.join("old.txt"), "hello")?;

    let snapshot = collect_snapshot(root, true)?;
    let old_id = id_for(&snapshot, "old.txt");

    let edited = vec![EditedLine {
        line_no: 9,
        op_prefix: OpPrefix::None,
        rel_display: "new.txt".to_string(),
        id_opt: Some(old_id),
    }];

    let plan = build_plan(root, &snapshot, &edited, None, &clipboard.payload_dir());
    let report = apply_plan(plan, &clipboard)?;
    assert!(report.errors.is_empty(), "{:?}", report.errors);

    assert!(root.join("new.txt").exists());
    assert!(!root.join("old.txt").exists());

    Ok(())
}

#[test]
fn d_prefix_moves_from_source_and_p_pastes_same_name() -> Result<()> {
    let tmp = tempdir()?;
    let root = tmp.path();
    let src = root.join("src");
    let dst = root.join("dst");
    fs::create_dir_all(&src)?;
    fs::create_dir_all(&dst)?;

    let clipboard = ClipboardManager::at_root(root.join("stash"));

    fs::write(src.join("dead.txt"), "x")?;

    let snapshot_src = collect_snapshot(&src, true)?;
    let id = id_for(&snapshot_src, "dead.txt");

    let edited_src = vec![EditedLine {
        line_no: 9,
        op_prefix: OpPrefix::Delete,
        rel_display: "dead.txt".to_string(),
        id_opt: Some(id),
    }];

    let plan_src = build_plan(&src, &snapshot_src, &edited_src, None, &clipboard.payload_dir());
    let report_src = apply_plan(plan_src, &clipboard)?;
    assert!(report_src.errors.is_empty(), "{:?}", report_src.errors);
    assert!(!src.join("dead.txt").exists());

    let snapshot_dst = collect_snapshot(&dst, true)?;
    let edited_dst = vec![EditedLine {
        line_no: 1,
        op_prefix: OpPrefix::Paste,
        rel_display: String::new(),
        id_opt: None,
    }];

    let manifest = clipboard.load_manifest()?;
    let plan_dst = build_plan(
        &dst,
        &snapshot_dst,
        &edited_dst,
        manifest.as_ref(),
        &clipboard.payload_dir(),
    );
    let report_dst = apply_plan(plan_dst, &clipboard)?;
    assert!(report_dst.errors.is_empty(), "{:?}", report_dst.errors);

    assert!(dst.join("dead.txt").exists());
    Ok(())
}

#[test]
fn p_prefix_with_name_pastes_and_renames() -> Result<()> {
    let tmp = tempdir()?;
    let root = tmp.path();
    let src = root.join("src");
    let dst = root.join("dst");
    fs::create_dir_all(&src)?;
    fs::create_dir_all(&dst)?;

    let clipboard = ClipboardManager::at_root(root.join("stash"));

    fs::write(src.join("note.txt"), "body")?;

    let snapshot_src = collect_snapshot(&src, true)?;
    let note_id = id_for(&snapshot_src, "note.txt");

    let edited_src = vec![EditedLine {
        line_no: 9,
        op_prefix: OpPrefix::Copy,
        rel_display: "note.txt".to_string(),
        id_opt: Some(note_id),
    }];

    let plan_src = build_plan(
        &src,
        &snapshot_src,
        &edited_src,
        None,
        &clipboard.payload_dir(),
    );
    let report_src = apply_plan(plan_src, &clipboard)?;
    assert!(report_src.errors.is_empty(), "{:?}", report_src.errors);

    let snapshot_dst = collect_snapshot(&dst, true)?;
    let edited_dst = vec![EditedLine {
        line_no: 1,
        op_prefix: OpPrefix::Paste,
        rel_display: "renamed.txt".to_string(),
        id_opt: None,
    }];
    let manifest = clipboard.load_manifest()?;
    let plan_dst = build_plan(
        &dst,
        &snapshot_dst,
        &edited_dst,
        manifest.as_ref(),
        &clipboard.payload_dir(),
    );
    let report_dst = apply_plan(plan_dst, &clipboard)?;
    assert!(report_dst.errors.is_empty(), "{:?}", report_dst.errors);

    assert!(src.join("note.txt").exists());
    assert!(dst.join("renamed.txt").exists());

    Ok(())
}

#[test]
fn paste_name_collision_adds_cpy_suffix_before_extension() -> Result<()> {
    let tmp = tempdir()?;
    let root = tmp.path();
    let src = root.join("src");
    let dst = root.join("dst");
    fs::create_dir_all(&src)?;
    fs::create_dir_all(&dst)?;

    let clipboard = ClipboardManager::at_root(root.join("stash"));

    fs::write(src.join("note.txt"), "from-src")?;
    fs::write(dst.join("note.txt"), "already-here")?;

    let snapshot_src = collect_snapshot(&src, true)?;
    let note_id = id_for(&snapshot_src, "note.txt");
    let copy_plan = build_plan(
        &src,
        &snapshot_src,
        &[EditedLine {
            line_no: 9,
            op_prefix: OpPrefix::Copy,
            rel_display: "note.txt".to_string(),
            id_opt: Some(note_id),
        }],
        None,
        &clipboard.payload_dir(),
    );
    let copy_report = apply_plan(copy_plan, &clipboard)?;
    assert!(copy_report.errors.is_empty(), "{:?}", copy_report.errors);

    let snapshot_dst = collect_snapshot(&dst, true)?;
    let dst_note_id = id_for(&snapshot_dst, "note.txt");
    let paste_plan = build_plan(
        &dst,
        &snapshot_dst,
        &[
            EditedLine {
                line_no: 9,
                op_prefix: OpPrefix::None,
                rel_display: "note.txt".to_string(),
                id_opt: Some(dst_note_id),
            },
            EditedLine {
                line_no: 10,
                op_prefix: OpPrefix::Paste,
                rel_display: String::new(),
                id_opt: None,
            },
        ],
        clipboard.load_manifest()?.as_ref(),
        &clipboard.payload_dir(),
    );
    let paste_report = apply_plan(paste_plan, &clipboard)?;
    assert!(paste_report.errors.is_empty(), "{:?}", paste_report.errors);

    assert!(dst.join("note.txt").exists());
    assert!(dst.join("note_cpy.txt").exists());

    Ok(())
}

#[test]
fn removing_line_without_delete_prefix_is_error() -> Result<()> {
    let tmp = tempdir()?;
    let root = tmp.path();
    let clipboard = ClipboardManager::at_root(root.join("stash"));

    fs::write(root.join("keep.txt"), "x")?;
    let snapshot = collect_snapshot(root, true)?;

    let plan = build_plan(root, &snapshot, &[], None, &clipboard.payload_dir());
    assert!(!plan.errors.is_empty());

    Ok(())
}

#[test]
fn create_file_and_directory_from_new_lines() -> Result<()> {
    let tmp = tempdir()?;
    let root = tmp.path();
    let clipboard = ClipboardManager::at_root(root.join("stash"));

    let snapshot = collect_snapshot(root, true)?;
    let edited = vec![
        EditedLine {
            line_no: 1,
            op_prefix: OpPrefix::None,
            rel_display: "hello.txt".to_string(),
            id_opt: None,
        },
        EditedLine {
            line_no: 2,
            op_prefix: OpPrefix::None,
            rel_display: "folder/".to_string(),
            id_opt: None,
        },
    ];

    let plan = build_plan(root, &snapshot, &edited, None, &clipboard.payload_dir());
    let report = apply_plan(plan, &clipboard)?;
    assert!(report.errors.is_empty(), "{:?}", report.errors);

    assert!(root.join("hello.txt").exists());
    assert!(root.join("folder").is_dir());

    Ok(())
}

#[test]
fn stash_replacement_keeps_only_latest_copy_batch() -> Result<()> {
    let tmp = tempdir()?;
    let root = tmp.path();
    let dir_a = root.join("a");
    let dir_b = root.join("b");
    fs::create_dir_all(&dir_a)?;
    fs::create_dir_all(&dir_b)?;

    let clipboard = ClipboardManager::at_root(root.join("stash"));

    fs::write(dir_a.join("a.txt"), "a")?;
    let snap_a = collect_snapshot(&dir_a, true)?;
    let id_a = id_for(&snap_a, "a.txt");
    let plan_a = build_plan(
        &dir_a,
        &snap_a,
        &[EditedLine {
            line_no: 9,
            op_prefix: OpPrefix::Copy,
            rel_display: "a.txt".to_string(),
            id_opt: Some(id_a),
        }],
        None,
        &clipboard.payload_dir(),
    );
    let report_a = apply_plan(plan_a, &clipboard)?;
    assert!(report_a.errors.is_empty(), "{:?}", report_a.errors);

    fs::write(dir_b.join("b.txt"), "b")?;
    let snap_b = collect_snapshot(&dir_b, true)?;
    let id_b = id_for(&snap_b, "b.txt");
    let manifest_before = clipboard.load_manifest()?;
    let plan_b = build_plan(
        &dir_b,
        &snap_b,
        &[EditedLine {
            line_no: 9,
            op_prefix: OpPrefix::Copy,
            rel_display: "b.txt".to_string(),
            id_opt: Some(id_b),
        }],
        manifest_before.as_ref(),
        &clipboard.payload_dir(),
    );
    let report_b = apply_plan(plan_b, &clipboard)?;
    assert!(report_b.errors.is_empty(), "{:?}", report_b.errors);

    let manifest = clipboard.load_manifest()?.expect("manifest should exist");
    assert_eq!(manifest.items.len(), 1);
    assert_eq!(manifest.items[0].name, "b.txt");
    let staged_item_path = clipboard.item_payload_path(&manifest.items[0].item_id);
    assert!(staged_item_path.exists());

    Ok(())
}
