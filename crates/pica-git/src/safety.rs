//! Refusing repositories whose own config would make git run a program, and
//! caching the parsed repository-local configuration keyed by `.git/config`
//! file metadata so `Repo::status()` needs only one `git` spawn on warm cache.
//!
//! Hooks, the fsmonitor and signing are switched off on the command line of
//! every call. What remains are settings that name a program for one
//! feature (a clean filter, a credential helper, an ssh command, ...). They
//! are read from the repository-local config only, so the user's global
//! helpers keep working, and any of them makes the repository unusable here
//! rather than silently run.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use crate::cancel::CancelToken;
use crate::error::GitError;
use crate::lock::lock_or_recover;
use crate::redact::redact_credentials;
use crate::repo::{Remote, Repo};
use crate::run::Kind;

const CONFIG_CACHE_CAP: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ConfigCacheKey {
    git_dir: PathBuf,
    program: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileStamp {
    modified: Option<SystemTime>,
    len: u64,
    #[cfg(unix)]
    ino: u64,
    #[cfg(unix)]
    ctime: i64,
    #[cfg(unix)]
    ctime_nsec: i64,
}

impl FileStamp {
    fn of(path: &Path) -> Option<Self> {
        let meta = fs::metadata(path).ok()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;
            Some(Self {
                modified: meta.modified().ok(),
                len: meta.len(),
                ino: meta.ino(),
                ctime: meta.ctime(),
                ctime_nsec: meta.ctime_nsec(),
            })
        }
        #[cfg(not(unix))]
        {
            Some(Self {
                modified: meta.modified().ok(),
                len: meta.len(),
            })
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ConfigStamp {
    local: FileStamp,
    worktree: Option<FileStamp>,
}

/// Parsed snapshot of `git config --local --list -z` (and `--worktree` when
/// enabled), cached per repository while `.git/config` metadata is unchanged.
#[derive(Clone, Debug)]
pub(crate) struct LocalConfigSnapshot {
    stamp: ConfigStamp,
    pub(crate) unsafe_key: Option<String>,
    pub(crate) remotes: Vec<Remote>,
    pub(crate) branch_remotes: HashMap<String, String>,
}

static CONFIG_CACHE: Mutex<Option<HashMap<ConfigCacheKey, Arc<LocalConfigSnapshot>>>> =
    Mutex::new(None);

fn config_stamp(git_dir: &Path) -> Option<ConfigStamp> {
    let direct = git_dir.join("config");
    let local_path = if direct.is_file() {
        direct
    } else {
        let commondir = fs::read_to_string(git_dir.join("commondir")).ok()?;
        let trimmed = commondir.trim();
        if trimmed.is_empty() {
            return None;
        }
        git_dir.join(trimmed).join("config")
    };
    let local = FileStamp::of(&local_path)?;
    let worktree = FileStamp::of(&git_dir.join("config.worktree"));
    Some(ConfigStamp { local, worktree })
}

/// The first key in `listing` (`git config --list -z` output) that names a
/// program, or that includes another file which could.
///
/// Parses ASCII section and variable names directly from raw bytes so a
/// non-UTF-8 subsection name (e.g. `[filter "\xff"] clean = ...`) can never
/// hide a dangerous config key.
pub(crate) fn dangerous_key(listing: &[u8]) -> Option<String> {
    listing
        .split(|byte| *byte == 0)
        .filter_map(|record| {
            let key = record.split(|byte| *byte == b'\n').next()?;
            (!key.is_empty()).then_some(key)
        })
        .find(|key| is_dangerous_bytes(key))
        .map(|key| String::from_utf8_lossy(key).into_owned())
}

fn is_dangerous_bytes(key: &[u8]) -> bool {
    let Some(last_dot) = key.iter().rposition(|&b| b == b'.') else {
        return false;
    };
    let head = &key[..last_dot];
    let variable = &key[last_dot + 1..];
    let first_dot = head.iter().position(|&b| b == b'.');
    let has_subsection = first_dot.is_some();
    let section = first_dot.map_or(head, |idx| &head[..idx]);

    let Ok(section_str) = std::str::from_utf8(section) else {
        return true;
    };
    let Ok(var_str) = std::str::from_utf8(variable) else {
        return true;
    };
    let section_lower = section_str.to_ascii_lowercase();
    let var_lower = var_str.to_ascii_lowercase();
    match (section_lower.as_str(), var_lower.as_str()) {
        ("filter", "clean" | "smudge" | "process")
        | ("remote", "uploadpack" | "receivepack" | "vcs")
        | ("diff", "command" | "textconv")
        | ("merge", "driver") => has_subsection,
        ("credential", "helper") | ("gpg", "program" | "defaultkeycommand") => true,
        ("diff", "external")
        | ("core", "gitproxy" | "sshcommand" | "askpass" | "alternaterefscommand") => {
            !has_subsection
        }
        ("include" | "includeif", "path") => true,
        _ => false,
    }
}

/// Parses `remote.<name>.url` and `branch.<name>.remote` entries from one or
/// more `git config --list -z` buffers.
pub(crate) fn parse_remotes_and_branches(
    listings: &[&[u8]],
) -> (Vec<Remote>, HashMap<String, String>) {
    let mut remotes: Vec<Remote> = Vec::new();
    let mut branch_remotes: HashMap<String, String> = HashMap::new();
    for listing in listings {
        for record in listing.split(|byte| *byte == 0) {
            if record.is_empty() {
                continue;
            }
            let Some(nl) = record.iter().position(|&b| b == b'\n') else {
                continue;
            };
            let key = &record[..nl];
            let val = &record[nl + 1..];
            if let Some(name_bytes) = key
                .strip_prefix(b"remote.")
                .and_then(|rest| rest.strip_suffix(b".url"))
                && !name_bytes.is_empty()
                && let (Ok(name), Ok(url)) =
                    (std::str::from_utf8(name_bytes), std::str::from_utf8(val))
            {
                let url = url.trim();
                if !url.is_empty() && !remotes.iter().any(|r| r.name == name) {
                    remotes.push(Remote {
                        name: name.to_owned(),
                        url: redact_credentials(url),
                    });
                }
            } else if let Some(branch_bytes) = key
                .strip_prefix(b"branch.")
                .and_then(|rest| rest.strip_suffix(b".remote"))
                && !branch_bytes.is_empty()
                && let (Ok(branch), Ok(remote)) =
                    (std::str::from_utf8(branch_bytes), std::str::from_utf8(val))
            {
                let remote = remote.trim();
                if !remote.is_empty() {
                    branch_remotes.insert(branch.to_owned(), remote.to_owned());
                }
            }
        }
    }
    (remotes, branch_remotes)
}

impl Repo {
    /// Reads (or returns cached) repository-local config safety + remote +
    /// branch-tracking metadata, keyed by `.git/config` `(mtime, len, ...)` so
    /// repeated calls spawn zero `git config` processes while config is
    /// unchanged.
    pub(crate) fn local_config(
        &self,
        cancel: &CancelToken,
    ) -> Result<Arc<LocalConfigSnapshot>, GitError> {
        let stamp = config_stamp(&self.git_dir);
        let cache_key = ConfigCacheKey {
            git_dir: self.git_dir.clone(),
            program: self.config.program.clone(),
        };
        if let Some(current_stamp) = stamp {
            let cache = lock_or_recover(&CONFIG_CACHE);
            if let Some(entry) = cache.as_ref().and_then(|map| map.get(&cache_key))
                && entry.stamp == current_stamp
            {
                return Ok(Arc::clone(entry));
            }
        }

        let local = self.call(Kind::Read, ["config", "--local", "--list", "-z"]);
        let local_output = self.config.run_ok("config", &local, cancel)?;
        let mut unsafe_key = if local_output.truncated {
            Some("<local config exceeded safety inspection limit>".to_owned())
        } else {
            dangerous_key(&local_output.stdout)
        };

        let mut worktree_listing: Option<Vec<u8>> = None;
        if unsafe_key.is_none() {
            let worktree_config = local_output
                .stdout
                .split(|byte| *byte == 0)
                .any(|record| record.starts_with(b"extensions.worktreeconfig"));
            if worktree_config {
                let call = self.call(Kind::Read, ["config", "--worktree", "--list", "-z"]);
                let output = self.config.run(&call, cancel)?;
                if output.truncated {
                    unsafe_key =
                        Some("<worktree config exceeded safety inspection limit>".to_owned());
                } else if let Some(key) = dangerous_key(&output.stdout) {
                    unsafe_key = Some(key);
                } else {
                    worktree_listing = Some(output.stdout);
                }
            }
        }

        let (remotes, branch_remotes) = if unsafe_key.is_none() {
            match worktree_listing.as_deref() {
                Some(wt) => parse_remotes_and_branches(&[&local_output.stdout, wt]),
                None => parse_remotes_and_branches(&[&local_output.stdout]),
            }
        } else {
            (Vec::new(), HashMap::new())
        };

        let snapshot = Arc::new(LocalConfigSnapshot {
            stamp: stamp.unwrap_or(ConfigStamp {
                local: FileStamp {
                    modified: None,
                    len: 0,
                    #[cfg(unix)]
                    ino: 0,
                    #[cfg(unix)]
                    ctime: 0,
                    #[cfg(unix)]
                    ctime_nsec: 0,
                },
                worktree: None,
            }),
            unsafe_key,
            remotes,
            branch_remotes,
        });

        if stamp.is_some() {
            let mut cache = lock_or_recover(&CONFIG_CACHE);
            let map = cache.get_or_insert_with(HashMap::new);
            if map.len() >= CONFIG_CACHE_CAP && !map.contains_key(&cache_key) {
                map.clear();
            }
            map.insert(cache_key, Arc::clone(&snapshot));
        }

        Ok(snapshot)
    }

    /// Fails with [`GitError::UnsafeRepoConfig`] when the repository-local
    /// config (and its per-worktree config, when enabled) names a program.
    pub(crate) fn ensure_safe_config(&self, cancel: &CancelToken) -> Result<(), GitError> {
        let snapshot = self.local_config(cancel)?;
        if let Some(key) = &snapshot.unsafe_key {
            return Err(GitError::UnsafeRepoConfig { key: key.clone() });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listing(entries: &[&str]) -> Vec<u8> {
        let mut raw = Vec::new();
        for entry in entries {
            raw.extend_from_slice(entry.as_bytes());
            raw.push(0);
        }
        raw
    }

    #[test]
    fn program_naming_keys_are_found_whatever_their_case_or_subsection() {
        for key in [
            "filter.lfs.clean",
            "filter.笔记 🙂.smudge",
            "FILTER.x.Process",
            "credential.helper",
            "credential.https://h.example.helper",
            "remote.origin.uploadpack",
            "remote.o.receivepack",
            "core.gitProxy",
            "core.sshCommand",
            "diff.x.command",
            "diff.x.textconv",
            "diff.external",
            "gpg.program",
            "gpg.ssh.program",
            "core.askPass",
            "include.path",
            "includeIf.gitdir:/x/.path",
            "merge.x.driver",
        ] {
            let raw = listing(&[&format!("{key}\n!touch /tmp/x")]);
            assert_eq!(dangerous_key(&raw).as_deref(), Some(key), "{key}");
        }
    }

    #[test]
    fn ordinary_keys_and_neutralised_ones_pass() {
        let raw = listing(&[
            "core.repositoryformatversion\n0",
            "core.hookspath\n/somewhere",
            "core.fsmonitor\nwatchman",
            "user.name\nC+V",
            "remote.origin.url\nhttps://h/r.git",
            "filter.x.required\ntrue",
            "branch.main.remote\norigin",
            "remote.origin.fetch\n+refs/heads/*:refs/remotes/origin/*",
        ]);
        assert_eq!(dangerous_key(&raw), None);
    }

    #[test]
    fn a_value_that_looks_like_a_key_is_not_one() {
        let raw = listing(&["user.name\ncredential.helper"]);
        assert_eq!(dangerous_key(&raw), None);
    }

    #[test]
    fn parses_redacted_remotes_and_branch_tracking_from_config_listing() {
        let raw = listing(&[
            "remote.origin.url\nhttps://user:secret-token@github.com/org/repo.git",
            "remote.upstream.url\ngit@github.com:org/upstream.git",
            "branch.main.remote\norigin",
            "branch.feature/v1.2.remote\nupstream",
        ]);
        let (remotes, branches) = parse_remotes_and_branches(&[&raw]);
        assert_eq!(remotes.len(), 2);
        assert_eq!(remotes[0].name, "origin");
        assert!(
            !remotes[0].url.contains("secret-token"),
            "{}",
            remotes[0].url
        );
        assert_eq!(remotes[1].name, "upstream");
        assert_eq!(remotes[1].url, "git@github.com:org/upstream.git");
        assert_eq!(branches.get("main").map(String::as_str), Some("origin"));
        assert_eq!(
            branches.get("feature/v1.2").map(String::as_str),
            Some("upstream")
        );
    }
}
