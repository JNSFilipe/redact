use std::path::PathBuf;

use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(name = "redact", version, about = "Text-based file manager for any editor")]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,

    #[arg(value_name = "PATH", default_value = ".")]
    pub path: PathBuf,

    #[arg(long, value_name = "CMD")]
    pub editor: Option<String>,

    #[arg(long)]
    pub show_hidden: bool,

    #[arg(long, help = "Use ASCII tags instead of Nerd Font icons in the icon column")]
    pub ascii_icons: bool,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    Stash {
        #[command(subcommand)]
        command: StashCommand,
    },
    Logs {
        #[arg(value_name = "BUFFER_ID")]
        buffer_id: String,
        #[arg(long)]
        follow: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum StashCommand {
    Show,
    Clear,
}
