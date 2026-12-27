//! Official plugin activation tracking and teardown coordination for `pica-ui`.
//!
//! All 18 bundled official plugins live in [`pica_workbench::plugins`]. Toggling a
//! plugin at runtime takes effect immediately without restarting the app:
//! disabled plugins close owned pages, fall back hidden sidebar panels to Files,
//! retire plugin tasks, and stop plugin renderers/services.

use pica_settings::PluginSettings;
#[allow(unused_imports)]
pub(crate) use pica_workbench::plugins::{
    OFFICIAL_PLUGINS, PluginCategory, PluginDescriptor, WorkbenchPanel, action_available, ids,
    panel_available, plugin_by_id,
};

/// Computed effects when [`PluginSettings`] transitions from `previous` to `next`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PluginTransition {
    /// Plugin IDs that changed from enabled to disabled.
    pub disabled: Vec<&'static str>,
    /// Plugin IDs that changed from disabled to enabled.
    pub enabled: Vec<&'static str>,
    /// Whether sidebar panels owned by disabled plugins need fallback to Files.
    pub fallback_sidebar: bool,
}

impl PluginTransition {
    /// Diffs `previous` and `next` plugin states into concrete runtime effects.
    #[must_use]
    pub(crate) fn compute(previous: &PluginSettings, next: &PluginSettings) -> Self {
        let mut out = Self::default();
        for plugin in OFFICIAL_PLUGINS {
            let was = previous.enabled(plugin.id);
            let now = next.enabled(plugin.id);
            if was && !now {
                out.disabled.push(plugin.id);
                if !plugin.panels.is_empty() {
                    out.fallback_sidebar = true;
                }
            } else if !was && now {
                out.enabled.push(plugin.id);
            }
        }
        out
    }

    /// Whether any plugin activation state changed.
    #[must_use]
    pub(crate) fn any_changed(&self) -> bool {
        !self.disabled.is_empty() || !self.enabled.is_empty()
    }

    /// Whether `plugin_id` transitioned from enabled to disabled.
    #[must_use]
    pub(crate) fn is_disabled(&self, plugin_id: &str) -> bool {
        self.disabled.contains(&plugin_id)
    }

    /// Whether `plugin_id` transitioned from disabled to enabled.
    #[must_use]
    pub(crate) fn is_enabled(&self, plugin_id: &str) -> bool {
        self.enabled.contains(&plugin_id)
    }
}

/// Whether fenced-code syntax highlighting is compiled in.
#[must_use]
pub(crate) const fn syntax_highlighting_active() -> bool {
    cfg!(feature = "syntax-highlighting")
}

/// Formats a byte count cleanly for plugin observability badges (`0 B`, `4.2 KB`, `1.5 MB`).
#[must_use]
pub(crate) fn format_plugin_bytes(bytes: usize) -> String {
    if bytes == 0 {
        "0 B".to_owned()
    } else if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", (bytes as f64) / 1024.0)
    } else {
        format!("{:.2} MB", (bytes as f64) / (1024.0 * 1024.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabling_plugins_produces_exact_teardown_effects() {
        let before = pica_workbench::plugins::all_plugins_enabled();
        let mut after = before.clone();
        after.set_enabled(ids::SITE_PUBLISHING, false);

        let diff = PluginTransition::compute(&before, &after);
        assert!(diff.is_disabled(ids::SITE_PUBLISHING));
        assert!(diff.fallback_sidebar);
    }
}
