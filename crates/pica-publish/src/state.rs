//! The workspace's publish state: configured targets and their last result,
//! stored in `.pica-publish/state.json`. It is the only place a destination is
//! remembered; the `.pica-publish.toml` record of earlier versions is moved
//! into it once.
//!
//! The folder is a `.pica-*` name, so it never appears in the file tree, an
//! export or a publish.

use crate::adapters::{GIT_REMOTE_KIND, GitRemoteTarget};
use crate::target::PublishTarget;
use crate::values::ConfigValues;
use pica_settings::SitePublishRecord;
use pica_workspace::{WorkspaceConfig, WorkspaceError, WorkspaceSession};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

// ── legacy.rs ─────────────────────────────────────────────────────────────────
// The record earlier versions kept in `.pica-publish.toml`. It is moved into
// the publish state once, so that the state is the only memory of where a
// workspace was published: clearing or removing a target there is final.

/// Adds the destination of `record` to `state` as a Git remote target, unless
/// the record no longer passes the target's checks. Adding the same record
/// again changes nothing, so an interrupted move can simply be repeated.
fn adopt(record: &SitePublishRecord, state: &mut PublishState) {
    let Some(values) = GitRemoteTarget::values_from_record(record) else {
        return;
    };
    let target = GitRemoteTarget;
    let values = target.schema().remembered(&values);
    let id = state.upsert(GIT_REMOTE_KIND, &target.describe(&values), &values);
    if state.get(&id).is_some_and(|known| known.last.is_none()) {
        let last = LastResult {
            at: record.published_at,
            ok: true,
            url: record.url.clone(),
            message: String::new(),
        };
        state.record_result(&id, last);
    }
}

// ── lock.rs ─────────────────────────────────────────────────────────────────
// One writer at a time per workspace.
//
// Every change to the state is a read-modify-write of one file. Two publishes
// finishing together (the wizard and the GitHub docs site, or two windows of
// the same workspace) would otherwise each write what they read and one record
// would be lost. The app is a single process per user (single-instance IPC),
// so a lock in the process serialises every writer of a workspace.

type Locks = Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>;

/// The lock of the workspace at `root`, the same for every spelling of it.
fn workspace_lock(root: &Path) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Locks> = OnceLock::new();
    let key = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let mut locks = LOCKS
        .get_or_init(Locks::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    Arc::clone(locks.entry(key).or_default())
}

/// Holds `lock`; a writer that panicked left the file whole (writes are
/// atomic), so a poisoned lock is still usable.
fn hold(lock: &Mutex<()>) -> MutexGuard<'_, ()> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

// ── model.rs ─────────────────────────────────────────────────────────────────
// The state as data, with the rules for changing it.

/// The format version written to the file.
pub const STATE_VERSION: u32 = 1;

/// The id of a configured target, unique in its workspace.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TargetId(String);

impl TargetId {
    /// The id as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for TargetId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// How the last publish to a target ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastResult {
    /// When, in seconds since the Unix epoch.
    pub at: u64,
    /// Whether it succeeded.
    pub ok: bool,
    /// Where the result can be seen.
    pub url: Option<String>,
    /// A short, secret-free description (the error text on failure).
    pub message: String,
}

/// One configured target.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetRecord {
    /// Its id.
    pub id: TargetId,
    /// The kind of target, as [`PublishTarget::kind`](crate::PublishTarget::kind).
    pub kind: String,
    /// The name shown in lists.
    pub name: String,
    /// The settings that are kept between runs.
    pub values: ConfigValues,
    /// How the last publish ended.
    pub last: Option<LastResult>,
}

/// Every configured target of a workspace.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublishState {
    version: u32,
    targets: Vec<TargetRecord>,
}

impl Default for PublishState {
    fn default() -> Self {
        Self {
            version: STATE_VERSION,
            targets: Vec::new(),
        }
    }
}

impl PublishState {
    /// The format version the state was read with.
    #[must_use]
    pub fn version(&self) -> u32 {
        self.version
    }

    /// The configured targets, in the order they were added.
    #[must_use]
    pub fn targets(&self) -> &[TargetRecord] {
        &self.targets
    }

    /// The target with this id.
    #[must_use]
    pub fn get(&self, id: &TargetId) -> Option<&TargetRecord> {
        self.targets.iter().find(|target| &target.id == id)
    }

    /// The target of this kind with exactly these settings.
    #[must_use]
    pub fn find(&self, kind: &str, values: &ConfigValues) -> Option<&TargetRecord> {
        self.targets
            .iter()
            .find(|target| target.kind == kind && &target.values == values)
    }

    /// The target of `kind` whose last publish succeeded most recently.
    #[must_use]
    pub fn latest(&self, kind: &str) -> Option<&TargetRecord> {
        self.targets
            .iter()
            .filter(|target| target.kind == kind)
            .filter_map(|target| Some((target.last.as_ref().filter(|last| last.ok)?.at, target)))
            .max_by_key(|(at, _)| *at)
            .map(|(_, target)| target)
    }

    /// The id of the target with these settings, adding the target when there
    /// is none. The name of an existing target is refreshed.
    pub fn upsert(&mut self, kind: &str, name: &str, values: &ConfigValues) -> TargetId {
        if let Some(target) = self
            .targets
            .iter_mut()
            .find(|target| target.kind == kind && &target.values == values)
        {
            name.clone_into(&mut target.name);
            return target.id.clone();
        }
        let id = self.next_id(kind);
        self.targets.push(TargetRecord {
            id: id.clone(),
            kind: kind.to_owned(),
            name: name.to_owned(),
            values: values.clone(),
            last: None,
        });
        id
    }

    /// Records how a publish to `id` ended.
    /// Returns `false` when there is no such target.
    pub fn record_result(&mut self, id: &TargetId, last: LastResult) -> bool {
        let Some(target) = self.targets.iter_mut().find(|target| &target.id == id) else {
            return false;
        };
        target.last = Some(last);
        true
    }

    /// Removes a target and what is remembered about it. The destination is
    /// not touched.
    pub fn remove(&mut self, id: &TargetId) {
        self.targets.retain(|target| &target.id != id);
    }

    fn next_id(&self, kind: &str) -> TargetId {
        let id = (1..)
            .map(|number| format!("{kind}-{number}"))
            .find(|candidate| self.targets.iter().all(|target| target.id.0 != *candidate));
        TargetId(id.unwrap_or_else(|| kind.to_owned()))
    }
}

// ── store.rs ─────────────────────────────────────────────────────────────────
// Reading and writing the state through the workspace, atomically and one
// writer at a time.

/// The record of earlier versions, relative to the workspace root.
const LEGACY_RECORD: &str = ".pica-publish.toml";

/// Why the state could not be read or written.
#[derive(Debug, thiserror::Error)]
pub enum StateError {
    /// The workspace refused the location or the disk failed.
    #[error(transparent)]
    Workspace(#[from] WorkspaceError),
    /// The file is not valid state. It is left as it is.
    #[error("the publish state file is damaged: {0}")]
    Corrupt(String),
    /// The file was written by a newer Pica.
    #[error("the publish state file has version {0}, which this Pica does not know")]
    UnsupportedVersion(u32),
    /// The publish record of an earlier version could not be removed.
    #[error("could not remove {LEGACY_RECORD}: {0}")]
    Legacy(#[source] std::io::Error),
}

/// Where a workspace keeps its [`PublishState`].
#[derive(Clone, Debug)]
pub struct StateStore {
    root: PathBuf,
    config: WorkspaceConfig,
}

impl StateStore {
    /// The store of the workspace at `root`.
    #[must_use]
    pub fn new(root: &Path, config: WorkspaceConfig) -> Self {
        Self {
            root: root.to_path_buf(),
            config,
        }
    }

    /// The state; empty when nothing has been published yet. The destination
    /// an earlier version remembered in `.pica-publish.toml` is moved into the
    /// state the first time it is read.
    ///
    /// # Errors
    ///
    /// [`StateError::Corrupt`] and [`StateError::UnsupportedVersion`] leave the
    /// file untouched, so a damaged file is never replaced by an empty one
    /// without the caller deciding to; workspace and disk errors.
    pub fn load(&self) -> Result<PublishState, StateError> {
        let lock = workspace_lock(&self.root);
        let _held = hold(&lock);
        self.read_current()
    }

    /// Changes the state with `change` and writes it back when it changed,
    /// with no other writer of the workspace in between, so concurrent changes
    /// never lose one another.
    ///
    /// # Errors
    ///
    /// The errors of [`StateStore::load`], then workspace and disk errors;
    /// the old file stays.
    pub fn update<R>(&self, change: impl FnOnce(&mut PublishState) -> R) -> Result<R, StateError> {
        let lock = workspace_lock(&self.root);
        let _held = hold(&lock);
        let mut state = self.read_current()?;
        let before = state.clone();
        let result = change(&mut state);
        if state != before {
            self.write(&state)?;
        }
        Ok(result)
    }

    /// Forgets the target `id` and anything an earlier version remembered,
    /// so that no form is filled with it again. The destination itself is not
    /// touched. Removing a target that is not there is not an error.
    ///
    /// # Errors
    ///
    /// The errors of [`StateStore::update`], and disk errors removing the
    /// earlier version's record.
    pub fn remove(&self, id: &TargetId) -> Result<(), StateError> {
        let lock = workspace_lock(&self.root);
        let _held = hold(&lock);
        let mut state = self.read_current()?;
        state.remove(id);
        self.write(&state)?;
        SitePublishRecord::clear(&self.root).map_err(StateError::Legacy)
    }

    /// The state with any legacy record moved in. Called with the lock held.
    fn read_current(&self) -> Result<PublishState, StateError> {
        let mut state = self.read()?;
        if let Some(record) = SitePublishRecord::load(&self.root) {
            adopt(&record, &mut state);
            // The record is removed only once the state holds it; until then
            // adopting it again is harmless.
            if self.write(&state).is_ok() {
                let _ = SitePublishRecord::clear(&self.root);
            }
        }
        Ok(state)
    }

    fn read(&self) -> Result<PublishState, StateError> {
        let session = WorkspaceSession::open(&self.root, self.config)?;
        let Some(text) = session.read_publish_state()? else {
            return Ok(PublishState::default());
        };
        let state: PublishState =
            serde_json::from_str(&text).map_err(|error| StateError::Corrupt(error.to_string()))?;
        if state.version() != STATE_VERSION {
            return Err(StateError::UnsupportedVersion(state.version()));
        }
        Ok(state)
    }

    fn write(&self, state: &PublishState) -> Result<(), StateError> {
        let session = WorkspaceSession::open(&self.root, self.config)?;
        let text = serde_json::to_string_pretty(state)
            .map_err(|error| StateError::Corrupt(error.to_string()))?;
        session.write_publish_state(&text)?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "state_tests.rs"]
mod tests;
