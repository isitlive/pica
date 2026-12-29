//! Plugin doctor caching, local third-party plugin install/uninstall, and
//! technical-details disclosure for [`SettingsPanel`].

use std::path::{Path, PathBuf};

use crate::i18n::tr_fmt;

use super::panel::SettingsPanel;

impl SettingsPanel {
    /// Whether technical details (raw permission IDs, paths, hashes) are expanded
    /// for external plugin `id` in Settings → Plugins.
    #[must_use]
    pub(crate) fn is_plugin_tech_expanded(&self, id: &str) -> bool {
        self.expanded_plugin_tech.contains(id)
    }

    /// Toggles technical details disclosure for external plugin `id`.
    pub(crate) fn toggle_plugin_tech_expanded(&mut self, id: &str) {
        if !self.expanded_plugin_tech.remove(id) {
            self.expanded_plugin_tech.insert(id.to_owned());
        }
    }

    /// Ensures the user external plugins folder (`<config_dir>/plugins`) exists
    /// and returns its path so the user can inspect or drop local plugin folders in.
    pub(crate) fn ensure_user_plugins_dir(&self) -> PathBuf {
        let config_dir = self.session.borrow().config_dir();
        let dir = pica_settings::user_plugins_dir(config_dir.as_deref());
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    /// Validates and installs a local plugin directory (containing `plugin.toml`)
    /// into `<config_dir>/plugins/<id>/`, leaving it disabled by default until
    /// toggled on, and immediately refreshes the Plugin Doctor report.
    pub(crate) fn install_local_plugin(&mut self, folder: &Path) -> bool {
        let config_dir = self.session.borrow().config_dir();
        match pica_settings::install_external_plugin_dir(folder, config_dir.as_deref()) {
            Ok(installed) => {
                self.refresh_plugin_doctor(config_dir.as_deref(), None);
                self.error = None;
                self.status = Some(tr_fmt!(
                    "settings.plugins_installed_ok",
                    name => installed.manifest.name,
                    id => installed.manifest.id;
                    "Plugin installed"
                ));
                true
            }
            Err(err) => {
                self.error = Some(err.to_string());
                self.status = None;
                false
            }
        }
    }

    /// Uninstalls a user-installed external plugin from `<config_dir>/plugins/<id>/`
    /// and refreshes the Plugin Doctor report.
    pub(crate) fn uninstall_local_plugin(&mut self, plugin_id: &str) -> bool {
        let config_dir = self.session.borrow().config_dir();
        match pica_settings::uninstall_external_plugin(plugin_id, config_dir.as_deref()) {
            Ok(_) => {
                self.expanded_plugin_tech.remove(plugin_id);
                self.refresh_plugin_doctor(config_dir.as_deref(), None);
                self.error = None;
                self.status = Some(tr_fmt!(
                    "settings.plugins_uninstalled_ok",
                    id => plugin_id;
                    "Plugin uninstalled"
                ));
                true
            }
            Err(err) => {
                self.error = Some(err.to_string());
                self.status = None;
                false
            }
        }
    }

    /// Refreshes the cached single-source [`PluginDoctorReport`] shared with
    /// `pica plugins doctor --json` (using non-blocking cached runtime status).
    pub(crate) fn refresh_plugin_doctor(
        &mut self,
        config_dir: Option<&std::path::Path>,
        workspace_root: Option<&std::path::Path>,
    ) {
        let resolved_cfg = config_dir
            .map(Path::to_path_buf)
            .or_else(|| self.session.borrow().config_dir());
        let cfg_ref = resolved_cfg.as_deref();
        let approval_path = cfg_ref.map_or_else(
            || pica_settings::user_data_dir().join("plugin-approvals.json"),
            |dir| dir.join("plugin-approvals.json"),
        );
        let approvals = if cfg!(test) && cfg_ref.is_none() {
            pica_workbench::plugin_security::PluginApprovalStore::in_memory()
        } else {
            pica_workbench::plugin_security::PluginApprovalStore::load(&approval_path)
                .unwrap_or_else(|_| {
                    pica_workbench::plugin_security::PluginApprovalStore::in_memory()
                })
        };
        let mut live = pica_workbench::plugin_doctor::LiveRuntimeSnapshot::default();
        if let super::forms::ExportHealthState::Checked(status) = &self.export_health {
            live.export_runtime_status = Some(status.clone());
        }
        let report = pica_workbench::plugin_doctor::run_plugin_doctor(
            &self.draft.plugins,
            cfg_ref,
            workspace_root,
            &approvals,
            &live,
            crate::i18n::current_locale(),
        );
        self.plugin_doctor_cache = Some(report);
    }

    /// Cached plugin doctor report for read-only rendering in `view()`.
    #[must_use]
    pub(crate) fn plugin_doctor_report(
        &self,
    ) -> Option<&pica_workbench::plugin_doctor::PluginDoctorReport> {
        self.plugin_doctor_cache.as_ref()
    }
}
