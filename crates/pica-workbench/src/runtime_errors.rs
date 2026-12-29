//! Bounded session-scoped ring buffer of non-recoverable runtime errors and
//! warnings surfaced in Settings → About and read-only CLI/IPC diagnostics.
//!
//! By type construction ([`RuntimeErrorSeverity`]), only real `Warning` and
//! `Error` records can enter this log — informational or completed-task chatter
//! is structurally excluded.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

/// Maximum number of recent runtime error/warning records retained per session.
pub const MAX_RUNTIME_ERRORS: usize = 50;

/// Severity of a recorded runtime diagnostic entry (never `Info` or `Success`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuntimeErrorSeverity {
    /// Non-fatal degradation or user-visible failure that may need inspection.
    Warning,
    /// Hard runtime failure (save error, sync failure, parser/I/O error, etc.).
    Error,
}

impl RuntimeErrorSeverity {
    /// Canonical lowercase label for logs and JSON export.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

/// One recorded session runtime error or warning.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeErrorEntry {
    /// Monotonic identifier within this session.
    pub id: u64,
    /// Wall-clock occurrence time in Unix milliseconds (`0` in deterministic tests).
    pub timestamp_ms: u64,
    /// Severity (`warning` or `error`).
    pub severity: RuntimeErrorSeverity,
    /// Originating subsystem or module tag (e.g. `"save"`, `"sync"`, `"media"`, `"workbench"`).
    pub source: String,
    /// Full diagnostic message preserved without truncation.
    pub message: String,
}

impl RuntimeErrorEntry {
    /// Formats a clean plain-text line suitable for clipboard copy & bug reports.
    #[must_use]
    pub fn format_for_copy(&self) -> String {
        let time = format_utc_hms(self.timestamp_ms);
        format!(
            "[{time}] [{}] [{}] {}",
            self.severity.as_str().to_uppercase(),
            self.source,
            self.message
        )
    }
}

/// Bounded newest-first ring buffer of real session runtime errors/warnings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RuntimeErrorLog {
    entries: VecDeque<RuntimeErrorEntry>,
    next_id: u64,
    revision: u64,
}

impl RuntimeErrorLog {
    /// Creates an empty runtime error log.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a real `Warning` or `Error` entry (newest first, capped at
    /// [`MAX_RUNTIME_ERRORS`]). Ignores blank messages.
    pub fn record(
        &mut self,
        severity: RuntimeErrorSeverity,
        source: impl Into<String>,
        message: impl Into<String>,
        timestamp_ms: u64,
    ) -> Option<u64> {
        let raw_msg = message.into();
        let trimmed = raw_msg.trim();
        if trimmed.is_empty() {
            return None;
        }
        let source_raw = source.into();
        let source_clean = if source_raw.trim().is_empty() {
            "workbench".to_owned()
        } else {
            source_raw.trim().to_owned()
        };
        let message = trimmed.to_owned();

        // Deduplicate immediate back-to-back repeats by refreshing the top timestamp.
        if let Some(front) = self.entries.front_mut()
            && front.severity == severity
            && front.source == source_clean
            && front.message == message
        {
            front.timestamp_ms = timestamp_ms;
            self.revision = self.revision.wrapping_add(1);
            return Some(front.id);
        }

        self.next_id = self.next_id.saturating_add(1);
        let id = self.next_id;
        self.entries.push_front(RuntimeErrorEntry {
            id,
            timestamp_ms,
            severity,
            source: source_clean,
            message,
        });
        while self.entries.len() > MAX_RUNTIME_ERRORS {
            self.entries.pop_back();
        }
        self.revision = self.revision.wrapping_add(1);
        Some(id)
    }

    /// Removes one entry by `id`, returning `true` if found.
    pub fn remove(&mut self, id: u64) -> bool {
        let Some(pos) = self.entries.iter().position(|e| e.id == id) else {
            return false;
        };
        self.entries.remove(pos);
        self.revision = self.revision.wrapping_add(1);
        true
    }

    /// Clears every entry in the log.
    pub fn clear(&mut self) {
        if !self.entries.is_empty() {
            self.entries.clear();
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// Iterates over entries from newest to oldest.
    pub fn iter(&self) -> std::collections::vec_deque::Iter<'_, RuntimeErrorEntry> {
        self.entries.iter()
    }

    /// Returns entries as a cloned vector ordered newest to oldest (for JSON/IPC).
    #[must_use]
    pub fn snapshot(&self) -> Vec<RuntimeErrorEntry> {
        self.entries.iter().cloned().collect()
    }

    /// Number of recorded entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no runtime errors or warnings have been recorded.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Monotonic revision counter incremented on every mutation.
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Formats all recorded entries (newest first) into a multi-line text block
    /// for clipboard export.
    #[must_use]
    pub fn format_all_for_copy(&self) -> String {
        self.entries
            .iter()
            .map(RuntimeErrorEntry::format_for_copy)
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Formats a Unix millisecond timestamp as `HH:MM:SS` (UTC) without external time crates.
#[must_use]
pub fn format_utc_hms(timestamp_ms: u64) -> String {
    let total_secs = timestamp_ms / 1_000;
    let secs_of_day = total_secs % 86_400;
    let h = secs_of_day / 3_600;
    let m = (secs_of_day % 3_600) / 60;
    let s = secs_of_day % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_buffer_caps_at_limit_newest_first_and_supports_remove_clear() {
        let mut log = RuntimeErrorLog::new();
        assert!(
            log.record(RuntimeErrorSeverity::Error, "save", "   ", 100)
                .is_none()
        );
        for i in 1..=(MAX_RUNTIME_ERRORS + 5) {
            let id = log
                .record(
                    if i % 2 == 0 {
                        RuntimeErrorSeverity::Error
                    } else {
                        RuntimeErrorSeverity::Warning
                    },
                    "save",
                    format!("failure #{i}"),
                    (i as u64) * 1000,
                )
                .expect("recorded");
            assert_eq!(id, i as u64);
        }
        assert_eq!(log.len(), MAX_RUNTIME_ERRORS);
        assert_eq!(log.iter().next().unwrap().message, "failure #55");
        assert_eq!(log.iter().last().unwrap().message, "failure #6");

        let newest_id = log.iter().next().unwrap().id;
        assert!(log.remove(newest_id));
        assert_eq!(log.len(), MAX_RUNTIME_ERRORS - 1);
        log.clear();
        assert!(log.is_empty());
    }

    #[test]
    fn deduplicates_consecutive_identical_entries() {
        let mut log = RuntimeErrorLog::new();
        let a = log
            .record(RuntimeErrorSeverity::Error, "sync", "timeout", 1_000)
            .unwrap();
        let b = log
            .record(RuntimeErrorSeverity::Error, "sync", "timeout", 5_000)
            .unwrap();
        assert_eq!(a, b);
        assert_eq!(log.len(), 1);
        assert_eq!(log.iter().next().unwrap().timestamp_ms, 5_000);
    }
}
