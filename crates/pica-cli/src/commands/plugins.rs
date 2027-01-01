//! `pica plugins`: inspect and toggle Pica's 4 official built-in plugins from
//! the CLI, consuming the single canonical catalog in `pica-settings`.

use std::io::Write;
use std::path::Path;

use pica_settings::{OFFICIAL_PLUGINS, SettingsStore, default_enabled_for_plugin};
use serde::Serialize;
use serde_json::json;

use crate::cli::{PluginsAction, PluginsArgs};
use crate::commands::control::notify_settings_reloaded;
use crate::commands::{Outcome, open_settings_store, open_user_settings_if_allowed};
use crate::error::CliError;
use crate::output::{write_json_pretty, write_line};

#[derive(Serialize)]
struct PluginEntryOut {
    id: String,
    layer: String,
    category: String,
    enabled: bool,
    explicit: Option<bool>,
    description: String,
}

/// Checks `[plugins]` in the user's `settings.toml` (`PICA_CONFIG_DIR` or
/// platform config directory) and rejects execution when `plugin_id` has been
/// explicitly disabled (`<plugin_id> = false`).
///
/// # Errors
///
/// Returns [`CliError::Usage`] with an actionable re-enable instruction when
/// `plugin_id` is explicitly disabled.
pub fn ensure_plugin_allowed(plugin_id: &str) -> Result<(), CliError> {
    let store = open_user_settings_if_allowed();
    if store.settings().plugins.explicit_enabled(plugin_id) == Some(false) {
        return Err(CliError::Usage(format!(
            "plugin '{plugin_id}' is disabled in settings.toml; run `pica plugins enable {plugin_id}` to re-enable it"
        )));
    }
    Ok(())
}

/// Runs `pica plugins <action>`.
///
/// # Errors
///
/// Returns a settings persistence, validation, or IO error.
pub fn run(args: &PluginsArgs, output: &mut dyn Write) -> Result<Outcome, CliError> {
    let mut store = open_settings_store(args.settings.config_dir.as_deref());
    match &args.action {
        PluginsAction::List => {
            let plugins_cfg = &store.settings().plugins;
            let entries: Vec<PluginEntryOut> = OFFICIAL_PLUGINS
                .iter()
                .map(|item| {
                    let explicit = plugins_cfg.explicit_enabled(item.id);
                    let enabled = explicit.unwrap_or(item.default_enabled);
                    PluginEntryOut {
                        id: item.id.to_owned(),
                        layer: "official".to_owned(),
                        category: item.category.slug().to_owned(),
                        enabled,
                        explicit,
                        description: item.cli_description.to_owned(),
                    }
                })
                .collect();

            if args.settings.json {
                let payload = json!({
                    "config_path": store.path().map(|p| p.display().to_string()),
                    "plugins": entries,
                });
                write_json_pretty(output, &payload)?;
            } else {
                for entry in &entries {
                    let state = if entry.enabled {
                        "enabled "
                    } else {
                        "disabled"
                    };
                    write_line(
                        output,
                        &format!(
                            "{state}  {:<10} {:<18} {}",
                            entry.layer, entry.id, entry.description
                        ),
                    )?;
                }
            }
            Ok(Outcome::Success)
        }
        PluginsAction::Enable { id } => set_plugin_toggle(
            &mut store,
            id,
            true,
            args.settings.ipc_dir.as_deref(),
            args.settings.json,
            args.settings.dry_run,
            output,
        ),
        PluginsAction::Disable { id } => set_plugin_toggle(
            &mut store,
            id,
            false,
            args.settings.ipc_dir.as_deref(),
            args.settings.json,
            args.settings.dry_run,
            output,
        ),
    }
}

fn set_plugin_toggle(
    store: &mut SettingsStore,
    id: &str,
    enabled: bool,
    ipc_dir: Option<&Path>,
    as_json: bool,
    dry_run: bool,
    output: &mut dyn Write,
) -> Result<Outcome, CliError> {
    let trimmed = id.trim();
    if trimmed.is_empty()
        || trimmed.contains("..")
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.chars().any(char::is_control)
    {
        return Err(CliError::Usage(format!("invalid plugin id '{id}'")));
    }
    let previous_explicit = store.settings().plugins.explicit_enabled(trimmed);
    let previous_enabled = previous_explicit.unwrap_or_else(|| default_enabled_for_plugin(trimmed));
    let mut next = store.settings().clone();
    next.plugins.set_enabled(trimmed, enabled);
    let encoded = next
        .to_toml()
        .map_err(|err| CliError::Usage(err.to_string()))?;
    let (saved, live_reloaded) = if dry_run {
        (false, false)
    } else {
        let _ = store
            .save(next)
            .map_err(|err| CliError::Usage(err.to_string()))?;
        (true, notify_settings_reloaded(ipc_dir, &encoded))
    };
    if as_json {
        write_json_pretty(
            output,
            &json!({
                "id": trimmed,
                "previous_enabled": previous_enabled,
                "previous_explicit": previous_explicit,
                "enabled": enabled,
                "changed": previous_enabled != enabled,
                "dry_run": dry_run,
                "saved": saved,
                "config_path": store.path().map(|p| p.display().to_string()),
                "live_reloaded": live_reloaded,
            }),
        )?;
    } else if dry_run {
        let action = if enabled { "enable" } else { "disable" };
        let current = if previous_enabled {
            "enabled"
        } else {
            "disabled"
        };
        write_line(
            output,
            &format!("would {action} plugin {trimmed} (currently {current})"),
        )?;
    } else {
        let verb = if enabled { "enabled" } else { "disabled" };
        write_line(output, &format!("plugin {trimmed}: {verb}"))?;
    }
    Ok(Outcome::Success)
}
