//! Repository branches, recursive Git trees, and file contents (read, upsert,
//! delete) over the GitHub REST API.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde::{Deserialize, Serialize};

use crate::client::Client;
use crate::error::{GitHubError, protocol};
use crate::reply::Reply;
use crate::repos::valid_name;
use crate::session::Session;

/// The longest Git ref name Pica sends to GitHub, in bytes.
const REF_MAX: usize = 255;

/// Maximum decoded file size accepted from the Contents API, in bytes.
const MAX_DECODED_FILE_BYTES: usize = 1024 * 1024;

/// RFC 3986 percent-encoding set leaving only unreserved bytes (`A-Z a-z 0-9 - . _ ~`).
const RFC3986_COMPONENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// Summary of a branch in a GitHub repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BranchSummary {
    /// The branch name, such as `main`.
    pub name: String,
    /// The SHA of the commit at the tip of the branch.
    pub commit_sha: String,
    /// Whether branch protection rules are enabled.
    pub protected: bool,
}

/// The kind of an entry in a repository Git tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeEntryKind {
    /// A regular file (Git blob).
    Blob,
    /// A directory (Git tree).
    Tree,
}

/// One file or directory in a repository tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeEntry {
    /// Repository-relative path using `/` separators.
    pub path: String,
    /// Whether this entry is a file or a directory.
    pub kind: TreeEntryKind,
    /// The Git object SHA.
    pub sha: String,
    /// File size in bytes for blobs, when reported by GitHub.
    pub size: Option<u64>,
}

/// The recursive tree of files and directories for a repository ref.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoTree {
    /// The Git tree SHA.
    pub sha: String,
    /// Whether GitHub truncated the recursive tree response.
    pub truncated: bool,
    /// The file and directory entries in the tree.
    pub entries: Vec<TreeEntry>,
}

/// The decoded contents and metadata of a file in a repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileContent {
    /// Repository-relative path of the file.
    pub path: String,
    /// The Git blob SHA of the file.
    pub sha: String,
    /// File size in bytes as reported by GitHub.
    pub size: u64,
    /// The decoded raw file bytes.
    pub bytes: Vec<u8>,
}

impl FileContent {
    /// Returns the file content as UTF-8 text when valid.
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        std::str::from_utf8(&self.bytes).ok()
    }
}

/// The result of creating, updating, or deleting a file via the Contents API.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileCommitResult {
    /// Repository-relative path of the modified file.
    pub path: String,
    /// The new Git blob SHA of the file, or `None` when deleted.
    pub content_sha: Option<String>,
    /// The SHA of the commit that recorded the change.
    pub commit_sha: String,
}

#[derive(Deserialize)]
struct BranchBody {
    name: String,
    commit: CommitShaBody,
    #[serde(default)]
    protected: bool,
}

#[derive(Deserialize)]
struct CommitShaBody {
    sha: String,
}

#[derive(Deserialize)]
struct TreeResponseBody {
    sha: String,
    #[serde(default)]
    truncated: bool,
    #[serde(default)]
    tree: Vec<TreeEntryBody>,
}

#[derive(Deserialize)]
struct TreeEntryBody {
    path: String,
    #[serde(rename = "type")]
    kind: String,
    sha: String,
    size: Option<u64>,
}

#[derive(Deserialize)]
struct ContentFileBody {
    #[serde(rename = "type")]
    kind: Option<String>,
    encoding: Option<String>,
    path: String,
    sha: String,
    size: u64,
    content: Option<String>,
}

#[derive(Serialize)]
struct UpsertFileBody<'a> {
    message: &'a str,
    content: String,
    branch: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    sha: Option<&'a str>,
}

#[derive(Serialize)]
struct DeleteFileBody<'a> {
    message: &'a str,
    sha: &'a str,
    branch: &'a str,
}

#[derive(Deserialize)]
struct FileCommitResponseBody {
    content: Option<CommittedContentBody>,
    commit: CommitShaBody,
}

#[derive(Deserialize)]
struct CommittedContentBody {
    path: Option<String>,
    sha: String,
}

impl Client {
    /// Lists up to 100 branches of `owner/name`.
    ///
    /// # Errors
    ///
    /// [`GitHubError::Protocol`] for an invalid owner or repository name
    /// (checked before any request) or an unreadable response,
    /// [`GitHubError::NotFound`], [`GitHubError::NeedsSignIn`],
    /// [`GitHubError::Forbidden`], [`GitHubError::RateLimited`], and the
    /// transport errors.
    pub fn list_branches(
        &self,
        session: &mut Session,
        owner: &str,
        name: &str,
    ) -> Result<Vec<BranchSummary>, GitHubError> {
        validate_repo(owner, name)?;
        let path = format!("/repos/{owner}/{name}/branches?per_page=100");
        self.with_session(session, |client, token| {
            let reply = client.api_get(&path, token)?;
            if !reply.is_success() {
                return Err(reply.failure());
            }
            let bodies: Vec<BranchBody> = reply.json()?;
            Ok(bodies
                .into_iter()
                .map(|branch| BranchSummary {
                    name: branch.name,
                    commit_sha: branch.commit.sha,
                    protected: branch.protected,
                })
                .collect())
        })
    }

    /// Reads the recursive Git tree of `owner/name` at `git_ref`, keeping only
    /// `blob` and `tree` entries and rejecting invalid or traversal paths.
    ///
    /// # Errors
    ///
    /// [`GitHubError::Protocol`] for an invalid owner, repository name, or ref
    /// (checked before any request), or for a tree containing an invalid path,
    /// plus the REST and transport errors.
    pub fn list_tree(
        &self,
        session: &mut Session,
        owner: &str,
        name: &str,
        git_ref: &str,
    ) -> Result<RepoTree, GitHubError> {
        validate_repo(owner, name)?;
        if !valid_ref(git_ref) {
            return Err(protocol("the git ref is not valid"));
        }
        let encoded_ref = percent_encode_component(git_ref);
        let path = format!("/repos/{owner}/{name}/git/trees/{encoded_ref}?recursive=1");
        self.with_session(session, |client, token| {
            let reply = client.api_get(&path, token)?;
            if !reply.is_success() {
                return Err(reply.failure());
            }
            parse_tree(&reply)
        })
    }

    /// Reads and base64-decodes a file from `owner/name` at `path`, optionally
    /// pinned to `git_ref`.
    ///
    /// # Errors
    ///
    /// [`GitHubError::Protocol`] for invalid arguments (checked before any
    /// request), non-file entries, unsupported encodings, oversized payloads,
    /// or malformed base64, plus the REST and transport errors.
    pub fn get_file_content(
        &self,
        session: &mut Session,
        owner: &str,
        name: &str,
        path: &str,
        git_ref: Option<&str>,
    ) -> Result<FileContent, GitHubError> {
        validate_repo(owner, name)?;
        if !valid_path(path) {
            return Err(protocol("the file path is not valid"));
        }
        if let Some(reference) = git_ref
            && !valid_ref(reference)
        {
            return Err(protocol("the git ref is not valid"));
        }
        let encoded_path = percent_encode_path(path);
        let url_path = match git_ref {
            Some(reference) => format!(
                "/repos/{owner}/{name}/contents/{encoded_path}?ref={}",
                percent_encode_component(reference)
            ),
            None => format!("/repos/{owner}/{name}/contents/{encoded_path}"),
        };
        self.with_session(session, |client, token| {
            let reply = client.api_get(&url_path, token)?;
            if !reply.is_success() {
                return Err(reply.failure());
            }
            parse_file_content(&reply)
        })
    }

    /// Creates or updates a file at `path` on `branch` in `owner/name`.
    ///
    /// Pass `expected_sha: None` to create a new file, or `Some(sha)` to update
    /// an existing file (GitHub responds with `409 Conflict` when the SHA is
    /// stale).
    ///
    /// # Errors
    ///
    /// [`GitHubError::Protocol`] for invalid arguments (checked before any
    /// request) or an error status such as `409 Conflict`, plus the other REST
    /// and transport errors.
    #[allow(clippy::too_many_arguments)]
    pub fn upsert_file(
        &self,
        session: &mut Session,
        owner: &str,
        name: &str,
        path: &str,
        branch: &str,
        content: &[u8],
        message: &str,
        expected_sha: Option<&str>,
    ) -> Result<FileCommitResult, GitHubError> {
        validate_repo(owner, name)?;
        if !valid_path(path) {
            return Err(protocol("the file path is not valid"));
        }
        if !valid_ref(branch) {
            return Err(protocol("the branch name is not valid"));
        }
        if message.is_empty() {
            return Err(protocol("the commit message must not be empty"));
        }
        if let Some(sha) = expected_sha
            && !valid_sha(sha)
        {
            return Err(protocol("the expected file sha is not valid"));
        }
        let body = serde_json::to_string(&UpsertFileBody {
            message,
            content: base64_encode(content),
            branch,
            sha: expected_sha,
        })
        .map_err(|_| protocol("the file update request cannot be encoded"))?;
        let url_path = format!(
            "/repos/{owner}/{name}/contents/{}",
            percent_encode_path(path)
        );
        self.with_session(session, |client, token| {
            let reply = client.api_put(&url_path, token, &body)?;
            if !reply.is_success() {
                return Err(reply.failure());
            }
            parse_commit_result(&reply, path)
        })
    }

    /// Deletes the file at `path` on `branch` in `owner/name`, requiring the
    /// current blob `expected_sha`.
    ///
    /// # Errors
    ///
    /// [`GitHubError::Protocol`] for invalid arguments (checked before any
    /// request) or an error status such as `409 Conflict`, plus the other REST
    /// and transport errors.
    #[allow(clippy::too_many_arguments)]
    pub fn delete_file(
        &self,
        session: &mut Session,
        owner: &str,
        name: &str,
        path: &str,
        branch: &str,
        message: &str,
        expected_sha: &str,
    ) -> Result<FileCommitResult, GitHubError> {
        validate_repo(owner, name)?;
        if !valid_path(path) {
            return Err(protocol("the file path is not valid"));
        }
        if !valid_ref(branch) {
            return Err(protocol("the branch name is not valid"));
        }
        if message.is_empty() {
            return Err(protocol("the commit message must not be empty"));
        }
        if !valid_sha(expected_sha) {
            return Err(protocol("the expected file sha is not valid"));
        }
        let body = serde_json::to_string(&DeleteFileBody {
            message,
            sha: expected_sha,
            branch,
        })
        .map_err(|_| protocol("the file delete request cannot be encoded"))?;
        let url_path = format!(
            "/repos/{owner}/{name}/contents/{}",
            percent_encode_path(path)
        );
        self.with_session(session, |client, token| {
            let reply = client.api_delete(&url_path, token, Some(&body))?;
            if !reply.is_success() {
                return Err(reply.failure());
            }
            parse_commit_result(&reply, path)
        })
    }
}

fn validate_repo(owner: &str, name: &str) -> Result<(), GitHubError> {
    if !valid_name(owner) || !valid_name(name) {
        return Err(protocol("the repository owner or name is not valid"));
    }
    Ok(())
}

/// Whether `git_ref` is a safe branch, tag, or commit reference: non-empty,
/// at most 255 bytes, no control characters, no `..`, and not starting with
/// `-`.
pub(crate) fn valid_ref(git_ref: &str) -> bool {
    !git_ref.is_empty()
        && git_ref.len() <= REF_MAX
        && !git_ref.starts_with('-')
        && !git_ref.contains("..")
        && !git_ref.chars().any(char::is_control)
}

/// Whether `path` is a safe repository-relative file or directory path:
/// non-empty, no leading or trailing `/`, no empty segments, no `.` or `..`
/// segments, no `\`, and no control characters.
pub(crate) fn valid_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.ends_with('/')
        && !path.contains('\\')
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

fn valid_sha(sha: &str) -> bool {
    !sha.is_empty() && !sha.chars().any(char::is_control)
}

fn parse_tree(reply: &Reply) -> Result<RepoTree, GitHubError> {
    let body: TreeResponseBody = reply.json()?;
    let mut entries = Vec::with_capacity(body.tree.len());
    for entry in body.tree {
        let kind = match entry.kind.as_str() {
            "blob" => TreeEntryKind::Blob,
            "tree" => TreeEntryKind::Tree,
            _ => continue,
        };
        if !valid_path(&entry.path) {
            return Err(protocol("the repository tree contains an invalid path"));
        }
        entries.push(TreeEntry {
            path: entry.path,
            kind,
            sha: entry.sha,
            size: entry.size,
        });
    }
    Ok(RepoTree {
        sha: body.sha,
        truncated: body.truncated,
        entries,
    })
}

fn parse_file_content(reply: &Reply) -> Result<FileContent, GitHubError> {
    let body: ContentFileBody = reply.json()?;
    if let Some(kind) = body.kind.as_deref()
        && kind != "file"
    {
        return Err(protocol("the requested GitHub path is not a file"));
    }
    if !valid_path(&body.path) {
        return Err(protocol("the file path returned by GitHub is not valid"));
    }
    let raw_content = body.content.unwrap_or_default();
    let bytes = if raw_content.is_empty() {
        if body.size == 0
            && matches!(
                body.encoding.as_deref(),
                None | Some("base64") | Some("none")
            )
        {
            Vec::new()
        } else if body.encoding.as_deref() == Some("none") {
            return Err(protocol(
                "the file is too large to read via the Contents API",
            ));
        } else {
            return Err(protocol("the file response did not include content"));
        }
    } else {
        if !matches!(body.encoding.as_deref(), None | Some("base64")) {
            return Err(protocol("unsupported file content encoding"));
        }
        base64_decode(&raw_content, MAX_DECODED_FILE_BYTES)?
    };
    Ok(FileContent {
        path: body.path,
        sha: body.sha,
        size: body.size,
        bytes,
    })
}

fn parse_commit_result(
    reply: &Reply,
    fallback_path: &str,
) -> Result<FileCommitResult, GitHubError> {
    let body: FileCommitResponseBody = reply.json()?;
    if body.commit.sha.is_empty() {
        return Err(protocol("the commit response did not include a commit sha"));
    }
    let (path, content_sha) = match body.content {
        Some(content) => {
            if content.sha.is_empty() {
                return Err(protocol("the commit response did not include a file sha"));
            }
            let path = match content.path {
                Some(returned_path) => {
                    if !valid_path(&returned_path) {
                        return Err(protocol("the file path returned by GitHub is not valid"));
                    }
                    returned_path
                }
                None => fallback_path.to_owned(),
            };
            (path, Some(content.sha))
        }
        None => (fallback_path.to_owned(), None),
    };
    Ok(FileCommitResult {
        path,
        content_sha,
        commit_sha: body.commit.sha,
    })
}

/// Percent-encodes a single URI path segment or query value per RFC 3986,
/// leaving only unreserved bytes (`A-Z`, `a-z`, `0-9`, `-`, `.`, `_`, `~`)
/// unencoded.
fn percent_encode_component(input: &str) -> String {
    utf8_percent_encode(input, RFC3986_COMPONENT).to_string()
}

/// Percent-encodes a validated relative repository path, preserving `/`
/// separators and RFC 3986 percent-encoding each segment.
fn percent_encode_path(path: &str) -> String {
    path.split('/')
        .map(percent_encode_component)
        .collect::<Vec<_>>()
        .join("/")
}

/// Encodes `input` using standard RFC 4648 base64.
fn base64_encode(input: &[u8]) -> String {
    BASE64_STANDARD.encode(input)
}

/// Decodes standard RFC 4648 base64, ignoring `\r` and `\n`, and enforcing
/// `max_bytes` on the decoded output.
fn base64_decode(input: &str, max_bytes: usize) -> Result<Vec<u8>, GitHubError> {
    let cleaned: Vec<u8> = input
        .bytes()
        .filter(|&b| !matches!(b, b'\n' | b'\r'))
        .collect();
    if cleaned.len() / 4 * 3 > max_bytes.saturating_add(3) {
        return Err(protocol("the decoded file exceeds the size limit"));
    }
    let decoded = BASE64_STANDARD
        .decode(cleaned)
        .map_err(|_| protocol("invalid base64 file content"))?;
    if decoded.len() > max_bytes {
        return Err(protocol("the decoded file exceeds the size limit"));
    }
    Ok(decoded)
}

#[cfg(test)]
mod tests;
