//! Shared Layer 1 plugin document snapshot, lifecycle/telemetry types, and
//! transactional edit batches.

mod backend;
mod protocol;
mod telemetry;

pub use self::backend::{
    DormantEventBuffer, DormantLifecycleState, PluginBackendKind, PluginTransactionBatch,
    PluginTransactionOutcome, QueuedPluginEvent,
};
pub use self::protocol::{DocumentSnapshot, PluginEditProposal};
pub use self::telemetry::{
    PluginHealthSeverity, PluginHostError, PluginMetrics, PluginRuntimeStatus,
};
pub use crate::plugin_json::{
    PayloadBudget, PayloadBudgetError, PayloadStats, validate_default_payload_budget,
    validate_payload_budget,
};

/// Target upper bound for normal plugin cold load time (milliseconds).
pub const TARGET_LOAD_MS: f64 = 20.0;
/// Single-call warning threshold (milliseconds); calls above this are flagged.
pub const CALL_WARNING_MS: f64 = 100.0;
