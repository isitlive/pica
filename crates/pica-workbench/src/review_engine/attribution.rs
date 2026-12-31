//! Agent attribution normalization.
//!
//! Maps raw `--client`, environment fingerprints (`CLAUDECODE`, `CODEX_SANDBOX`,
//! `CURSOR_TRACE_ID`, `GEMINI_CLI`, `OPENCODE`, `AIDER_MODEL`), and MCP
//! `clientInfo.name` values into clean display labels and [`TaskActor`] origins.

use pica_mcp::{agent_from_env, agent_from_env_lookup};

use crate::tasks::TaskActor;

/// Normalizes a workspace-relative path for deterministic classification and sorting.
///
/// Converts backslashes to `/`, strips leading `./` or `/`, and collapses empty segments.
#[must_use]
pub fn normalize_workspace_path(raw: &str) -> String {
    let trimmed = raw.trim().replace('\\', "/");
    let mut parts = Vec::new();
    for segment in trimmed.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        parts.push(segment);
    }
    parts.join("/")
}

/// Maximum UTF-8 scalar count retained for a custom agent display name.
const MAX_DISPLAY_NAME_CHARS: usize = 64;

/// How an AI agent's identity was discovered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AgentSourceKind {
    /// Explicitly supplied via `--client` CLI flag or IPC metadata.
    ExplicitClient,
    /// Inferred from process environment variable fingerprints (`CLAUDECODE`, `CODEX_SANDBOX`, etc.).
    Environment,
    /// Supplied by MCP `initialize` `clientInfo.name`.
    McpClientInfo,
    /// Fallback when no explicit or inferred identity was available.
    #[default]
    Unknown,
}

impl AgentSourceKind {
    /// Stable lowercase identifier for serialization and diagnostics.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ExplicitClient => "explicit_client",
            Self::Environment => "environment",
            Self::McpClientInfo => "mcp_client_info",
            Self::Unknown => "unknown",
        }
    }
}

/// Normalized, UI-ready attribution for an external AI agent or CLI client.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AgentAttribution {
    /// Canonical lowercase slug identifier (e.g. `"claude-code"`, `"codex"`, `"cursor"`).
    pub id: String,
    /// Clean human-readable display label (e.g. `"Claude Code"`, `"Codex"`, `"Cursor"`).
    pub display_name: String,
    /// Discovery channel that produced this identity.
    pub source_kind: AgentSourceKind,
}

impl AgentAttribution {
    /// Fallback attribution used when no specific client name is available.
    #[must_use]
    pub fn unknown() -> Self {
        Self {
            id: "agent".to_owned(),
            display_name: "Agent".to_owned(),
            source_kind: AgentSourceKind::Unknown,
        }
    }

    /// Normalizes a raw client identifier (`--client`, env var name, or MCP
    /// `clientInfo.name`) into a canonical [`AgentAttribution`].
    #[must_use]
    pub fn normalize(raw: &str, source_kind: AgentSourceKind) -> Self {
        let sanitized = sanitize_display_name(raw);
        if sanitized.is_empty() || sanitized.eq_ignore_ascii_case("unknown") {
            return Self {
                id: "agent".to_owned(),
                display_name: "Agent".to_owned(),
                source_kind: AgentSourceKind::Unknown,
            };
        }
        if let Some((id, display_name)) = match_known_agent(&sanitized) {
            return Self {
                id: id.to_owned(),
                display_name: display_name.to_owned(),
                source_kind,
            };
        }
        let slug = slugify_agent_id(&sanitized);
        Self {
            id: slug,
            display_name: sanitized,
            source_kind,
        }
    }

    /// Normalizes an explicit `--client` value.
    #[must_use]
    pub fn from_client(raw: &str) -> Self {
        Self::normalize(raw, AgentSourceKind::ExplicitClient)
    }

    /// Normalizes an MCP `initialize` `clientInfo.name` value.
    #[must_use]
    pub fn from_mcp_client_info(name: &str) -> Self {
        Self::normalize(name, AgentSourceKind::McpClientInfo)
    }

    /// Infers attribution from the current process environment via [`pica_mcp::agent_from_env`].
    #[must_use]
    pub fn from_env() -> Option<Self> {
        agent_from_env().map(|name| Self::normalize(name, AgentSourceKind::Environment))
    }

    /// Pure, testable variant of [`Self::from_env`] accepting a custom lookup function.
    #[must_use]
    pub fn from_env_lookup<F>(lookup: F) -> Option<Self>
    where
        F: Fn(&str) -> Option<String>,
    {
        agent_from_env_lookup(lookup)
            .map(|name| Self::normalize(name, AgentSourceKind::Environment))
    }

    /// Resolves attribution in priority order: explicit `--client` -> MCP `clientInfo.name`
    /// -> process environment fingerprints -> `None`.
    #[must_use]
    pub fn resolve(explicit_client: Option<&str>, mcp_client_info: Option<&str>) -> Option<Self> {
        Self::resolve_with_env(explicit_client, mcp_client_info, |key| {
            std::env::var(key).ok()
        })
    }

    /// Pure variant of [`Self::resolve`] using a custom environment lookup.
    #[must_use]
    pub fn resolve_with_env<F>(
        explicit_client: Option<&str>,
        mcp_client_info: Option<&str>,
        lookup: F,
    ) -> Option<Self>
    where
        F: Fn(&str) -> Option<String>,
    {
        if let Some(raw) = explicit_client
            .map(sanitize_display_name)
            .filter(|name| !name.is_empty() && !name.eq_ignore_ascii_case("unknown"))
        {
            return Some(Self::normalize(&raw, AgentSourceKind::ExplicitClient));
        }
        if let Some(raw) = mcp_client_info
            .map(sanitize_display_name)
            .filter(|name| !name.is_empty() && !name.eq_ignore_ascii_case("unknown"))
        {
            return Some(Self::normalize(&raw, AgentSourceKind::McpClientInfo));
        }
        Self::from_env_lookup(lookup)
    }

    /// Converts this attribution into a [`TaskActor::Agent`] carrying the clean display label.
    #[must_use]
    pub fn to_task_actor(&self) -> TaskActor {
        TaskActor::Agent(Some(self.display_name.clone()))
    }
}

impl From<AgentAttribution> for TaskActor {
    fn from(attr: AgentAttribution) -> Self {
        Self::Agent(Some(attr.display_name))
    }
}

impl From<&AgentAttribution> for TaskActor {
    fn from(attr: &AgentAttribution) -> Self {
        attr.to_task_actor()
    }
}

fn match_known_agent(sanitized: &str) -> Option<(&'static str, &'static str)> {
    let key: String = sanitized
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    match key.as_str() {
        "claudecode" | "claude" | "anthropicclaudecode" | "claudedesktop" => {
            Some(("claude-code", "Claude Code"))
        }
        "codex" | "codexcli" | "codexsandbox" | "openaicodex" => Some(("codex", "Codex")),
        "cursor" | "cursoragent" | "cursoride" | "cursorcli" | "cursortraceid" => {
            Some(("cursor", "Cursor"))
        }
        "geminicli" | "gemini" | "googlegeminicli" => Some(("gemini-cli", "Gemini CLI")),
        "opencode" | "opencodecli" => Some(("opencode", "OpenCode")),
        "aider" | "aidercli" | "aidermodel" => Some(("aider", "Aider")),
        _ => None,
    }
}

fn sanitize_display_name(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_space = false;
    let mut count = 0_usize;
    for ch in raw.trim().chars() {
        if ch.is_control() {
            if !prev_space && !out.is_empty() && count < MAX_DISPLAY_NAME_CHARS {
                out.push(' ');
                prev_space = true;
                count += 1;
            }
            continue;
        }
        if ch.is_whitespace() {
            if !prev_space && !out.is_empty() && count < MAX_DISPLAY_NAME_CHARS {
                out.push(' ');
                prev_space = true;
                count += 1;
            }
            continue;
        }
        if count >= MAX_DISPLAY_NAME_CHARS {
            break;
        }
        out.push(ch);
        prev_space = false;
        count += 1;
    }
    out.trim_end().to_owned()
}

fn slugify_agent_id(display_name: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in display_name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "custom-agent".to_owned()
    } else {
        trimmed.to_owned()
    }
}
