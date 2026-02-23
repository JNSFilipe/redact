use std::path::Path;

use anyhow::{Result, anyhow, bail};
use chrono::{DateTime, Local};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconSet {
    Nerd,
    Ascii,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpPrefix {
    None,
    Copy,
    Delete,
    Paste,
}

#[derive(Debug, Clone)]
pub struct EditedLine {
    pub line_no: usize,
    pub op_prefix: OpPrefix,
    pub rel_display: String,
    pub id_opt: Option<String>,
}

pub fn render_buffer(
    cwd: &Path,
    entries: &[crate::snapshot::EntrySnapshot],
    icon_set: IconSet,
) -> String {
    #[derive(Clone)]
    struct Row {
        name: String,
        icon: String,
        size: String,
        modified: String,
        id: String,
    }

    let mut rows = Vec::with_capacity(entries.len());
    for entry in entries {
        let (size, modified) = match std::fs::symlink_metadata(&entry.abs_path) {
            Ok(meta) => (format!("{}", meta.len()), format_ls_like_mtime(&meta)),
            Err(_) => ("?".to_string(), "?".to_string()),
        };

        rows.push(Row {
            name: entry.rel_display.clone(),
            icon: icon_for_entry(entry, icon_set).to_string(),
            size,
            modified,
            id: entry.id.clone(),
        });
    }

    let name_width = rows.iter().map(|r| r.name.len()).max().unwrap_or(4).max(4);
    let icon_width = rows.iter().map(|r| r.icon.len()).max().unwrap_or(4).max(4);
    let size_width = rows.iter().map(|r| r.size.len()).max().unwrap_or(4).max(4);
    let modified_width = rows
        .iter()
        .map(|r| r.modified.len())
        .max()
        .unwrap_or(8)
        .max(8);

    let mut out = String::new();
    out.push_str("# REDACT v1\n");
    out.push_str("# ============================================================\n");
    out.push_str(&format!("# directory : {}\n", cwd.display()));
    out.push_str(&format!("# entries   : {}\n", entries.len()));
    out.push_str("#\n");
    out.push_str("# commands:\n");
    out.push_str("#   c <existing-entry> # id:...    copy entry to clipboard\n");
    out.push_str("#   d <existing-entry> # id:...    move entry to clipboard (remove source)\n");
    out.push_str("#   p                              paste next clipboard item using original name\n");
    out.push_str("#   p <name>                       paste next clipboard item using custom name\n");
    out.push_str("#   <new-name>                     create file\n");
    out.push_str("#   <new-dir>/                     create directory\n");
    out.push_str("#\n");
    out.push_str("# notes:\n");
    out.push_str("#   - keep existing lines unless using `d `\n");
    out.push_str("#   - `../` is navigation-only and ignored by apply\n");
    out.push_str("#   - add an empty line below a directory entry, then save, to navigate into it\n");
    out.push_str("#   - add an empty line below `../`, then save, to navigate to parent directory\n");
    out.push_str("# ============================================================\n");
    out.push_str("../\n");
    out.push_str(&format!(
        "# {:<name_w$} | {:<icon_w$} | {:>size_w$} | {:<mod_w$} | # id\n",
        "name",
        "icon",
        "size",
        "modified",
        name_w = name_width,
        icon_w = icon_width,
        size_w = size_width,
        mod_w = modified_width
    ));

    for row in rows {
        out.push_str(&format!(
            "{:<name_w$} | {:<icon_w$} | {:>size_w$} | {:<mod_w$} | # id:{}\n",
            row.name,
            row.icon,
            row.size,
            row.modified,
            row.id,
            name_w = name_width,
            icon_w = icon_width,
            size_w = size_width,
            mod_w = modified_width
        ));
    }

    out
}

pub fn parse_buffer(contents: &str) -> Result<Vec<EditedLine>> {
    let mut lines = Vec::new();

    for (idx, raw_line) in contents.lines().enumerate() {
        let line_no = idx + 1;
        let line = raw_line.trim_end();
        let trimmed_start = line.trim_start();

        if trimmed_start.is_empty() || trimmed_start.starts_with('#') {
            continue;
        }

        if trimmed_start == "../" {
            continue;
        }

        let (op_prefix, rest) = if let Some(stripped) = trimmed_start.strip_prefix("c ") {
            (OpPrefix::Copy, stripped)
        } else if let Some(stripped) = trimmed_start.strip_prefix("d ") {
            (OpPrefix::Delete, stripped)
        } else if trimmed_start == "p" {
            (OpPrefix::Paste, "")
        } else if let Some(stripped) = trimmed_start.strip_prefix("p ") {
            (OpPrefix::Paste, stripped)
        } else {
            (OpPrefix::None, trimmed_start)
        };

        let (rel_part, id_opt) = parse_id_fragment(rest)
            .map_err(|e| anyhow!("line {line_no}: {e}"))?;

        if rel_part.trim().is_empty() && op_prefix != OpPrefix::Paste {
            bail!("line {line_no}: empty path is not allowed");
        }

        if (op_prefix == OpPrefix::Copy || op_prefix == OpPrefix::Delete) && id_opt.is_none() {
            bail!(
                "line {line_no}: `c ` and `d ` prefixes require an existing line with `# id:<id>`"
            );
        }
        if op_prefix == OpPrefix::Paste && id_opt.is_some() {
            bail!("line {line_no}: `p` prefix is only valid on new lines (without `# id:<id>`)");
        }

        lines.push(EditedLine {
            line_no,
            op_prefix,
            rel_display: rel_part.trim().to_string(),
            id_opt,
        });
    }

    Ok(lines)
}

pub fn detect_navigation_target(
    contents: &str,
    cwd: &Path,
    entries: &[crate::snapshot::EntrySnapshot],
) -> Option<std::path::PathBuf> {
    use std::collections::HashMap;

    let by_id: HashMap<&str, &crate::snapshot::EntrySnapshot> =
        entries.iter().map(|e| (e.id.as_str(), e)).collect();
    let lines: Vec<&str> = contents.lines().collect();

    for (idx, raw_line) in lines.iter().enumerate() {
        let trimmed_start = raw_line.trim_start();
        if trimmed_start.is_empty() || trimmed_start.starts_with('#') {
            continue;
        }

        if trimmed_start == "../" {
            let has_empty_line_below = lines
                .get(idx + 1)
                .map(|line| line.trim().is_empty())
                .unwrap_or(false);
            if has_empty_line_below {
                if let Some(parent) = cwd.parent() {
                    return Some(parent.to_path_buf());
                }
            }
            continue;
        }

        let (op_prefix, rest) = if let Some(stripped) = trimmed_start.strip_prefix("c ") {
            (OpPrefix::Copy, stripped)
        } else if let Some(stripped) = trimmed_start.strip_prefix("d ") {
            (OpPrefix::Delete, stripped)
        } else if trimmed_start == "p" {
            (OpPrefix::Paste, "")
        } else if let Some(stripped) = trimmed_start.strip_prefix("p ") {
            (OpPrefix::Paste, stripped)
        } else {
            (OpPrefix::None, trimmed_start)
        };

        if op_prefix != OpPrefix::None {
            continue;
        }

        let Some(id) = parse_id_fragment(rest).ok().and_then(|(_, id)| id) else {
            continue;
        };

        let Some(entry) = by_id.get(id.as_str()) else {
            continue;
        };

        if entry.kind != crate::snapshot::EntryKind::Directory {
            continue;
        }

        let has_empty_line_below = lines
            .get(idx + 1)
            .map(|line| line.trim().is_empty())
            .unwrap_or(false);

        if has_empty_line_below {
            return Some(entry.abs_path.clone());
        }
    }

    None
}

fn parse_id_fragment(input: &str) -> Result<(String, Option<String>)> {
    if let Some((left, right)) = input.rsplit_once("# id:") {
        let rel = left
            .split('|')
            .next()
            .map(|s| s.trim())
            .unwrap_or(left.trim())
            .to_string();
        let id = right.trim().to_string();
        if id.is_empty() {
            bail!("malformed id metadata: `# id:` without value");
        }
        return Ok((rel, Some(id)));
    }

    Ok((input.trim().to_string(), None))
}

fn format_ls_like_mtime(metadata: &std::fs::Metadata) -> String {
    let Ok(modified) = metadata.modified() else {
        return "?".to_string();
    };

    let modified_dt: DateTime<Local> = DateTime::<Local>::from(modified);
    let now: DateTime<Local> = Local::now();
    let age = now.signed_duration_since(modified_dt);

    // Approximate ls behavior: show year for older than ~6 months.
    if age.num_days() > 180 {
        modified_dt.format("%b %e  %Y").to_string()
    } else {
        modified_dt.format("%b %e %H:%M").to_string()
    }
}

fn icon_for_entry(entry: &crate::snapshot::EntrySnapshot, icon_set: IconSet) -> &'static str {
    match icon_set {
        IconSet::Nerd => nerd_icon_for_entry(entry),
        IconSet::Ascii => ascii_icon_for_entry(entry),
    }
}

fn nerd_icon_for_entry(entry: &crate::snapshot::EntrySnapshot) -> &'static str {
    use crate::snapshot::EntryKind;

    match entry.kind {
        EntryKind::Directory => "󰉋",
        EntryKind::Symlink => "󰌹",
        _ => {
            let file_name = entry
                .abs_path
                .file_name()
                .and_then(|n| n.to_str())
                .map(|s| s.to_ascii_lowercase());
            let ext = entry
                .abs_path
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase());

            match file_name.as_deref() {
                Some("makefile") => return "",
                Some("dockerfile") => return "󰡨",
                Some("license") | Some("copying") => return "󰿃",
                Some("readme") | Some("readme.md") | Some("readme.txt") => return "󰂺",
                Some(".gitignore")
                | Some(".gitattributes")
                | Some(".gitmodules")
                | Some(".editorconfig")
                | Some(".env")
                | Some(".env.example")
                | Some(".env.local") => return "",
                _ => {}
            }

            match ext.as_deref() {
                Some("rs") => "",
                Some("py") => "",
                Some("js") => "",
                Some("ts") => "",
                Some("jsx") => "",
                Some("tsx") => "",
                Some("md") => "",
                Some("txt") => "󰈙",
                Some("json") => "",
                Some("toml") => "",
                Some("yaml") | Some("yml") => "",
                Some("sh") | Some("bash") | Some("zsh") | Some("fish") => "",
                Some("c") => "",
                Some("h") => "",
                Some("cpp") | Some("cc") | Some("cxx") => "",
                Some("hpp") | Some("hh") | Some("hxx") => "",
                Some("go") => "",
                Some("java") => "",
                Some("kt") => "󱈙",
                Some("swift") => "",
                Some("rb") => "",
                Some("php") => "",
                Some("html") => "",
                Some("css") => "",
                Some("sql") => "",
                Some("lock") => "󰌾",
                Some("png") | Some("jpg") | Some("jpeg") | Some("gif") | Some("svg")
                | Some("webp") => "󰉏",
                Some("zip") | Some("tar") | Some("gz") | Some("tgz") | Some("bz2")
                | Some("xz") | Some("7z") => "",
                Some("pdf") => "",
                Some("csv") => "󰈛",
                _ => "󰈔",
            }
        }
    }
}

fn ascii_icon_for_entry(entry: &crate::snapshot::EntrySnapshot) -> &'static str {
    use crate::snapshot::EntryKind;

    match entry.kind {
        EntryKind::Directory => "[DIR]",
        EntryKind::Symlink => "[LNK]",
        _ => {
            let file_name = entry
                .abs_path
                .file_name()
                .and_then(|n| n.to_str())
                .map(|s| s.to_ascii_lowercase());
            let ext = entry
                .abs_path
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase());

            match file_name.as_deref() {
                Some("makefile") => return "[MK]",
                Some("dockerfile") => return "[DOCKER]",
                Some("license") | Some("copying") => return "[LEGAL]",
                Some("readme") | Some("readme.md") | Some("readme.txt") => return "[README]",
                Some(".gitignore")
                | Some(".gitattributes")
                | Some(".gitmodules")
                | Some(".editorconfig")
                | Some(".env")
                | Some(".env.example")
                | Some(".env.local") => return "[CFG]",
                _ => {}
            }

            match ext.as_deref() {
                Some("rs") => "[RS]",
                Some("py") => "[PY]",
                Some("js") => "[JS]",
                Some("ts") => "[TS]",
                Some("jsx") => "[JSX]",
                Some("tsx") => "[TSX]",
                Some("md") => "[MD]",
                Some("txt") => "[TXT]",
                Some("json") => "[JSON]",
                Some("toml") => "[TOML]",
                Some("yaml") | Some("yml") => "[YAML]",
                Some("sh") | Some("bash") | Some("zsh") | Some("fish") => "[SH]",
                Some("c") => "[C]",
                Some("h") => "[H]",
                Some("cpp") | Some("cc") | Some("cxx") => "[CPP]",
                Some("hpp") | Some("hh") | Some("hxx") => "[HPP]",
                Some("go") => "[GO]",
                Some("java") => "[JAVA]",
                Some("kt") => "[KT]",
                Some("swift") => "[SWIFT]",
                Some("rb") => "[RB]",
                Some("php") => "[PHP]",
                Some("html") => "[HTML]",
                Some("css") => "[CSS]",
                Some("sql") => "[SQL]",
                Some("lock") => "[LOCK]",
                Some("png") | Some("jpg") | Some("jpeg") | Some("gif") | Some("svg")
                | Some("webp") => "[IMG]",
                Some("zip") | Some("tar") | Some("gz") | Some("tgz") | Some("bz2")
                | Some("xz") | Some("7z") => "[ARC]",
                Some("pdf") => "[PDF]",
                Some("csv") => "[CSV]",
                _ => "[FILE]",
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::{IconSet, OpPrefix, detect_navigation_target, parse_buffer, render_buffer};
    use crate::snapshot::{EntryKind, EntrySnapshot};

    #[test]
    fn parses_buffer_with_comments_and_parent_line() {
        let input = "# header\n../\nfoo.txt # id:abc\nbar/ # id:def\n";
        let lines = parse_buffer(input).expect("must parse");
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].id_opt.as_deref(), Some("abc"));
        assert_eq!(lines[1].id_opt.as_deref(), Some("def"));
    }

    #[test]
    fn rejects_copy_prefix_on_new_line() {
        let input = "c newfile.txt\n";
        let err = parse_buffer(input).expect_err("must fail");
        assert!(err.to_string().contains("prefixes require"));
    }

    #[test]
    fn rejects_delete_prefix_on_new_line() {
        let input = "d newfile.txt\n";
        let err = parse_buffer(input).expect_err("must fail");
        assert!(err.to_string().contains("prefixes require"));
    }

    #[test]
    fn parses_copy_prefix() {
        let input = "c foo.txt # id:abc\n";
        let lines = parse_buffer(input).expect("must parse");
        assert_eq!(lines[0].op_prefix, OpPrefix::Copy);
    }

    #[test]
    fn parses_delete_prefix() {
        let input = "d foo.txt # id:abc\n";
        let lines = parse_buffer(input).expect("must parse");
        assert_eq!(lines[0].op_prefix, OpPrefix::Delete);
    }

    #[test]
    fn parses_paste_prefix_without_name() {
        let input = "p\n";
        let lines = parse_buffer(input).expect("must parse");
        assert_eq!(lines[0].op_prefix, OpPrefix::Paste);
        assert!(lines[0].rel_display.is_empty());
    }

    #[test]
    fn parses_paste_prefix_with_name() {
        let input = "p renamed.txt\n";
        let lines = parse_buffer(input).expect("must parse");
        assert_eq!(lines[0].op_prefix, OpPrefix::Paste);
        assert_eq!(lines[0].rel_display, "renamed.txt");
    }

    #[test]
    fn parses_existing_line_with_aligned_columns() {
        let input = "docs/        | [DIR] | 4096 | Feb 21 12:00 | # id:abc123\n";
        let lines = parse_buffer(input).expect("must parse");
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].rel_display, "docs/");
        assert_eq!(lines[0].id_opt.as_deref(), Some("abc123"));
    }

    #[test]
    fn detects_navigation_target_with_empty_line_below_directory() {
        let entries = vec![
            EntrySnapshot {
                id: "a".to_string(),
                abs_path: PathBuf::from("/tmp/root/file.txt"),
                rel_display: "file.txt".to_string(),
                kind: EntryKind::File,
            },
            EntrySnapshot {
                id: "b".to_string(),
                abs_path: PathBuf::from("/tmp/root/docs"),
                rel_display: "docs/".to_string(),
                kind: EntryKind::Directory,
            },
        ];

        let input = "\
# header
../
file.txt # id:a
docs/ # id:b

";
        let target = detect_navigation_target(input, Path::new("/tmp/root"), &entries);
        assert_eq!(target, Some(PathBuf::from("/tmp/root/docs")));
    }

    #[test]
    fn detects_navigation_target_to_parent_with_empty_line_below_dotdot() {
        let input = "\
# header
../

";
        let target = detect_navigation_target(input, Path::new("/tmp/root/sub"), &[]);
        assert_eq!(target, Some(PathBuf::from("/tmp/root")));
    }

    #[test]
    fn render_includes_nerd_icons_by_default() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path();
        fs::create_dir(root.join("docs")).expect("mkdir");
        fs::write(root.join("main.rs"), "fn main() {}").expect("write rs");
        fs::write(root.join("README.md"), "hello").expect("write md");

        let entries = vec![
            EntrySnapshot {
                id: "d1".to_string(),
                abs_path: root.join("docs"),
                rel_display: "docs/".to_string(),
                kind: EntryKind::Directory,
            },
            EntrySnapshot {
                id: "r1".to_string(),
                abs_path: root.join("main.rs"),
                rel_display: "main.rs".to_string(),
                kind: EntryKind::File,
            },
            EntrySnapshot {
                id: "m1".to_string(),
                abs_path: root.join("README.md"),
                rel_display: "README.md".to_string(),
                kind: EntryKind::File,
            },
        ];

        let rendered = render_buffer(root, &entries, IconSet::Nerd);
        assert!(rendered.contains("docs/"));
        assert!(rendered.contains("󰉋"));
        assert!(rendered.contains("main.rs"));
        assert!(rendered.contains(""));
        assert!(rendered.contains("README.md"));
        assert!(rendered.contains("󰂺"));
    }

    #[test]
    fn render_includes_ascii_icons_when_requested() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path();
        fs::create_dir(root.join("docs")).expect("mkdir");
        fs::write(root.join("main.rs"), "fn main() {}").expect("write rs");

        let entries = vec![
            EntrySnapshot {
                id: "d1".to_string(),
                abs_path: root.join("docs"),
                rel_display: "docs/".to_string(),
                kind: EntryKind::Directory,
            },
            EntrySnapshot {
                id: "r1".to_string(),
                abs_path: root.join("main.rs"),
                rel_display: "main.rs".to_string(),
                kind: EntryKind::File,
            },
        ];

        let rendered = render_buffer(root, &entries, IconSet::Ascii);
        assert!(rendered.contains("[DIR]"));
        assert!(rendered.contains("[RS]"));
    }
}
