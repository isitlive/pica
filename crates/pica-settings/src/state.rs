//! Application state that is not a preference: the last window frame and the
//! places opened recently. It lives next to the user data, apart from
//! `settings.toml`, and is disposable: a corrupt file loads as empty.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::store::write_atomic_disposable;
use crate::versioned::{
    Versioned, cached_writable, classify_versioned, has_explicit_version, read_versioned,
    record_file_status,
};
use crate::{SettingsError, WindowFrame, user_data_dir};

/// How many recent places are remembered.
pub const RECENT_LIMIT: usize = 10;

/// Maximum per-display UI zoom profiles retained in local `state.toml`.
pub const DISPLAY_ZOOM_LIMIT: usize = 32;

const STATE_VERSION: u32 = 1;

/// Per-display calibrated UI zoom profile stored as a scale- and rotation-invariant
/// target effective viewport diagonal (`L_win / zoom`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DisplayZoomProfile {
    /// Target effective logical diagonal (`L_win / zoom`) in zoomed view points.
    pub effective_diagonal: f32,
    /// Last applied zoom factor (`0.75..=1.60`) used when display geometry is unavailable.
    pub last_zoom: f32,
}

impl DisplayZoomProfile {
    /// Returns whether both stored values are finite and within sensible display ranges.
    #[must_use]
    pub fn is_valid(self) -> bool {
        self.effective_diagonal.is_finite()
            && (200.0..=20_000.0).contains(&self.effective_diagonal)
            && self.last_zoom.is_finite()
            && (0.5..=2.5).contains(&self.last_zoom)
    }
}

/// What a recent place is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RecentKind {
    /// A workspace folder.
    Folder,
    /// A single file, opened together with its folder.
    File,
}

/// One recently opened place.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentEntry {
    /// The canonical absolute path.
    pub path: PathBuf,
    /// Whether it is a folder or a file.
    pub kind: RecentKind,
}

/// The persisted application state.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AppState {
    version: u32,
    /// Set when the file on disk was written by a newer Pica or is corrupt:
    /// it is never silently replaced, preserving newer schemas and broken bytes.
    #[serde(skip)]
    keep_file: bool,
    /// The last window frame, if one was recorded.
    pub window: Option<WindowFrame>,
    recents: Vec<RecentEntry>,
    /// User-pinned workspace folders shown first in the Launcher & tray menu.
    #[serde(default)]
    pinned_workspaces: Vec<PathBuf>,
    /// Per-workspace user-pinned/starred relative Markdown paths shown at the top
    /// of the Files sidebar and Quick Open.
    #[serde(default)]
    pinned_notes: BTreeMap<PathBuf, Vec<String>>,
    /// Build/executable signature (`vX.Y.Z:mtime:size`) for which the user last
    /// completed or acknowledged the startup OS-permissions check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    permissions_verified_signature: Option<String>,
    /// Per-physical-display UI zoom calibration profiles keyed by stable display identity.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    display_zooms: BTreeMap<String, DisplayZoomProfile>,
    /// Display keys previously observed on this machine so newly attached external
    /// monitors can offer a gentle one-time "Adjust display" prompt.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    known_displays: Vec<String>,
}

impl PartialEq for AppState {
    fn eq(&self, other: &Self) -> bool {
        self.version == other.version
            && self.window == other.window
            && self.recents == other.recents
            && self.pinned_workspaces == other.pinned_workspaces
            && self.pinned_notes == other.pinned_notes
            && self.permissions_verified_signature == other.permissions_verified_signature
            && self.display_zooms == other.display_zooms
            && self.known_displays == other.known_displays
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            version: STATE_VERSION,
            keep_file: false,
            window: None,
            recents: Vec::new(),
            pinned_workspaces: Vec::new(),
            pinned_notes: BTreeMap::new(),
            permissions_verified_signature: None,
            display_zooms: BTreeMap::new(),
            known_displays: Vec::new(),
        }
    }
}

/// The platform file holding the [`AppState`].
#[must_use]
pub fn user_state_path() -> PathBuf {
    user_data_dir().join("state.toml")
}

impl AppState {
    /// Loads `path`. A missing or older-schema file yields an empty state; a
    /// corrupt or newer-schema file also loads empty in memory while locking
    /// [`save`] so existing bytes on disk are never silently overwritten.
    /// Recent places that are not absolute paths are dropped: they would be
    /// looked up against whatever directory Pica started in.
    ///
    /// [`save`]: Self::save
    #[must_use]
    pub fn load(path: &Path) -> Self {
        let input = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            Err(_) => {
                record_file_status(path, false);
                return Self {
                    keep_file: true,
                    ..Self::default()
                };
            }
        };
        let mut state = if has_explicit_version(&input, STATE_VERSION) {
            if let Ok(parsed) = toml::from_str::<Self>(&input)
                && parsed.version == STATE_VERSION
            {
                record_file_status(path, true);
                parsed
            } else {
                record_file_status(path, false);
                return Self {
                    keep_file: true,
                    ..Self::default()
                };
            }
        } else {
            let raw = match classify_versioned(input, STATE_VERSION) {
                Versioned::Current(input) => input,
                Versioned::Newer | Versioned::Corrupt => {
                    record_file_status(path, false);
                    return Self {
                        keep_file: true,
                        ..Self::default()
                    };
                }
                Versioned::Missing => return Self::default(),
                Versioned::Older(_) => {
                    record_file_status(path, true);
                    return Self::default();
                }
            };
            let Ok(parsed) = toml::from_str::<Self>(&raw) else {
                record_file_status(path, false);
                return Self {
                    keep_file: true,
                    ..Self::default()
                };
            };
            record_file_status(path, true);
            parsed
        };
        state.recents.retain(|entry| entry.path.is_absolute());
        state.recents.truncate(RECENT_LIMIT);
        state.pinned_workspaces.retain(|path| path.is_absolute());
        state.pinned_notes.retain(|root, notes| {
            notes.retain(|rel| !rel.trim().is_empty());
            root.is_absolute() && !notes.is_empty()
        });
        state
            .display_zooms
            .retain(|key, profile| !key.trim().is_empty() && profile.is_valid());
        let mut seen_displays = HashSet::new();
        state
            .known_displays
            .retain(|key| !key.trim().is_empty() && seen_displays.insert(key.clone()));
        state.known_displays.truncate(DISPLAY_ZOOM_LIMIT);
        state
    }

    /// Atomically writes the state to `path`, unless the file there came from
    /// a newer Pica or is corrupt on disk.
    ///
    /// # Errors
    ///
    /// Returns a serialization or I/O error; the old file is untouched.
    pub fn save(&self, path: &Path) -> Result<(), SettingsError> {
        if self.keep_file {
            return Ok(());
        }
        match cached_writable(path) {
            Some(false) => return Ok(()),
            Some(true) => {}
            None => {
                let protected = is_protected_state_file(path);
                record_file_status(path, !protected);
                if protected {
                    return Ok(());
                }
            }
        }
        write_atomic_disposable(path, toml::to_string_pretty(self)?.as_bytes())?;
        record_file_status(path, true);
        Ok(())
    }

    /// The recent places, newest first.
    #[must_use]
    pub fn recents(&self) -> &[RecentEntry] {
        &self.recents
    }

    /// Moves `path` to the front, dropping an earlier entry for it and the
    /// oldest entries beyond [`RECENT_LIMIT`]. Paths that are not absolute or cannot
    /// be stored as UTF-8 text are not remembered.
    pub fn push_recent(&mut self, path: PathBuf, kind: RecentKind) {
        if path.to_str().is_none() || !path.is_absolute() {
            return;
        }
        self.recents.retain(|entry| entry.path != path);
        self.recents.insert(0, RecentEntry { path, kind });
        self.recents.truncate(RECENT_LIMIT);
    }

    /// Forgets one place, for example because it no longer exists.
    pub fn forget_recent(&mut self, path: &Path) {
        self.recents.retain(|entry| entry.path != path);
    }

    /// Update recent paths and stars after a successful move inside a workspace.
    /// Preserve list order even when the destination already has a stale entry.
    pub fn rename_workspace_entry(&mut self, root: &Path, from: &str, to: &str) {
        self.rename_pinned_note(root, from, to);
        let old = root.join(from);
        let new = root.join(to);
        let rebase = |path: &mut PathBuf| {
            if let Ok(suffix) = path.strip_prefix(&old) {
                *path = if suffix.as_os_str().is_empty() {
                    new.clone()
                } else {
                    new.join(suffix)
                };
            }
        };
        let mut seen = HashSet::new();
        self.recents.retain_mut(|entry| {
            rebase(&mut entry.path);
            seen.insert(entry.path.clone())
        });
        seen.clear();
        self.pinned_workspaces.retain_mut(|path| {
            rebase(path);
            seen.insert(path.clone())
        });
        // A subfolder may also have been opened as its own workspace.
        let nested = self
            .pinned_notes
            .extract_if(.., |path, _| path.starts_with(&old))
            .collect::<Vec<_>>();
        for (mut path, notes) in nested {
            rebase(&mut path);
            let list = self.pinned_notes.entry(path).or_default();
            list.extend(notes);
            let mut seen = HashSet::new();
            list.retain(|item| seen.insert(item.clone()));
        }
    }

    /// Forget only the entry explicitly trashed by the user and its descendants.
    pub fn forget_workspace_entry(&mut self, root: &Path, rel: &str) {
        let path = root.join(rel);
        self.recents.retain(|entry| !entry.path.starts_with(&path));
        self.pinned_workspaces.retain(|p| !p.starts_with(&path));
        self.pinned_notes.retain(|p, _| !p.starts_with(&path));
        self.remove_pinned_note(root, rel);
    }

    /// Forgets every recent place.
    pub fn clear_recents(&mut self) {
        self.recents.clear();
    }

    /// Build signature for which startup permissions were last verified or dismissed.
    #[must_use]
    pub fn permissions_verified_signature(&self) -> Option<&str> {
        self.permissions_verified_signature.as_deref()
    }

    /// Records the verified/dismissed build signature for startup permissions.
    pub fn set_permissions_verified_signature(&mut self, signature: Option<String>) {
        self.permissions_verified_signature = signature.filter(|s| !s.trim().is_empty());
    }

    /// The most recent place that still exists on disk.
    #[must_use]
    pub fn last_existing(&self) -> Option<&RecentEntry> {
        self.recents.iter().find(|entry| entry.path.exists())
    }

    /// The most recent existing workspace folder (ignoring standalone recent files).
    #[must_use]
    pub fn last_existing_workspace(&self) -> Option<&RecentEntry> {
        self.recents
            .iter()
            .find(|entry| entry.kind == RecentKind::Folder && entry.path.is_dir())
    }

    /// All recent workspace folders, newest first.
    pub fn recent_workspaces(&self) -> impl Iterator<Item = &RecentEntry> {
        self.recents
            .iter()
            .filter(|entry| entry.kind == RecentKind::Folder)
    }

    /// All recent standalone files, newest first.
    pub fn recent_files(&self) -> impl Iterator<Item = &RecentEntry> {
        self.recents
            .iter()
            .filter(|entry| entry.kind == RecentKind::File)
    }

    /// Pinned workspace folders in user-pinned order.
    #[must_use]
    pub fn pinned_workspaces(&self) -> &[PathBuf] {
        &self.pinned_workspaces
    }

    /// Returns whether `path` is pinned as a favorite workspace.
    #[must_use]
    pub fn is_workspace_pinned(&self, path: &Path) -> bool {
        self.pinned_workspaces.iter().any(|p| p == path)
    }

    /// Toggles pin state for workspace folder `path`; returns the new pinned state.
    pub fn toggle_pinned_workspace(&mut self, path: PathBuf) -> bool {
        if path.to_str().is_none() || !path.is_absolute() {
            return false;
        }
        if let Some(pos) = self.pinned_workspaces.iter().position(|p| p == &path) {
            self.pinned_workspaces.remove(pos);
            false
        } else {
            self.pinned_workspaces.push(path);
            true
        }
    }

    /// Starred/pinned note relative paths for `workspace_root`.
    #[must_use]
    pub fn pinned_notes(&self, workspace_root: &Path) -> &[String] {
        self.pinned_notes
            .get(workspace_root)
            .map_or(&[], Vec::as_slice)
    }

    /// Returns whether `rel` is starred in `workspace_root`.
    #[must_use]
    pub fn is_note_pinned(&self, workspace_root: &Path, rel: &str) -> bool {
        self.pinned_notes(workspace_root)
            .iter()
            .any(|item| item == rel)
    }

    /// Toggles star state for note `rel` in `workspace_root`; returns the new starred state.
    pub fn toggle_pinned_note(&mut self, workspace_root: &Path, rel: &str) -> bool {
        if !workspace_root.is_absolute() || workspace_root.to_str().is_none() || rel.is_empty() {
            return false;
        }
        let list = self
            .pinned_notes
            .entry(workspace_root.to_path_buf())
            .or_default();
        if let Some(pos) = list.iter().position(|item| item == rel) {
            list.remove(pos);
            if list.is_empty() {
                self.pinned_notes.remove(workspace_root);
            }
            false
        } else {
            list.insert(0, rel.to_owned());
            true
        }
    }

    /// Updates starred paths when a note or its parent directory moves.
    pub fn rename_pinned_note(&mut self, workspace_root: &Path, old_rel: &str, new_rel: &str) {
        if let Some(list) = self.pinned_notes.get_mut(workspace_root) {
            for item in list.iter_mut() {
                if let Some(rest) = item.strip_prefix(old_rel)
                    && (rest.is_empty() || rest.starts_with('/'))
                {
                    *item = format!("{new_rel}{rest}");
                }
            }
            let mut seen = HashSet::new();
            list.retain(|item| seen.insert(item.clone()));
        }
    }

    /// Removes a deleted note or directory from a workspace's starred list.
    pub fn remove_pinned_note(&mut self, workspace_root: &Path, rel: &str) {
        if let Some(list) = self.pinned_notes.get_mut(workspace_root) {
            list.retain(|item| !Path::new(item).starts_with(rel));
            if list.is_empty() {
                self.pinned_notes.remove(workspace_root);
            }
        }
    }

    /// Returns the calibrated UI zoom profile for `display_key`, if one was saved.
    #[must_use]
    pub fn display_zoom(&self, display_key: &str) -> Option<DisplayZoomProfile> {
        self.display_zooms
            .get(display_key)
            .copied()
            .filter(|profile| profile.is_valid())
    }

    /// Records a calibrated UI zoom profile for `display_key`.
    pub fn set_display_zoom(&mut self, display_key: &str, profile: DisplayZoomProfile) {
        let key = display_key.trim();
        if key.is_empty() || !profile.is_valid() {
            return;
        }
        if !self.display_zooms.contains_key(key)
            && self.display_zooms.len() >= DISPLAY_ZOOM_LIMIT
            && let Some(oldest) = self.display_zooms.keys().next().cloned()
        {
            self.display_zooms.remove(&oldest);
        }
        self.display_zooms.insert(key.to_owned(), profile);
        self.record_known_display(key);
    }

    /// Clears any custom UI zoom profile for `display_key`, returning whether one existed.
    pub fn clear_display_zoom(&mut self, display_key: &str) -> bool {
        self.display_zooms.remove(display_key).is_some()
    }

    /// Records `display_key` as observed on this machine and returns `true` when
    /// it is a **newly attached** display (i.e. at least one display had already
    /// been observed before and `display_key` was not previously known).
    pub fn observe_display(&mut self, display_key: &str) -> bool {
        let key = display_key.trim();
        if key.is_empty() {
            return false;
        }
        if self.known_displays.iter().any(|k| k == key) {
            return false;
        }
        let is_new_additional = !self.known_displays.is_empty();
        self.record_known_display(key);
        is_new_additional
    }

    fn record_known_display(&mut self, key: &str) {
        if let Some(pos) = self.known_displays.iter().position(|k| k == key) {
            self.known_displays.remove(pos);
        }
        self.known_displays.insert(0, key.to_owned());
        self.known_displays.truncate(DISPLAY_ZOOM_LIMIT);
    }
}

fn is_protected_state_file(path: &Path) -> bool {
    match read_versioned(path, STATE_VERSION) {
        Versioned::Newer | Versioned::Corrupt => true,
        Versioned::Current(raw) => toml::from_str::<AppState>(&raw).is_err(),
        Versioned::Missing | Versioned::Older(_) => false,
    }
}

#[cfg(test)]
#[path = "state_tests.rs"]
mod tests;
