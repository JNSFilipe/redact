use std::fs;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::Parser;

use redact::apply::apply_plan;
use redact::buffer::{
    IconSet, detect_cd_navigation_target, detect_navigation_target, parse_buffer, render_buffer,
};
use redact::cli::{Cli, Command, StashCommand};
use redact::clipboard::ClipboardManager;
use redact::diff::build_plan;
use redact::editor::{
    create_instance_buffer, ensure_success_exit, resolve_editor, spawn_editor, write_buffer,
};
use redact::snapshot::collect_snapshot;

fn main() {
    if let Err(err) = run() {
        eprintln!("error: {err}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    let clipboard = ClipboardManager::global();

    if let Some(command) = cli.command {
        return match command {
            Command::Stash { command } => run_stash(command, &clipboard),
            Command::Logs { buffer_id, follow } => run_logs(&buffer_id, follow),
        };
    }

    let cwd = cli
        .path
        .canonicalize()
        .with_context(|| format!("failed to resolve path {}", cli.path.display()))?;

    anyhow::ensure!(cwd.is_dir(), "path is not a directory: {}", cwd.display());

    let mut active_cwd = cwd;
    let icon_set = if cli.ascii_icons {
        IconSet::Ascii
    } else {
        IconSet::Nerd
    };

    let initial_snapshot = collect_snapshot(&active_cwd, cli.show_hidden)?;
    let initial_buffer = render_buffer(&active_cwd, &initial_snapshot, icon_set);
    let buffer_path = create_instance_buffer(&initial_buffer)?;
    let log_path = buffer_path.with_extension("log");
    let mut last_processed = initial_buffer;

    let editor = resolve_editor(cli.editor.as_deref());
    let mut child = spawn_editor(&editor, &buffer_path, &active_cwd)?;

    loop {
        if let Some(status) = child.try_wait().context("failed waiting on editor process")? {
            process_saved_buffer(
                &mut active_cwd,
                cli.show_hidden,
                &clipboard,
                &buffer_path,
                &log_path,
                &mut last_processed,
                icon_set,
            )?;
            ensure_success_exit(status)?;
            break;
        }

        process_saved_buffer(
            &mut active_cwd,
            cli.show_hidden,
            &clipboard,
            &buffer_path,
            &log_path,
            &mut last_processed,
            icon_set,
        )?;
        thread::sleep(Duration::from_millis(200));
    }

    Ok(())
}

fn run_stash(command: StashCommand, clipboard: &ClipboardManager) -> Result<()> {
    match command {
        StashCommand::Show => {
            println!("{}", clipboard.show_human()?);
        }
        StashCommand::Clear => {
            clipboard.clear()?;
            println!("stash cleared ({})", clipboard.root().display());
        }
    }
    Ok(())
}

fn run_logs(buffer_id: &str, follow: bool) -> Result<()> {
    let normalized_id = normalize_buffer_id(buffer_id);
    let path = log_path_for_buffer_id(&normalized_id);
    if !follow {
        if path.exists() {
            print!("{}", fs::read_to_string(&path)?);
        } else {
            eprintln!("log not found: {}", path.display());
        }
        return Ok(());
    }

    let mut previous = String::new();
    loop {
        let current = if path.exists() {
            fs::read_to_string(&path).unwrap_or_default()
        } else {
            String::new()
        };

        if current.len() > previous.len() {
            print!("{}", &current[previous.len()..]);
            std::io::stdout().flush().ok();
        } else if current != previous {
            // Log rotated or truncated; print full content again.
            print!("{current}");
            std::io::stdout().flush().ok();
        }

        previous = current;
        thread::sleep(Duration::from_millis(300));
    }
}

fn process_saved_buffer(
    cwd: &mut PathBuf,
    show_hidden: bool,
    clipboard: &ClipboardManager,
    buffer_path: &Path,
    log_path: &Path,
    last_processed: &mut String,
    icon_set: IconSet,
) -> Result<()> {
    let edited = fs::read_to_string(buffer_path)
        .with_context(|| format!("failed to read edited buffer {}", buffer_path.display()))?;

    if edited == *last_processed {
        return Ok(());
    }

    let cd_target = match detect_cd_navigation_target(&edited, cwd) {
        Ok(target) => target,
        Err(e) => {
            append_log(log_path, &[format!("error: {e}")])?;
            *last_processed = edited;
            return Ok(());
        }
    };

    if let Some(next_cwd) = cd_target {
        append_log(
            log_path,
            &[format!("navigation (cd): {} -> {}", cwd.display(), next_cwd.display())],
        )?;
        let refreshed_snapshot = collect_snapshot(&next_cwd, show_hidden)?;
        let refreshed = render_buffer(&next_cwd, &refreshed_snapshot, icon_set);
        write_buffer(buffer_path, &refreshed)?;
        *cwd = next_cwd;
        *last_processed = refreshed;
        return Ok(());
    }

    let snapshot = collect_snapshot(cwd, show_hidden)?;
    let nav_target = detect_navigation_target(&edited, cwd, &snapshot);

    let edited_lines = match parse_buffer(&edited) {
        Ok(lines) => lines,
        Err(e) => {
            append_log(log_path, &[format!("error: {e}")])?;
            *last_processed = edited;
            return Ok(());
        }
    };

    let existing_manifest = clipboard.load_manifest()?;
    let plan = build_plan(
        cwd,
        &snapshot,
        &edited_lines,
        existing_manifest.as_ref(),
        &clipboard.payload_dir(),
    );

    let report = apply_plan(plan, clipboard)?;

    let mut lines = Vec::new();
    for op in &report.applied_ops {
        lines.push(format!("applied: {op}"));
    }
    for warning in &report.warnings {
        lines.push(format!("warning: {warning}"));
    }
    for error in &report.errors {
        lines.push(format!("error: {error}"));
    }
    lines.push(format!(
        "summary: {} applied, {} warning(s), {} error(s)",
        report.applied_ops.len(),
        report.warnings.len(),
        report.errors.len()
    ));
    append_log(log_path, &lines)?;

    if !report.errors.is_empty() {
        *last_processed = edited;
        return Ok(());
    }

    let next_cwd = nav_target.unwrap_or_else(|| cwd.clone());
    if next_cwd != *cwd {
        append_log(
            log_path,
            &[format!("navigation: {} -> {}", cwd.display(), next_cwd.display())],
        )?;
    }

    let refreshed_snapshot = collect_snapshot(&next_cwd, show_hidden)?;
    let refreshed = render_buffer(&next_cwd, &refreshed_snapshot, icon_set);
    write_buffer(buffer_path, &refreshed)?;
    *cwd = next_cwd;
    *last_processed = refreshed;
    Ok(())
}

fn append_log(log_path: &Path, lines: &[String]) -> Result<()> {
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)
        .with_context(|| format!("failed to open log file {}", log_path.display()))?;

    for line in lines {
        writeln!(file, "{line}")
            .with_context(|| format!("failed to write log line to {}", log_path.display()))?;
    }
    Ok(())
}

fn log_path_for_buffer_id(buffer_id: &str) -> PathBuf {
    PathBuf::from("/tmp/redact").join(format!("buffer-{buffer_id}.log"))
}

fn normalize_buffer_id(raw: &str) -> String {
    let name = Path::new(raw)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| raw.to_string());

    let name = name
        .strip_suffix(".redact")
        .or_else(|| name.strip_suffix(".log"))
        .unwrap_or(&name)
        .to_string();

    name.strip_prefix("buffer-")
        .unwrap_or(&name)
        .to_string()
}
