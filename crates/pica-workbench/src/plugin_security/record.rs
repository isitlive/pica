use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::{PluginSecurityError, normalize_domain, validate_secret_name, validate_sha256_hex};
use crate::plugin_contract::{permission_spec, requires_content_hash_trust};

/// Capabilities *requested* by a plugin's `plugin.toml` manifest.
///
/// Separate from [`PluginApprovalRecord`]: declaring a capability here NEVER
/// grants it automatically.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ManifestPermissionRequest {
    /// Requested permission IDs from `plugin-contract.json`.
    pub permissions: Vec<String>,
    /// Requested local filesystem directories (`fs.read_dir` / `fs.write_dir`).
    pub allowed_dirs: Vec<String>,
    /// Requested outbound HTTPS hostnames (`net.http` / `secrets.proxy`).
    pub allowed_domains: Vec<String>,
    /// Requested direct external binary names/paths (`process.exec`).
    pub allowed_commands: Vec<String>,
    /// Requested secret slot names for `{{secret:name}}` injection.
    pub requested_secrets: Vec<String>,
}

impl ManifestPermissionRequest {
    /// Builds a permission request directly from a discovered external plugin manifest.
    #[must_use]
    pub fn from_external_manifest(manifest: &pica_settings::ExternalPluginManifest) -> Self {
        Self {
            permissions: manifest.permissions.clone(),
            allowed_dirs: manifest.allowed_dirs.clone(),
            allowed_domains: manifest.allowed_domains.clone(),
            allowed_commands: manifest.allowed_commands.clone(),
            requested_secrets: manifest.secrets.clone(),
        }
    }

    /// Whether this manifest requests any high-risk capability requiring
    /// content-hash-bound trust verification.
    #[must_use]
    pub fn requests_high_risk(&self) -> bool {
        !self.allowed_dirs.is_empty()
            || !self.allowed_domains.is_empty()
            || !self.allowed_commands.is_empty()
            || !self.requested_secrets.is_empty()
            || self
                .permissions
                .iter()
                .any(|perm| requires_content_hash_trust(perm))
    }
}

/// Persisted local user approval for one plugin, binding high-risk scopes to
/// the exact SHA-256 content hash of the approved script/bundle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginApprovalRecord {
    /// Stable plugin identifier.
    pub plugin_id: String,
    /// Exact lowercase 64-char SHA-256 hex digest of the approved bundle.
    pub approved_content_hash: String,
    /// Approved permission IDs.
    pub approved_permissions: BTreeSet<String>,
    /// Approved canonical/normalized filesystem directory prefixes.
    pub approved_dirs: BTreeSet<String>,
    /// Approved lowercase HTTPS domain allowlist.
    pub approved_domains: BTreeSet<String>,
    /// Approved external command names/paths.
    pub approved_commands: BTreeSet<String>,
    /// Approved secret slot names eligible for `{{secret:name}}` injection.
    pub approved_secrets: BTreeSet<String>,
    /// Unix epoch timestamp (seconds) when the user granted approval.
    pub approved_at_epoch_secs: u64,
}

impl PluginApprovalRecord {
    /// Creates an approval record from a manifest request and verified content hash.
    #[must_use]
    pub fn from_request(
        plugin_id: impl Into<String>,
        content_hash: impl Into<String>,
        request: &ManifestPermissionRequest,
        approved_at_epoch_secs: u64,
    ) -> Self {
        Self {
            plugin_id: plugin_id.into(),
            approved_content_hash: content_hash.into().to_ascii_lowercase(),
            approved_permissions: request.permissions.iter().cloned().collect(),
            approved_dirs: request.allowed_dirs.iter().cloned().collect(),
            approved_domains: request
                .allowed_domains
                .iter()
                .map(|d| normalize_domain(d).unwrap_or_else(|_| d.to_ascii_lowercase()))
                .collect(),
            approved_commands: request.allowed_commands.iter().cloned().collect(),
            approved_secrets: request.requested_secrets.iter().cloned().collect(),
            approved_at_epoch_secs,
        }
    }

    pub(super) fn validate(&self) -> Result<(), PluginSecurityError> {
        if self.plugin_id.trim().is_empty() {
            return Err(PluginSecurityError::InvalidField {
                field: "plugin_id",
                reason: "plugin_id must not be empty".to_owned(),
            });
        }
        validate_sha256_hex(&self.approved_content_hash)?;
        for perm in &self.approved_permissions {
            if permission_spec(perm).is_none() {
                return Err(PluginSecurityError::UnknownPermission {
                    permission: perm.clone(),
                });
            }
        }
        for domain in &self.approved_domains {
            let _ = normalize_domain(domain)?;
        }
        for secret in &self.approved_secrets {
            validate_secret_name(secret)?;
        }
        Ok(())
    }

    pub(super) fn to_stored(&self) -> StoredApprovalRecord {
        StoredApprovalRecord {
            approved_content_hash: self.approved_content_hash.clone(),
            approved_permissions: self.approved_permissions.clone(),
            approved_dirs: self.approved_dirs.clone(),
            approved_domains: self.approved_domains.clone(),
            approved_commands: self.approved_commands.clone(),
            approved_secrets: self.approved_secrets.clone(),
            approved_at_epoch_secs: self.approved_at_epoch_secs,
        }
    }

    pub(super) fn from_stored(
        plugin_id: String,
        stored: StoredApprovalRecord,
    ) -> Result<Self, PluginSecurityError> {
        let record = Self {
            plugin_id,
            approved_content_hash: stored.approved_content_hash.to_ascii_lowercase(),
            approved_permissions: stored.approved_permissions,
            approved_dirs: stored.approved_dirs,
            approved_domains: stored.approved_domains,
            approved_commands: stored.approved_commands,
            approved_secrets: stored.approved_secrets,
            approved_at_epoch_secs: stored.approved_at_epoch_secs,
        };
        record.validate()?;
        Ok(record)
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct StoredApprovalRecord {
    pub(super) approved_content_hash: String,
    #[serde(default)]
    pub(super) approved_permissions: BTreeSet<String>,
    #[serde(default)]
    pub(super) approved_dirs: BTreeSet<String>,
    #[serde(default)]
    pub(super) approved_domains: BTreeSet<String>,
    #[serde(default)]
    pub(super) approved_commands: BTreeSet<String>,
    #[serde(default)]
    pub(super) approved_secrets: BTreeSet<String>,
    #[serde(default)]
    pub(super) approved_at_epoch_secs: u64,
}

/// Why user approval is required before executing a plugin with its requested scopes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApprovalReason {
    /// Plugin has never been approved locally.
    NotYetApproved,
    /// Plugin script/bundle SHA-256 changed, invalidating prior high-risk grants.
    ContentHashChanged,
    /// Manifest requested capabilities beyond the previously approved record.
    ScopeExpanded,
}

/// Outcome of evaluating a plugin's manifest request against local approvals
/// and the current verified bundle SHA-256 hash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrustDecision {
    /// All requested scopes are covered by a valid local approval.
    Allowed,
    /// Execution must pause until the user approves the listed scopes.
    NeedsApproval {
        /// Why approval is needed.
        reason: ApprovalReason,
        /// Unapproved or invalidated permissions.
        missing_permissions: Vec<String>,
        /// Unapproved or invalidated HTTPS domains.
        missing_domains: Vec<String>,
        /// Unapproved or invalidated filesystem directories.
        missing_dirs: Vec<String>,
        /// Unapproved or invalidated external commands.
        missing_commands: Vec<String>,
        /// Unapproved or invalidated secret slot names.
        missing_secrets: Vec<String>,
        /// Host-verified SHA-256 hash of the current plugin bundle.
        current_content_hash: String,
        /// Previously approved SHA-256 hash, if any.
        approved_content_hash: Option<String>,
    },
    /// Manifest requested an unknown or malformed capability (cannot be approved).
    Rejected {
        /// Reason for rejection.
        reason: String,
    },
}
