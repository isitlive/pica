//! Plugins, style, and artifacts CLI grammar.

use std::path::PathBuf;

use clap::{Args, Subcommand};

use super::ControlConnArgs;

/// Shared global settings/output/dry-run/IPC flags (`pica plugins`, `pica style`).
#[derive(Clone, Debug, Args)]
pub struct SettingsCommandArgs {
    /// Emit machine-readable JSON output.
    #[arg(long, global = true)]
    pub json: bool,
    /// Preview resulting changes without persisting `settings.toml` or notifying desktop.
    #[arg(long, global = true)]
    pub dry_run: bool,
    /// Override the user config directory containing `settings.toml` (defaults to `PICA_CONFIG_DIR` or platform config dir).
    #[arg(long, global = true, value_name = "DIR")]
    pub config_dir: Option<PathBuf>,
    /// Override the Unix IPC socket directory for live desktop notification.
    #[arg(long, global = true, value_name = "DIR", hide = true)]
    pub ipc_dir: Option<PathBuf>,
}

/// Arguments of `pica plugins`.
#[derive(Debug, Args)]
pub struct PluginsArgs {
    /// Shared JSON, dry-run, config directory, and IPC flags.
    #[command(flatten)]
    pub settings: SettingsCommandArgs,
    /// Plugin action to run.
    #[command(subcommand)]
    pub action: PluginsAction,
}

/// Plugin management subcommands (`pica plugins ...`).
#[derive(Debug, Subcommand)]
pub enum PluginsAction {
    /// List official built-in plugins, Layer 0 TOML packs, and Layer 1 sandbox plugins.
    List {
        /// Optional workspace directory to also scan `.pica-plugins/`.
        #[arg(long, value_name = "DIR")]
        workspace: Option<PathBuf>,
    },
    /// Enable a plugin or Layer 0 pack in `settings.toml`.
    Enable {
        /// Stable plugin or pack identifier.
        #[arg(value_name = "ID")]
        id: String,
    },
    /// Disable a plugin or Layer 0 pack in `settings.toml`.
    Disable {
        /// Stable plugin or pack identifier.
        #[arg(value_name = "ID")]
        id: String,
    },
    /// Inspect manifest integrity, runtime availability, permissions, contributions, and circuit-breaker health.
    Doctor {
        /// Optional workspace directory to also scan `.pica-plugins/`.
        #[arg(long, value_name = "DIR")]
        workspace: Option<PathBuf>,
    },
    /// Validate and install a local plugin directory (containing `plugin.toml`) into the user plugins folder.
    Install {
        /// Local folder containing `plugin.toml` and entry script.
        #[arg(value_name = "DIR")]
        path: PathBuf,
    },
    /// Remove a user-installed external plugin directory by its plugin ID.
    Uninstall {
        /// Stable external plugin identifier.
        #[arg(value_name = "ID")]
        id: String,
    },
}

/// Arguments of `pica style`.
#[derive(Debug, Args)]
pub struct StyleArgs {
    /// Shared JSON, dry-run, config directory, and IPC flags.
    #[command(flatten)]
    pub settings: SettingsCommandArgs,
    /// Style action to run.
    #[command(subcommand)]
    pub action: StyleAction,
}

/// Declarative style & typography subcommands (`pica style ...`).
#[derive(Debug, Subcommand)]
pub enum StyleAction {
    /// Inspect the active accent palette, font families, and `[styles.*]` overrides.
    Get {
        /// Emit a portable `[styles]` TOML snippet instead of summary text/JSON.
        #[arg(long)]
        toml: bool,
    },
    /// List all curated built-in non-green style presets.
    Presets,
    /// Apply one curated style preset (`default`, `technical`, `academic`, `warm-reading`, `focus-contrast`).
    Preset {
        /// Preset name.
        #[arg(value_name = "NAME")]
        name: String,
    },
    /// Set a single style or typography field (`accent`, `theme`, `typography.<field>`, or `<target>.<property>`).
    Set {
        /// Dotted field path (e.g. `accent`, `strong.color`, `h1.border_left`, `typography.font_family`).
        #[arg(value_name = "KEY")]
        key: String,
        /// Value to assign (pass `default` or `none` to reset an optional override).
        #[arg(value_name = "VALUE")]
        value: String,
    },
    /// Reset one syntax target (e.g. `strong`, `h1`) or all styles & custom fonts back to defaults.
    Reset {
        /// Optional syntax target to reset (omit to reset all styles and accent).
        #[arg(value_name = "TARGET")]
        target: Option<String>,
    },
}

/// Arguments of `pica artifact`.
#[derive(Debug, Args)]
pub struct ArtifactArgs {
    /// Shared workspace, write-policy, live/headless, and JSON output flags.
    #[command(flatten)]
    pub conn: ControlConnArgs,
    /// Override the user config directory containing `settings.toml` (defaults to `PICA_CONFIG_DIR` or platform config dir).
    #[arg(long, global = true, value_name = "DIR", hide = true)]
    pub config_dir: Option<PathBuf>,
    /// Artifact action to run.
    #[command(subcommand)]
    pub action: ArtifactAction,
}

/// Subcommands under `pica artifact`.
#[derive(Debug, Subcommand)]
pub enum ArtifactAction {
    /// Validate a Markdown report against a layout preset and publish (or version-update) it into the workspace.
    Publish {
        /// Optional Markdown file to publish (reads from stdin when omitted or `-`).
        #[arg(value_name = "FILE")]
        file: Option<PathBuf>,
        /// Explicitly read Markdown content from standard input.
        #[arg(long)]
        stdin: bool,
        /// Built-in artifact layout preset (`note`, `daily-brief`, `tech-research`, `paper-reading`, `meeting-notes`).
        #[arg(long, value_name = "TEMPLATE", default_value = "note")]
        template: String,
        /// Optional title override (defaults to frontmatter `title`, first H1, or artifact ID).
        #[arg(long, value_name = "TITLE")]
        title: Option<String>,
        /// Stable artifact ID; publishing again with the same `--id` creates a new tracked revision.
        #[arg(long, value_name = "ARTIFACT_ID")]
        id: Option<String>,
        /// Open the published Markdown note in the running Pica desktop window with a subtle top toast.
        #[arg(long)]
        open: bool,
        /// Validate and preview target path / diff without writing any files or ledger entries.
        #[arg(long)]
        dry_run: bool,
    },
    /// List published artifacts tracked in the workspace ledger with version numbers and paths.
    List,
    /// Open a published artifact by ID in the running Pica desktop window.
    Open {
        /// Artifact ID from `pica artifact list`.
        #[arg(value_name = "ARTIFACT_ID")]
        id: String,
    },
    /// Show the unified text diff between the latest version and the previous version of an artifact.
    Diff {
        /// Artifact ID from `pica artifact list`.
        #[arg(value_name = "ARTIFACT_ID")]
        id: String,
    },
}
