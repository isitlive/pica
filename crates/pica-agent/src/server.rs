//! The Pica semantic command engine: in-process command dispatch and
//! unified human-in-the-loop review API (#730).

use std::sync::Arc;

use pica_export::ExportEnvironment;
use pica_workspace::WorkspaceSession;
use serde_json::Value;

use crate::cache::DocumentCache;
use crate::error::{AgentError, ToolFailure};
use crate::gate::DocGate;
use crate::proposal::{PendingAgentProposal, ProposalId, ProposalOutcome, ProposalStore};
use crate::revision::{RevisionLedger, RevisionToken};
use crate::tools;

/// Whether and how agent writes take effect (#730).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WriteMode {
    /// All write tools are refused.
    ReadOnly,
    /// Text edits apply into live memory drafts for inline Accept/Discard review;
    /// file operations (create / rename / export) wait for explicit Allow/Deny.
    #[default]
    Review,
    /// All writes are applied and saved immediately without review prompts.
    Auto,
}

impl WriteMode {
    /// The mode's canonical name in configuration and responses.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::Review => "review",
            Self::Auto => "auto",
        }
    }

    /// Parses a write mode name in kebab-case or snake_case.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "read-only" | "read_only" => Some(Self::ReadOnly),
            "review" => Some(Self::Review),
            "auto" => Some(Self::Auto),
            _ => None,
        }
    }
}

/// Default response size budget for capped command/batch outputs (40,000 chars).
pub const DEFAULT_MAX_RESPONSE_CHARS: usize = 40_000;

/// Server configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServerConfig {
    /// The write policy.
    pub mode: WriteMode,
    /// How many pending file operations may wait for approval at once (default 256).
    pub max_pending_proposals: usize,
    /// The most text one tool call may carry, summed over all its text arguments (default 8 MiB).
    pub max_payload_bytes: usize,
    /// How many documents opened by the server may stay open (default 64).
    pub max_cached_documents: usize,
    /// Maximum characters in one capped command or batch response (default 40,000).
    pub max_response_chars: usize,
    /// When `true`, `WriteMode::Auto` commits edits to the live in-memory buffer
    /// and leaves disk persistence to the host's asynchronous `SaveFlow`.
    pub defer_auto_apply_save: bool,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            mode: WriteMode::default(),
            max_pending_proposals: 256,
            max_payload_bytes: 8 << 20,
            max_cached_documents: 64,
            max_response_chars: DEFAULT_MAX_RESPONSE_CHARS,
            defer_auto_apply_save: false,
        }
    }
}

/// A headless semantic command engine over one workspace.
pub struct AgentServer {
    pub(crate) workspace: WorkspaceSession,
    pub(crate) config: ServerConfig,
    pub(crate) live: bool,
    pub(crate) editor_context: Option<Value>,
    pub(crate) pending_reveal: Option<crate::live::RevealRequest>,
    pub(crate) proposals: ProposalStore,
    /// Actual Agent commits waiting for the desktop foreground to process.
    pub(crate) agent_changes: Vec<crate::AgentChange>,
    pub(crate) ledger: RevisionLedger,
    pub(crate) cache: DocumentCache,
    /// Lazily initialized on first `doc_export` so non-export sessions never
    /// probe the filesystem for `export-runtime`.
    pub(crate) export: Option<Arc<dyn ExportEnvironment>>,
}

impl AgentServer {
    /// Creates a server over `workspace`.
    #[must_use]
    pub fn new(workspace: WorkspaceSession, config: ServerConfig) -> Self {
        Self {
            workspace,
            config,
            live: false,
            editor_context: None,
            pending_reveal: None,
            proposals: ProposalStore::new(config.max_pending_proposals),
            agent_changes: Vec::new(),
            ledger: RevisionLedger::default(),
            cache: DocumentCache::default(),
            export: None,
        }
    }

    /// Replaces the machine `doc_export` runs on (test seam).
    #[doc(hidden)]
    pub fn set_export_environment(&mut self, environment: Arc<dyn ExportEnvironment>) {
        self.export = Some(environment);
    }

    /// Opens `path` through the document gate and returns its current
    /// [`RevisionToken`] without building a `BlockIndex` or serializing text.
    ///
    /// # Errors
    ///
    /// Returns [`ToolFailure`] on sandbox, not-found, decode, or disk-conflict errors.
    pub fn current_revision_token(&mut self, path: &str) -> Result<RevisionToken, ToolFailure> {
        let mut gate = DocGate::new(
            &mut self.workspace,
            &mut self.ledger,
            &mut self.cache,
            &mut self.export,
        );
        let opened = gate.open(path)?;
        Ok(opened.revision)
    }

    /// The workspace.
    #[must_use]
    pub fn workspace(&self) -> &WorkspaceSession {
        &self.workspace
    }

    /// The workspace, mutably.
    pub fn workspace_mut(&mut self) -> &mut WorkspaceSession {
        &mut self.workspace
    }

    /// The write mode.
    #[must_use]
    pub fn mode(&self) -> WriteMode {
        self.config.mode
    }

    /// Replaces the write policy for every current and future Live client.
    pub fn set_mode(&mut self, mode: WriteMode) {
        self.config.mode = mode;
    }

    /// Takes actual Agent commits since the previous desktop broadcast.
    pub fn take_agent_changes(&mut self) -> Vec<crate::AgentChange> {
        std::mem::take(&mut self.agent_changes)
    }

    /// Runs a registered tool inside a freshly constructed [`crate::tools::ToolContext`].
    pub(crate) fn run_tool_in_context(
        &mut self,
        tool_index: usize,
        effective_mode: WriteMode,
        effective_client: &str,
        arguments: Value,
        dry_run_override: bool,
    ) -> Result<Value, crate::error::ToolError> {
        let mut agent_changes = Vec::new();
        let mut context = crate::tools::ToolContext {
            gate: DocGate::new(
                &mut self.workspace,
                &mut self.ledger,
                &mut self.cache,
                &mut self.export,
            ),
            mode: effective_mode,
            client: effective_client,
            proposals: &mut self.proposals,
            agent_changes: &mut agent_changes,
            max_payload_bytes: self.config.max_payload_bytes,
            editor_context: &self.editor_context,
            pending_reveal: &mut self.pending_reveal,
            dry_run: dry_run_override,
            defer_auto_apply_save: self.config.defer_auto_apply_save,
        };
        let res = crate::tools::run(tools::registry()[tool_index], &mut context, arguments);
        self.record_agent_changes(agent_changes);
        self.tidy();
        res
    }

    /// Retains only real, non-noop Agent transactions for a Live desktop.
    pub(crate) fn record_agent_changes(&mut self, changes: Vec<crate::AgentChange>) {
        if self.live {
            self.agent_changes.extend(
                changes
                    .into_iter()
                    .filter(|change| change.client().is_some() && !change.edits.is_empty()),
            );
        }
    }

    /// Pending file operations awaiting Allow / Deny, oldest first.
    pub fn proposals(&self) -> impl Iterator<Item = &PendingAgentProposal> + '_ {
        self.proposals.iter()
    }

    /// Looks up one pending file operation by id.
    #[must_use]
    pub fn proposal(&self, id: ProposalId) -> Option<&PendingAgentProposal> {
        self.proposals.get(id)
    }

    /// Changes whenever a pending file operation is added or resolved.
    #[must_use]
    pub fn review_generation(&self) -> u64 {
        self.proposals.generation()
    }

    /// Executes a pending file operation after the user clicks Allow.
    ///
    /// # Errors
    ///
    /// Returns [`AgentError::ProposalNotFound`] or the underlying gate/I/O error.
    pub fn accept_proposal(&mut self, id: ProposalId) -> Result<ProposalOutcome, AgentError> {
        let mut gate = DocGate::new(
            &mut self.workspace,
            &mut self.ledger,
            &mut self.cache,
            &mut self.export,
        );
        let mut changes = Vec::new();
        let result = self.proposals.accept(&mut gate, id, &mut changes);
        self.record_agent_changes(changes);
        self.tidy();
        result
    }

    /// Discards a pending file operation after the user clicks Deny.
    ///
    /// # Errors
    ///
    /// Returns [`AgentError::ProposalNotFound`].
    pub fn reject_proposal(&mut self, id: ProposalId) -> Result<(), AgentError> {
        let result = self.proposals.reject(id);
        self.tidy();
        result
    }
}
