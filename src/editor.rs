use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow};

pub fn resolve_editor(cli_editor: Option<&str>) -> String {
    if let Some(editor) = cli_editor {
        return editor.to_string();
    }
    if let Ok(editor) = env::var("REDACT_EDITOR") {
        if !editor.trim().is_empty() {
            return editor;
        }
    }
    if let Ok(editor) = env::var("EDITOR") {
        if !editor.trim().is_empty() {
            return editor;
        }
    }
    "vi".to_string()
}

pub fn create_instance_buffer(contents: &str) -> Result<PathBuf> {
    let instance_id = format!(
        "{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .context("system time before UNIX epoch")?
            .as_nanos()
    );

    let root = PathBuf::from("/tmp/redact");
    fs::create_dir_all(&root)
        .with_context(|| format!("failed to create buffer root {}", root.display()))?;

    let buffer_path = root.join(format!("buffer-{instance_id}.redact"));
    write_buffer(&buffer_path, contents)?;
    Ok(buffer_path)
}

pub fn write_buffer(buffer_path: &Path, contents: &str) -> Result<()> {
    fs::write(&buffer_path, contents)
        .with_context(|| format!("failed to write buffer at {}", buffer_path.display()))?;
    Ok(())
}

pub fn spawn_editor(editor_cmd: &str, buffer_path: &Path, cwd: &Path) -> Result<Child> {
    Command::new("sh")
        .arg("-c")
        .arg(format!("exec {} \"$1\"", editor_cmd))
        .arg("redact-editor")
        .arg(buffer_path)
        .current_dir(cwd)
        .spawn()
        .with_context(|| format!("failed to launch editor command: {editor_cmd}"))
}

pub fn ensure_success_exit(status: std::process::ExitStatus) -> Result<()> {
    if status.success() {
        return Ok(());
    }

    Err(anyhow!(
        "editor exited with status {}",
        status
            .code()
            .map_or_else(|| "signal".to_string(), |c| c.to_string())
    ))
}
