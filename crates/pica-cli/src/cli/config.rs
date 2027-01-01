//! Plugins and style CLI grammar.

use std::path::PathBuf;

use clap::{Args, Subcommand};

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
    /// List official built-in plugins and their activation state.
    List,
    /// Enable an official built-in plugin in `settings.toml`.
    Enable {
        /// Stable plugin identifier.
        #[arg(value_name = "ID")]
        id: String,
    },
    /// Disable an official built-in plugin in `settings.toml`.
    Disable {
        /// Stable plugin identifier.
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
