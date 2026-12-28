//! Single-source plugin health diagnostics ("doctor") and human-readable
//! capability summaries shared by Pica desktop UI (`pica-ui`) and CLI
//! (`pica plugins doctor --json`).

use crate::i18n::try_translate;
use crate::plugin_contract::{permission_spec, requires_content_hash_trust};
use crate::plugin_host::{PluginHealthSeverity, PluginMetrics, PluginRuntimeStatus};
use crate::plugin_security::{
    ApprovalReason, ManifestPermissionRequest, PluginApprovalStore, TrustDecision, hash_plugin_dir,
};
use crate::plugins::{ContributionPoint, ids as plugin_ids};
use pica_export::RuntimeStatus;
use pica_settings::{
    ExternalPluginManifest, ExternalPluginSource, OFFICIAL_PLUGINS, PluginSettings,
    discover_external_plugins,
};
use std::collections::BTreeMap;
use std::path::Path;

#[cfg(test)]
#[path = "plugin_doctor_tests.rs"]
mod tests;

pub(super) fn translate(locale: &str, key: &str) -> String {
    try_translate(locale, key)
        .or_else(|| try_translate(crate::i18n::ENGLISH, key))
        .unwrap_or_else(|| key.to_owned())
}

/// High-level risk classification for a plugin capability or approval request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CapabilityRisk {
    /// Read-only document or workspace access.
    Low,
    /// Controlled in-editor transactional document edits or UI panels.
    Medium,
    /// Host filesystem, network, process execution, or secret proxy access.
    High,
}

impl CapabilityRisk {
    /// Stable lowercase slug for JSON output.
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    /// Localized display label key in `locales/ui.yml`.
    #[must_use]
    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Low => "plugins_runtime.risk_low",
            Self::Medium => "plugins_runtime.risk_medium",
            Self::High => "plugins_runtime.risk_high",
        }
    }
}

/// Human-readable description of one declared plugin permission token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapabilitySummary {
    /// Raw contract permission ID (e.g. `"net.http"`).
    pub permission_id: String,
    /// Human-readable localized summary replacing raw token jargon.
    pub summary: String,
    /// Risk tier (`low`, `medium`, `high`).
    pub risk: CapabilityRisk,
    /// Whether this permission is recognized by `plugin-contract.json`.
    pub known: bool,
}

/// Evaluates risk tier for a single contract permission identifier.
#[must_use]
pub fn permission_risk(permission_id: &str) -> CapabilityRisk {
    if requires_content_hash_trust(permission_id) {
        return CapabilityRisk::High;
    }
    match permission_id {
        "doc.write_tx" | "workspace.write" | "ui.panel" | "ui.command" => CapabilityRisk::Medium,
        _ => CapabilityRisk::Low,
    }
}

/// Returns a human-readable localized summary for a contract permission ID.
#[must_use]
pub fn describe_permission(permission_id: &str, locale: &str) -> CapabilitySummary {
    let known = permission_spec(permission_id).is_some();
    let risk = permission_risk(permission_id);
    let key = match permission_id {
        "doc.read" => Some("plugins_runtime.perm_doc_read"),
        "doc.write_tx" => Some("plugins_runtime.perm_doc_write_tx"),
        "workspace.read" => Some("plugins_runtime.perm_workspace_read"),
        "workspace.search" => Some("plugins_runtime.perm_workspace_search"),
        "ui.panel" => Some("plugins_runtime.perm_ui_panel"),
        "ui.command" => Some("plugins_runtime.perm_ui_command"),
        "ui.toast" => Some("plugins_runtime.perm_ui_toast"),
        "kv.storage" => Some("plugins_runtime.perm_kv_storage"),
        "diagnostics.register" => Some("plugins_runtime.perm_diagnostics_register"),
        "fs.read_dir" => Some("plugins_runtime.perm_fs_read_dir"),
        "fs.write_dir" => Some("plugins_runtime.perm_fs_write_dir"),
        "net.http" => Some("plugins_runtime.perm_net_http"),
        "process.exec" => Some("plugins_runtime.perm_process_exec"),
        "secrets.proxy" => Some("plugins_runtime.perm_secrets_proxy"),
        _ => None,
    };
    let summary = key.map_or_else(
        || {
            permission_spec(permission_id).map_or_else(
                || format!("Unknown capability ({permission_id})"),
                |spec| spec.description.to_owned(),
            )
        },
        |k| translate(locale, k),
    );
    CapabilitySummary {
        permission_id: permission_id.to_owned(),
        summary,
        risk,
        known,
    }
}

/// Computes the highest risk tier across a [`ManifestPermissionRequest`].
#[must_use]
pub fn request_risk_level(req: &ManifestPermissionRequest) -> CapabilityRisk {
    if req.requests_high_risk() {
        return CapabilityRisk::High;
    }
    req.permissions
        .iter()
        .map(|p| permission_risk(p))
        .max()
        .unwrap_or(CapabilityRisk::Low)
}

/// Normalized capability contribution category shared across UI and CLI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ContributionKind {
    /// Markdown lints / document diagnostics rules.
    Diagnostics,
    /// Document formatting engine.
    Formatter,
    /// Document or static-site export / publish pipeline.
    Export,
    /// Native sidebar or workbench UI panel.
    UiPanel,
    /// Custom block or inline syntax renderer.
    SyntaxRenderer,
    /// Command palette / menu actions.
    Command,
    /// Settings section or inline configuration card.
    Settings,
    /// External bridge / sync adapter.
    ExternalAdapter,
    /// Declarative snippets, templates, or presets (Layer 0 pack).
    PackAsset,
}

impl ContributionKind {
    /// Stable lowercase slug for JSON output.
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Diagnostics => "diagnostics",
            Self::Formatter => "formatter",
            Self::Export => "export",
            Self::UiPanel => "ui_panel",
            Self::SyntaxRenderer => "syntax_renderer",
            Self::Command => "command",
            Self::Settings => "settings",
            Self::ExternalAdapter => "external_adapter",
            Self::PackAsset => "pack_asset",
        }
    }

    /// Localized display label key in `locales/ui.yml`.
    #[must_use]
    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Diagnostics => "plugins_runtime.contrib_diagnostics",
            Self::Formatter => "plugins_runtime.contrib_formatter",
            Self::Export => "plugins_runtime.contrib_export",
            Self::UiPanel => "plugins_runtime.contrib_panel",
            Self::SyntaxRenderer => "plugins_runtime.contrib_renderer",
            Self::Command => "plugins_runtime.contrib_command",
            Self::Settings => "plugins_runtime.contrib_settings",
            Self::ExternalAdapter => "plugins_runtime.contrib_adapter",
            Self::PackAsset => "plugins_runtime.contrib_pack_asset",
        }
    }
}

/// Overall health verdict of one plugin entry or the entire doctor report.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DoctorHealth {
    /// Enabled and all checks pass.
    Healthy,
    /// Disabled by configuration (0 B runtime cost).
    Disabled,
    /// Enabled but has a non-fatal warning (needs approval, slow calls, missing optional binary).
    Warning,
    /// Broken manifest, circuit-breaker paused, state-graph violation, or missing required runtime.
    Error,
}

impl DoctorHealth {
    /// Stable lowercase slug for JSON output.
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Healthy => "healthy",
            Self::Disabled => "disabled",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

/// Trust / approval status of a plugin's high-risk capabilities.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DoctorTrustStatus {
    /// Plugin requires no high-risk content-hash approval.
    NotRequired,
    /// High-risk capabilities are approved for the current bundle SHA-256.
    Approved,
    /// First-time or expanded high-risk capabilities await user approval.
    NeedsApproval,
    /// Bundle SHA-256 changed after approval; prior high-risk grants are invalidated.
    HashChanged,
    /// Manifest requested an unknown or malformed permission/scope.
    Rejected,
}

impl DoctorTrustStatus {
    /// Stable lowercase slug for JSON output.
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::NotRequired => "not_required",
            Self::Approved => "approved",
            Self::NeedsApproval => "needs_approval",
            Self::HashChanged => "hash_changed",
            Self::Rejected => "rejected",
        }
    }

    /// Localized display label key in `locales/ui.yml`.
    #[must_use]
    pub const fn label_key(self) -> &'static str {
        match self {
            Self::NotRequired => "plugins_runtime.trust_not_required",
            Self::Approved => "plugins_runtime.trust_approved",
            Self::NeedsApproval => "plugins_runtime.trust_needs_approval",
            Self::HashChanged => "plugins_runtime.trust_hash_changed",
            Self::Rejected => "plugins_runtime.trust_rejected",
        }
    }
}

/// Optional live desktop runtime snapshot fed into [`run_plugin_doctor`].
#[derive(Clone, Debug, Default)]
pub struct LiveRuntimeSnapshot {
    /// Live metrics keyed by plugin ID (from `PluginHost` / `ExternalPluginRuntime`).
    pub metrics: BTreeMap<String, PluginMetrics>,
    /// Last recorded error string keyed by plugin ID.
    pub last_errors: BTreeMap<String, String>,
    /// Optional cached export runtime check (avoids blocking disk/binary probes in UI `view()`).
    pub export_runtime_status: Option<RuntimeStatus>,
    /// Whether live external tool probes (e.g. Pandoc/Typst check) should run synchronously.
    pub probe_external_runtimes: bool,
}

/// One diagnostic check finding attached to a plugin entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DoctorCheckFinding {
    /// Check category (`manifest`, `runtime`, `permission`, `circuit_breaker`).
    pub check: &'static str,
    /// Severity (`healthy`, `warning`, `error`).
    pub severity: DoctorHealth,
    /// Concise explanation.
    pub message: String,
}

/// Complete doctor entry for one plugin (official, Layer 0 pack, or external Layer 1/2).
#[derive(Clone, Debug, PartialEq)]
pub struct PluginDoctorEntry {
    /// Stable plugin identifier.
    pub id: String,
    /// Human-readable display name.
    pub name: String,
    /// Architecture tier (`official`, `layer1-external`, `layer2-external`).
    pub layer: String,
    /// Category or backend slug.
    pub category: String,
    /// Optional version string.
    pub version: Option<String>,
    /// Optional discovery source (`user` / `workspace`).
    pub source: Option<String>,
    /// Whether enabled in effective settings.
    pub enabled: bool,
    /// Unified contribution categories exposed by this plugin.
    pub contributions: Vec<ContributionKind>,
    /// Human-readable capability summaries (for external plugins).
    pub capabilities: Vec<CapabilitySummary>,
    /// Highest capability risk tier.
    pub risk: CapabilityRisk,
    /// Permission / trust gate state.
    pub trust_status: DoctorTrustStatus,
    /// Current verified SHA-256 content hash for external bundles, if computed.
    pub content_hash: Option<String>,
    /// Overall health verdict.
    pub health: DoctorHealth,
    /// Whether the 3-strike circuit breaker has paused this plugin.
    pub circuit_breaker_tripped: bool,
    /// Last recorded runtime error, if any.
    pub last_error: Option<String>,
    /// Average invocation latency in ms (when live metrics are available).
    pub avg_call_ms: Option<f64>,
    /// Resident memory bytes (`0` when dormant or disabled).
    pub memory_bytes: usize,
    /// Detailed per-check findings.
    pub checks: Vec<DoctorCheckFinding>,
}

/// Non-fatal discovery error for a malformed manifest/pack directory on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DoctorDiscoveryIssue {
    /// Layer (`external-plugin`).
    pub layer: &'static str,
    /// Discovery origin (`user`, `workspace`, or `pack`).
    pub source: &'static str,
    /// Path to offending manifest or directory.
    pub path: String,
    /// Failure description.
    pub reason: String,
}

/// Aggregate counts across all inspected plugins.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DoctorSummaryCounts {
    /// Total discovered plugins across all layers.
    pub total: usize,
    /// Number of enabled plugins.
    pub enabled: usize,
    /// Number of healthy enabled plugins.
    pub healthy: usize,
    /// Number of disabled plugins.
    pub disabled: usize,
    /// Number of plugins with warnings.
    pub warnings: usize,
    /// Number of plugins with errors.
    pub errors: usize,
    /// Number of broken manifests/packs that failed discovery.
    pub discovery_issues: usize,
}

/// Complete plugin doctor report shared by CLI and desktop UI.
#[derive(Clone, Debug, PartialEq)]
pub struct PluginDoctorReport {
    /// Aggregate summary counts.
    pub summary: DoctorSummaryCounts,
    /// Per-plugin inspection entries (official -> Layer 0 -> external).
    pub plugins: Vec<PluginDoctorEntry>,
    /// Broken manifest/pack directories rejected during static discovery.
    pub discovery_issues: Vec<DoctorDiscoveryIssue>,
}

/// Maps official plugin ID + [`ContributionPoint`] descriptors onto the unified
/// [`ContributionKind`] capability table.
#[must_use]
pub fn map_official_contributions(
    plugin_id: &str,
    points: &[ContributionPoint],
) -> Vec<ContributionKind> {
    let mut out = Vec::new();
    let mut push_unique = |kind: ContributionKind| {
        if !out.contains(&kind) {
            out.push(kind);
        }
    };
    if plugin_id == plugin_ids::SITE_PUBLISHING {
        push_unique(ContributionKind::Export);
    }
    for point in points {
        match point {
            ContributionPoint::DocumentAnalyzer => push_unique(ContributionKind::Diagnostics),
            ContributionPoint::SidebarPanel => push_unique(ContributionKind::UiPanel),
            ContributionPoint::FencedBlockRenderer => push_unique(ContributionKind::SyntaxRenderer),
            ContributionPoint::CommandPalette | ContributionPoint::Menu => {
                push_unique(ContributionKind::Command);
            }
            ContributionPoint::SettingsSection => push_unique(ContributionKind::Settings),
            ContributionPoint::ExternalAdapter => push_unique(ContributionKind::ExternalAdapter),
        }
    }
    out
}

/// Maps an external plugin manifest's slots, commands, and languages onto
/// [`ContributionKind`] values.
#[must_use]
pub fn map_external_contributions(manifest: &ExternalPluginManifest) -> Vec<ContributionKind> {
    let mut out = Vec::new();
    let mut push_unique = |kind: ContributionKind| {
        if !out.contains(&kind) {
            out.push(kind);
        }
    };
    if manifest.has_panel_slot() {
        push_unique(ContributionKind::UiPanel);
    }
    if !manifest.commands.is_empty() || manifest.slots.iter().any(|s| s == "command.palette") {
        push_unique(ContributionKind::Command);
    }
    if !manifest.fenced_languages.is_empty() {
        push_unique(ContributionKind::SyntaxRenderer);
    }
    if !manifest.diagnostic_rules.is_empty()
        || manifest.slots.iter().any(|s| s.contains("diagnostic"))
    {
        push_unique(ContributionKind::Diagnostics);
    }
    if manifest.slots.iter().any(|s| s.contains("format")) {
        push_unique(ContributionKind::Formatter);
    }
    if manifest.slots.iter().any(|s| s.contains("export")) {
        push_unique(ContributionKind::Export);
    }
    if manifest.layer == 2 {
        push_unique(ContributionKind::ExternalAdapter);
    }
    out
}

// ── inspect.rs ─────────────────────────────────────────────────────────────────
// Core inspection runner for [`super::PluginDoctorReport`].

/// Runs the canonical single-source plugin doctor inspection.
#[must_use]
pub fn run_plugin_doctor(
    settings: &PluginSettings,
    config_dir: Option<&Path>,
    workspace_root: Option<&Path>,
    approvals: &PluginApprovalStore,
    live: &LiveRuntimeSnapshot,
    locale: &str,
) -> PluginDoctorReport {
    let mut entries = Vec::new();
    let mut discovery_issues = Vec::new();

    // 1. Official bundled plugins (6 canonical entries).
    for desc in OFFICIAL_PLUGINS {
        let enabled = desc.enabled(settings);
        let contributions = map_official_contributions(desc.id, desc.contributions);
        let checks = vec![DoctorCheckFinding {
            check: "manifest",
            severity: DoctorHealth::Healthy,
            message: "bundled official catalog descriptor valid".to_owned(),
        }];
        let health = if enabled {
            DoctorHealth::Healthy
        } else {
            DoctorHealth::Disabled
        };

        entries.push(PluginDoctorEntry {
            id: desc.id.to_owned(),
            name: translate(locale, desc.title_key),
            layer: "official".to_owned(),
            category: desc.category.slug().to_owned(),
            version: None,
            source: None,
            enabled,
            contributions,
            capabilities: Vec::new(),
            risk: CapabilityRisk::Low,
            trust_status: DoctorTrustStatus::NotRequired,
            content_hash: None,
            health,
            circuit_breaker_tripped: false,
            last_error: None,
            avg_call_ms: None,
            memory_bytes: 0,
            checks,
        });
    }

    // 2. External Layer 1/2 plugins (`plugin.toml`).
    let external = discover_external_plugins(config_dir, workspace_root);
    for issue in external.issues {
        discovery_issues.push(DoctorDiscoveryIssue {
            layer: "external-plugin",
            source: issue.source.slug(),
            path: issue.path.display().to_string(),
            reason: issue.reason,
        });
    }
    for item in external.plugins {
        let m = &item.manifest;
        let enabled = settings.explicit_enabled(&m.id).unwrap_or(false);
        entries.push(inspect_external_plugin(
            m,
            item.source,
            &item.root_dir,
            &item.entry_path,
            enabled,
            approvals,
            live,
            locale,
        ));
    }

    let mut summary = DoctorSummaryCounts {
        total: entries.len(),
        discovery_issues: discovery_issues.len(),
        ..DoctorSummaryCounts::default()
    };
    for e in &entries {
        if e.enabled {
            summary.enabled += 1;
        }
        match e.health {
            DoctorHealth::Healthy => summary.healthy += 1,
            DoctorHealth::Disabled => summary.disabled += 1,
            DoctorHealth::Warning => summary.warnings += 1,
            DoctorHealth::Error => summary.errors += 1,
        }
    }

    PluginDoctorReport {
        summary,
        plugins: entries,
        discovery_issues,
    }
}

#[allow(clippy::too_many_arguments)]
fn inspect_external_plugin(
    manifest: &ExternalPluginManifest,
    source: ExternalPluginSource,
    root_dir: &Path,
    entry_path: &Path,
    enabled: bool,
    approvals: &PluginApprovalStore,
    live: &LiveRuntimeSnapshot,
    locale: &str,
) -> PluginDoctorEntry {
    let mut checks = Vec::new();
    let mut worst = if enabled {
        DoctorHealth::Healthy
    } else {
        DoctorHealth::Disabled
    };
    let mut escalate = |sev: DoctorHealth| {
        if !enabled {
            if sev == DoctorHealth::Error {
                worst = DoctorHealth::Error;
            }
            return;
        }
        match (worst, sev) {
            (_, DoctorHealth::Error) => worst = DoctorHealth::Error,
            (DoctorHealth::Healthy | DoctorHealth::Disabled, DoctorHealth::Warning) => {
                worst = DoctorHealth::Warning;
            }
            _ => {}
        }
    };

    if entry_path.is_file() {
        checks.push(DoctorCheckFinding {
            check: "manifest",
            severity: DoctorHealth::Healthy,
            message: format!("manifest valid; entry '{}'", manifest.entry),
        });
    } else {
        escalate(DoctorHealth::Error);
        checks.push(DoctorCheckFinding {
            check: "manifest",
            severity: DoctorHealth::Error,
            message: format!("entry script '{}' missing", manifest.entry),
        });
    }

    if manifest.backend == "psychoscript" {
        checks.push(DoctorCheckFinding {
            check: "runtime",
            severity: DoctorHealth::Healthy,
            message: "psychoscript sandbox runtime available".to_owned(),
        });
    } else {
        escalate(DoctorHealth::Warning);
        checks.push(DoctorCheckFinding {
            check: "runtime",
            severity: DoctorHealth::Warning,
            message: format!("backend '{}' is not active in this build", manifest.backend),
        });
    }

    let req = ManifestPermissionRequest::from_external_manifest(manifest);
    let risk = request_risk_level(&req);
    let capabilities: Vec<CapabilitySummary> = manifest
        .permissions
        .iter()
        .map(|p| describe_permission(p, locale))
        .collect();
    for cap in &capabilities {
        if !cap.known {
            escalate(DoctorHealth::Error);
            checks.push(DoctorCheckFinding {
                check: "permission",
                severity: DoctorHealth::Error,
                message: format!("unknown contract permission '{}'", cap.permission_id),
            });
        }
    }

    let content_hash = hash_plugin_dir(root_dir).ok();
    let trust_status = if !req.requests_high_risk() {
        DoctorTrustStatus::NotRequired
    } else if let Some(ref hash) = content_hash {
        match approvals.evaluate_trust(&manifest.id, &req, hash) {
            TrustDecision::Allowed => {
                checks.push(DoctorCheckFinding {
                    check: "permission",
                    severity: DoctorHealth::Healthy,
                    message: "high-risk permissions approved for current SHA-256".to_owned(),
                });
                DoctorTrustStatus::Approved
            }
            TrustDecision::NeedsApproval {
                reason: ApprovalReason::ContentHashChanged,
                ..
            } => {
                escalate(DoctorHealth::Warning);
                checks.push(DoctorCheckFinding {
                    check: "permission",
                    severity: DoctorHealth::Warning,
                    message: "bundle SHA-256 changed since prior approval; re-approval required"
                        .to_owned(),
                });
                DoctorTrustStatus::HashChanged
            }
            TrustDecision::NeedsApproval { .. } => {
                escalate(DoctorHealth::Warning);
                checks.push(DoctorCheckFinding {
                    check: "permission",
                    severity: DoctorHealth::Warning,
                    message: "high-risk permissions await user approval".to_owned(),
                });
                DoctorTrustStatus::NeedsApproval
            }
            TrustDecision::Rejected { reason } => {
                escalate(DoctorHealth::Error);
                checks.push(DoctorCheckFinding {
                    check: "permission",
                    severity: DoctorHealth::Error,
                    message: format!("permission request rejected: {reason}"),
                });
                DoctorTrustStatus::Rejected
            }
        }
    } else {
        escalate(DoctorHealth::Error);
        checks.push(DoctorCheckFinding {
            check: "permission",
            severity: DoctorHealth::Error,
            message: "failed computing plugin bundle SHA-256".to_owned(),
        });
        DoctorTrustStatus::Rejected
    };

    let mut circuit_breaker_tripped = false;
    let mut last_error = live.last_errors.get(&manifest.id).cloned();
    let mut avg_call_ms = None;
    let mut memory_bytes = 0usize;
    if let Some(metrics) = live.metrics.get(&manifest.id) {
        memory_bytes = metrics.memory_bytes;
        if metrics.call_count > 0 {
            avg_call_ms = Some(metrics.avg_call_ms);
        }
        if let PluginRuntimeStatus::Paused { reason } = &metrics.status {
            circuit_breaker_tripped = true;
            if last_error.is_none() {
                last_error = Some(reason.clone());
            }
            escalate(DoctorHealth::Error);
            checks.push(DoctorCheckFinding {
                check: "circuit_breaker",
                severity: DoctorHealth::Error,
                message: format!("paused by 3-strike circuit breaker: {reason}"),
            });
        } else if metrics.health() == PluginHealthSeverity::Warning {
            escalate(DoctorHealth::Warning);
            checks.push(DoctorCheckFinding {
                check: "circuit_breaker",
                severity: DoctorHealth::Warning,
                message: format!(
                    "slow calls or timeouts observed (avg {:.1} ms, timeouts {})",
                    metrics.avg_call_ms, metrics.timeout_count
                ),
            });
        } else {
            checks.push(DoctorCheckFinding {
                check: "circuit_breaker",
                severity: DoctorHealth::Healthy,
                message: "circuit breaker closed (0 consecutive failures)".to_owned(),
            });
        }
    } else {
        checks.push(DoctorCheckFinding {
            check: "circuit_breaker",
            severity: DoctorHealth::Healthy,
            message: "dormant · 0 B resident memory".to_owned(),
        });
    }

    if let Some(ref err) = last_error
        && !circuit_breaker_tripped
    {
        escalate(DoctorHealth::Warning);
        checks.push(DoctorCheckFinding {
            check: "runtime",
            severity: DoctorHealth::Warning,
            message: format!("last error: {err}"),
        });
    }

    PluginDoctorEntry {
        id: manifest.id.clone(),
        name: manifest.name.clone(),
        layer: format!("layer{}-external", manifest.layer),
        category: manifest.backend.clone(),
        version: Some(manifest.version.clone()),
        source: Some(source.slug().to_owned()),
        enabled,
        contributions: map_external_contributions(manifest),
        capabilities,
        risk,
        trust_status,
        content_hash,
        health: worst,
        circuit_breaker_tripped,
        last_error,
        avg_call_ms,
        memory_bytes,
        checks,
    }
}
