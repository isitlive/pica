//! Headless review intelligence: Agent identity normalization (`TaskActor`).

/// Agent identity normalization.
pub mod attribution;

pub use attribution::{AgentAttribution, AgentSourceKind, normalize_workspace_path};
