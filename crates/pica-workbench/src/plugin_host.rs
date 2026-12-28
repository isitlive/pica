//! Shared Layer 1 plugin document snapshot, lifecycle/telemetry types, and
//! transactional edit batches.

use crate::plugin_contract::DORMANT_QUEUE_MAX_BYTES;
pub use crate::plugin_json::{
    PayloadBudget, PayloadBudgetError, PayloadStats, validate_default_payload_budget,
    validate_payload_budget,
};
use pica_buffer::{
    BufferOffset, Revision, Rope, SelectionSet, TextEdit, Transaction, TransactionOrigin,
    UndoPolicy,
};
use std::collections::VecDeque;
use std::sync::Arc;

/// Target upper bound for normal plugin cold load time (milliseconds).
pub const TARGET_LOAD_MS: f64 = 20.0;
/// Single-call warning threshold (milliseconds); calls above this are flagged.
pub const CALL_WARNING_MS: f64 = 100.0;

// ── backend.rs ─────────────────────────────────────────────────────────────────

/// Execution backend category powering a Layer 1/2 sandbox plugin.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PluginBackendKind {
    /// Native Rust backend adapter (primarily for host integrations and tests).
    Builtin,
    /// Pure-Rust `rune-psychoscript` JS/TS runtime (zero `unsafe`).
    Psychoscript,
    /// Reserved pure-Rust `wasmi` interpreter ABI slot (zero `unsafe`, zero Wasmtime JIT).
    Wasmi,
}

impl PluginBackendKind {
    /// Stable lowercase backend slug matching `plugin-contract.json`.
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Builtin => "builtin",
            Self::Psychoscript => "psychoscript",
            Self::Wasmi => "wasmi",
        }
    }
}

/// Dormant-first lifecycle state of a registered plugin backend (Issue #502).
///
/// External plugins register statically from `plugin.toml` in [`Self::Dormant`]
/// with zero VM memory/CPU overhead, wake lazily into [`Self::Active`] on first
/// trigger, and return to [`Self::IdleReclaimed`] when reclaimed after inactivity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DormantLifecycleState {
    /// Registered statically; zero VM/worker memory allocated until first trigger.
    Dormant,
    /// Worker and runtime backend are warm and serving requests.
    Active,
    /// Previously active backend reclaimed after idle timeout; wakes lazily on next call.
    IdleReclaimed,
    /// Disabled by user; all memory and queued events released.
    Disabled,
    /// Circuit-broken after consecutive timeouts or failures.
    Paused {
        /// Auto-pause reason.
        reason: String,
    },
}

/// One event buffered while a plugin backend is dormant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueuedPluginEvent {
    /// Event identifier matching `plugin-contract.json` (`events`).
    pub event: String,
    /// JSON-encoded event payload.
    pub payload_json: String,
}

/// Bounded non-reactive FIFO event queue for dormant plugins (capped at
/// [`DORMANT_QUEUE_MAX_BYTES`] = 64 KiB). Uses plain `VecDeque` so UI hosts can
/// wrap it in `RefCell` without triggering spurious UI redraws.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DormantEventBuffer {
    events: VecDeque<QueuedPluginEvent>,
    buffered_bytes: usize,
    max_bytes: usize,
    dropped_count: u64,
}

impl DormantEventBuffer {
    /// Creates a dormant event buffer capped at `max_bytes`.
    #[must_use]
    pub fn with_capacity_bytes(max_bytes: usize) -> Self {
        Self {
            events: VecDeque::new(),
            buffered_bytes: 0,
            max_bytes,
            dropped_count: 0,
        }
    }

    /// Creates a dormant event buffer using the contract cap (`64 KiB`).
    #[must_use]
    pub fn new() -> Self {
        Self::with_capacity_bytes(DORMANT_QUEUE_MAX_BYTES)
    }

    /// Enqueues an event if it fits within `max_bytes`; drops oversized events
    /// without allocating unbounded memory.
    pub fn push(&mut self, event: impl Into<String>, payload_json: impl Into<String>) -> bool {
        let event = event.into();
        let payload_json = payload_json.into();
        let entry_bytes = event.len().saturating_add(payload_json.len());
        if entry_bytes > self.max_bytes {
            self.dropped_count = self.dropped_count.saturating_add(1);
            return false;
        }
        while self.buffered_bytes.saturating_add(entry_bytes) > self.max_bytes {
            let Some(evicted) = self.events.pop_front() else {
                break;
            };
            self.buffered_bytes = self.buffered_bytes.saturating_sub(
                evicted
                    .event
                    .len()
                    .saturating_add(evicted.payload_json.len()),
            );
            self.dropped_count = self.dropped_count.saturating_add(1);
        }
        self.buffered_bytes = self.buffered_bytes.saturating_add(entry_bytes);
        self.events.push_back(QueuedPluginEvent {
            event,
            payload_json,
        });
        true
    }

    /// Drains all buffered events in arrival order when the VM wakes.
    pub fn drain(&mut self) -> Vec<QueuedPluginEvent> {
        self.buffered_bytes = 0;
        self.events.drain(..).collect()
    }

    /// Clears all buffered events without resetting `dropped_count`.
    pub fn clear(&mut self) {
        self.events.clear();
        self.buffered_bytes = 0;
    }

    /// Current buffered payload bytes.
    #[must_use]
    pub const fn buffered_bytes(&self) -> usize {
        self.buffered_bytes
    }

    /// Number of queued events currently waiting for wake-up.
    #[must_use]
    pub fn len(&self) -> usize {
        self.events.len()
    }

    /// Whether no events are queued.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    /// Total number of events dropped due to the byte cap.
    #[must_use]
    pub const fn dropped_count(&self) -> u64 {
        self.dropped_count
    }
}

/// Result of previewing (`dry_run`) or committing a batched plugin edit
/// transaction against a live document [`Rope`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginTransactionOutcome {
    /// Originating plugin identifier.
    pub plugin_id: String,
    /// Whether this run was a non-mutating `dry_run` preview.
    pub dry_run: bool,
    /// Base revision validated before applying.
    pub base_revision: Revision,
    /// Number of individual [`TextEdit`] items merged into the single atomic undo step.
    pub edit_count: usize,
    /// Preview or committed text after applying the merged transaction.
    pub resulting_text: String,
    /// Single atomic [`Transaction`] (`UndoPolicy::Boundary` + `TransactionOrigin::Plugin`),
    /// `None` when `dry_run == true`.
    pub transaction: Option<Transaction>,
}

/// Collects one or more [`PluginEditProposal`]s emitted during a single plugin
/// invocation and merges them into ONE atomic [`Transaction`] (`UndoPolicy::Boundary`,
/// `TransactionOrigin::Plugin`) with `dry_run` preview and full rollback on any error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginTransactionBatch {
    /// Originating plugin identifier.
    pub plugin_id: String,
    /// Base document revision expected by all staged proposals.
    pub base_revision: Revision,
    /// Optional user-facing undo group description.
    pub undo_group_label: Option<String>,
    /// Staged non-overlapping edits in pre-edit byte coordinates.
    pub edits: Vec<TextEdit>,
}

impl PluginTransactionBatch {
    /// Builds a transactional batch from all proposals emitted by a plugin invocation.
    ///
    /// # Errors
    ///
    /// Returns [`PluginHostError::StaleRevision`] if any proposal's base revision
    /// disagrees with `current_revision`, or [`PluginHostError::ExecutionFailed`]
    /// if a proposal carries a mismatched `plugin_id`.
    pub fn from_proposals(
        plugin_id: impl Into<String>,
        current_revision: Revision,
        undo_group_label: Option<String>,
        proposals: &[PluginEditProposal],
    ) -> Result<Self, PluginHostError> {
        let plugin_id = plugin_id.into();
        let mut edits = Vec::new();
        for proposal in proposals {
            if proposal.plugin_id != plugin_id {
                return Err(PluginHostError::ExecutionFailed {
                    plugin_id: plugin_id.clone(),
                    reason: format!(
                        "proposal plugin_id '{}' does not match invoking plugin '{plugin_id}'",
                        proposal.plugin_id
                    ),
                });
            }
            proposal.validate_revision(current_revision)?;
            edits.extend(proposal.edits.iter().cloned());
        }
        Ok(Self {
            plugin_id,
            base_revision: current_revision,
            undo_group_label,
            edits,
        })
    }

    /// Builds a single atomic [`Transaction`] attributed to [`TransactionOrigin::Plugin`]
    /// with [`UndoPolicy::Boundary`] so `Mod+Z` reverts the entire batch in one step.
    #[must_use]
    pub fn into_atomic_transaction(&self) -> Transaction {
        Transaction::new(self.edits.clone())
            .with_undo_policy(UndoPolicy::Boundary)
            .with_origin(TransactionOrigin::Plugin {
                plugin_id: self.plugin_id.clone(),
            })
    }

    /// Previews the transactional batch against `rope` without mutating it.
    ///
    /// # Errors
    ///
    /// Returns [`PluginHostError::StaleRevision`] or [`PluginHostError::ExecutionFailed`]
    /// if the revision is stale or any edit range is invalid/overlapping.
    pub fn preview_dry_run(
        &self,
        rope: &Rope,
        current_revision: Revision,
    ) -> Result<PluginTransactionOutcome, PluginHostError> {
        if self.base_revision != current_revision {
            return Err(PluginHostError::StaleRevision {
                plugin_id: self.plugin_id.clone(),
                expected: self.base_revision,
                actual: current_revision,
            });
        }
        let tx = self.into_atomic_transaction();
        let (preview_rope, _) = tx
            .apply(rope, &SelectionSet::caret(BufferOffset::new(0)))
            .map_err(|err| PluginHostError::ExecutionFailed {
                plugin_id: self.plugin_id.clone(),
                reason: format!("dry_run rollback (invalid edit batch): {err}"),
            })?;
        Ok(PluginTransactionOutcome {
            plugin_id: self.plugin_id.clone(),
            dry_run: true,
            base_revision: self.base_revision,
            edit_count: self.edits.len(),
            resulting_text: preview_rope.to_string(),
            transaction: None,
        })
    }

    /// Applies the full batch atomically to `rope`, returning the updated `Rope`
    /// and atomic [`Transaction`], or rolling back completely (leaving `rope`
    /// untouched) on any validation/range/overlap error.
    ///
    /// # Errors
    ///
    /// Returns [`PluginHostError::StaleRevision`] or [`PluginHostError::ExecutionFailed`].
    pub fn commit_or_rollback(
        &self,
        rope: &Rope,
        current_revision: Revision,
    ) -> Result<(Rope, PluginTransactionOutcome), PluginHostError> {
        if self.base_revision != current_revision {
            return Err(PluginHostError::StaleRevision {
                plugin_id: self.plugin_id.clone(),
                expected: self.base_revision,
                actual: current_revision,
            });
        }
        let tx = self.into_atomic_transaction();
        let (updated, _) = tx
            .apply(rope, &SelectionSet::caret(BufferOffset::new(0)))
            .map_err(|err| PluginHostError::ExecutionFailed {
                plugin_id: self.plugin_id.clone(),
                reason: format!("transaction rolled back (invalid edit batch): {err}"),
            })?;
        let outcome = PluginTransactionOutcome {
            plugin_id: self.plugin_id.clone(),
            dry_run: false,
            base_revision: self.base_revision,
            edit_count: self.edits.len(),
            resulting_text: updated.to_string(),
            transaction: Some(tx),
        };
        Ok((updated, outcome))
    }
}

// ── protocol.rs ─────────────────────────────────────────────────────────────────

/// Read-only snapshot of a document passed to background plugins.
///
/// Plugins never receive a mutable handle or hold any main-thread lock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentSnapshot {
    /// Workspace-relative or logical document path.
    pub path: String,
    /// Exact buffer revision from which `text` was captured.
    pub revision: Revision,
    /// Immutable UTF-8 text snapshot shared across worker invocations.
    pub text: Arc<str>,
    /// Optional document title or frontmatter title.
    pub title: Option<String>,
}

impl DocumentSnapshot {
    /// Constructs a new read-only snapshot from any string-like text.
    #[must_use]
    pub fn new(path: impl Into<String>, revision: Revision, text: impl Into<Arc<str>>) -> Self {
        Self {
            path: path.into(),
            revision,
            text: text.into(),
            title: None,
        }
    }
}

/// Structured edit proposal produced by a Layer 1 plugin against a snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginEditProposal {
    /// Originating plugin identifier.
    pub plugin_id: String,
    /// Snapshot revision the edits were computed against.
    pub base_revision: Revision,
    /// Short user-facing description of the proposed edit.
    pub summary: String,
    /// Non-overlapping edits in pre-edit byte coordinates.
    pub edits: Vec<TextEdit>,
}

impl PluginEditProposal {
    /// Checks whether the proposal still matches the document's live revision.
    ///
    /// # Errors
    ///
    /// Returns [`PluginHostError::StaleRevision`] when the document moved on
    /// while the background plugin was running.
    pub fn validate_revision(&self, current: Revision) -> Result<(), PluginHostError> {
        if self.base_revision != current {
            return Err(PluginHostError::StaleRevision {
                plugin_id: self.plugin_id.clone(),
                expected: self.base_revision,
                actual: current,
            });
        }
        Ok(())
    }

    /// Converts this proposal into an atomic [`Transaction`] attributed to
    /// [`TransactionOrigin::Plugin`].
    #[must_use]
    pub fn into_transaction(&self) -> Transaction {
        Transaction::new(self.edits.clone())
            .with_undo_policy(UndoPolicy::Boundary)
            .with_origin(TransactionOrigin::Plugin {
                plugin_id: self.plugin_id.clone(),
            })
    }
}

// ── telemetry.rs ─────────────────────────────────────────────────────────────────

/// Lifecycle state of a Layer 1 plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PluginRuntimeStatus {
    /// Running and ready to accept background invocations.
    Enabled,
    /// Disabled by user; worker stopped and resident memory released (`0 B`).
    Disabled,
    /// Automatically circuit-broken after consecutive timeouts/failures.
    Paused {
        /// Human-readable reason shown in Settings → Plugins.
        reason: String,
    },
}

/// Visual health classification derived from the 4 observable metrics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginHealthSeverity {
    /// Within all target budgets (`load < 20 ms`, `p95/max <= 100 ms`, active).
    Healthy,
    /// Exceeded soft latency or memory threshold (yellow warning in Settings).
    Warning,
    /// Circuit-broken / auto-paused after repeated failures or timeouts.
    Paused,
    /// Disabled by user (zero memory).
    Disabled,
}

/// Live observable telemetry recorded for one plugin (Issue #422 §1).
#[derive(Clone, Debug, PartialEq)]
pub struct PluginMetrics {
    /// Cold load / worker startup latency in milliseconds (target `< 20 ms`).
    pub load_ms: f64,
    /// Total number of completed or attempted calls.
    pub call_count: u64,
    /// Arithmetic mean call duration in milliseconds.
    pub avg_call_ms: f64,
    /// 95th percentile call duration across recent calls in milliseconds.
    pub p95_call_ms: f64,
    /// Maximum observed call duration in milliseconds.
    pub max_call_ms: f64,
    /// Number of calls exceeding the `100 ms` slow-call warning threshold.
    pub slow_call_count: u64,
    /// Estimated current resident memory in bytes (`0` when disabled/paused).
    pub memory_bytes: usize,
    /// Hard per-instance memory ceiling in bytes.
    pub memory_limit_bytes: usize,
    /// Total watchdog timeout or fuel exhaustion aborts.
    pub timeout_count: u64,
    /// Total runtime failures or caught panics.
    pub failure_count: u64,
    /// Current streak of consecutive failures/timeouts (resets to 0 on success).
    pub consecutive_failures: u32,
    /// Current lifecycle state.
    pub status: PluginRuntimeStatus,
}

impl PluginMetrics {
    /// Reason string when the plugin has been auto-paused by the circuit breaker.
    #[must_use]
    pub fn paused_reason(&self) -> Option<&str> {
        match &self.status {
            PluginRuntimeStatus::Paused { reason } => Some(reason.as_str()),
            PluginRuntimeStatus::Enabled | PluginRuntimeStatus::Disabled => None,
        }
    }

    /// Computes overall health severity for UI badges.
    #[must_use]
    pub fn health(&self) -> PluginHealthSeverity {
        match self.status {
            PluginRuntimeStatus::Disabled => PluginHealthSeverity::Disabled,
            PluginRuntimeStatus::Paused { .. } => PluginHealthSeverity::Paused,
            PluginRuntimeStatus::Enabled => {
                let high_memory = self.memory_limit_bytes > 0
                    && self.memory_bytes.saturating_mul(10)
                        >= self.memory_limit_bytes.saturating_mul(8);
                if self.load_ms > TARGET_LOAD_MS
                    || self.p95_call_ms > CALL_WARNING_MS
                    || self.max_call_ms > CALL_WARNING_MS
                    || self.slow_call_count > 0
                    || self.timeout_count > 0
                    || high_memory
                {
                    PluginHealthSeverity::Warning
                } else {
                    PluginHealthSeverity::Healthy
                }
            }
        }
    }
}

/// Errors returned by plugin runtime/transaction validation.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum PluginHostError {
    /// No plugin is registered under `plugin_id`.
    #[error("unknown sandbox plugin '{plugin_id}'")]
    UnknownPlugin {
        /// Missing plugin ID.
        plugin_id: String,
    },
    /// Plugin is currently disabled.
    #[error("sandbox plugin '{plugin_id}' is disabled")]
    Disabled {
        /// Disabled plugin ID.
        plugin_id: String,
    },
    /// Plugin was auto-paused after consecutive failures or timeouts.
    #[error("sandbox plugin '{plugin_id}' is auto-paused: {reason}")]
    Paused {
        /// Paused plugin ID.
        plugin_id: String,
        /// Auto-pause reason.
        reason: String,
    },
    /// Bounded worker queue is saturated; request rejected without blocking UI.
    #[error("sandbox plugin '{plugin_id}' worker queue is full")]
    QueueFull {
        /// Saturated plugin ID.
        plugin_id: String,
    },
    /// Invocation exceeded the watchdog timeout or fuel budget.
    #[error("sandbox plugin '{plugin_id}' timed out after {elapsed_ms:.1} ms")]
    Timeout {
        /// Timed-out plugin ID.
        plugin_id: String,
        /// Wall-clock duration before watchdog abort.
        elapsed_ms: f64,
    },
    /// Invocation failed or panicked inside the worker thread.
    #[error("sandbox plugin '{plugin_id}' failed: {reason}")]
    ExecutionFailed {
        /// Failing plugin ID.
        plugin_id: String,
        /// Error or panic summary.
        reason: String,
    },
    /// Proposal base revision no longer matches the live document revision.
    #[error(
        "proposal from '{plugin_id}' is stale (base revision {expected:?}, current {actual:?})"
    )]
    StaleRevision {
        /// Originating plugin ID.
        plugin_id: String,
        /// Snapshot revision.
        expected: Revision,
        /// Current live revision.
        actual: Revision,
    },
}
