//! Pure headless CLI and Desktop semantic command engine for Pica.
//!
//! Executes workspace read/write commands in-process through
//! [`McpServer::execute_command`] and transactional [`McpServer::execute_batch`]
//! over a single canonical `WorkspaceSession` / `Rope` and lossless CST.
//!
//! Every write passes one gate that enforces [`WriteMode`] (`read-only`,
//! `review`, `auto`), optimistic `expected_revision` and CST block-fingerprint
//! (`#path~4char` / `STALE_REF`) checks, inline draft edits ([`AgentChange`]),
//! and pending file operations ([`PendingAgentProposal`]).
//!
//! This crate must never depend on `gpui` or `rune`.

mod activity;
mod cache;
mod clock;
mod command_docs;
mod convert;
mod error;
mod gate;
mod identity;
mod live;
mod methods;
mod policy;
mod proposal;
mod response_cap;
mod revision;
mod sections;
mod server;
mod splice;
mod tools;
pub mod verify_support;
mod views;
mod warm_workspace;

pub use activity::{AgentChange, AgentEditRange};
pub use command_docs::command_catalog_json;
pub use error::{ErrorCode, McpError, ToolFailure};
pub use identity::{
    AGENT_ENV_FINGERPRINTS, agent_from_env, agent_from_env_lookup, resolve_client_identity,
    resolve_client_identity_with,
};
pub use live::{ExportApprovalJob, ExportApprovalResult, RevealRequest};
pub use methods::BatchOperation;
pub use proposal::{
    ExportAction, PendingAgentProposal, ProposalAction, ProposalId, ProposalOutcome,
    RenameUpdateOutcome,
};
pub use revision::RevisionToken;
pub use sections::{Section, sections};
pub use server::{DEFAULT_MAX_RESPONSE_CHARS, McpServer, ServerConfig, WriteMode};
pub use tools::workspace_search_structured::{ParsedSearchDoc, search_structured_in_memory};
pub use warm_workspace::{
    MAX_WARM_BYTES, MAX_WARM_DOCS, WarmWorkspace, WarmWorkspaceEvent, is_write_command,
};
