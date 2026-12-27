//! Discovery-time contract permission and UI-slot validation for [`ExternalPluginRuntime`].

use pica_settings::{DiscoveredExternalPlugin, ExternalPluginLoadIssue};
use pica_workbench::plugin_contract::validate_plugin_manifest_permissions;

use super::ExternalPluginRuntime;

impl ExternalPluginRuntime {
    /// Validates a discovered plugin's declared permissions and UI slots against
    /// `plugin-contract.json` before registering it into the runtime.
    pub(super) fn validate_and_register(
        &mut self,
        discovered: DiscoveredExternalPlugin,
        enabled: bool,
    ) -> bool {
        if let Err(violations) = validate_plugin_manifest_permissions(&discovered.manifest) {
            let id = discovered.manifest.id.clone();
            let reason = violations.join("; ");
            self.discovery_issues.push(ExternalPluginLoadIssue {
                path: discovered.manifest_path,
                source: discovered.source,
                reason: format!("plugin contract rejected '{id}': {reason}"),
            });
            return false;
        }
        self.register_discovered(discovered, enabled);
        true
    }

    /// Discovery-time validation errors including rejected plugin bundles.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn discovery_issues(&self) -> &[ExternalPluginLoadIssue] {
        &self.discovery_issues
    }
}
