//! Storage backend abstraction and built-in pure-Rust implementations:
//! - [`LocalDirBackend`]: local / external SSD / mounted NAS folder repository
//! - [`S3Backend`]: S3-compatible object storage (Cloudflare R2, Aliyun OSS, Tencent COS, MinIO, AWS S3) via AWS SigV4
//! - [`WebDavBackend`]: WebDAV servers (Jianguoyun, Synology NAS, Nextcloud, Alist) over HTTPS Basic Auth

mod local;
mod s3;
mod webdav;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use url::Url;

pub use self::local::LocalDirBackend;
pub use self::s3::S3Backend;
pub use self::webdav::WebDavBackend;
use crate::error::{SyncError, SyncResult};
use crate::model::BackendConfig;

/// Maximum object download size (256 MiB) for a single blob.
pub(super) const MAX_OBJECT_BYTES: u64 = 256 * 1024 * 1024;
/// Network timeout per object request.
const HTTP_TIMEOUT: Duration = Duration::from_secs(60);

const RFC3986_SEGMENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// Uniform object-storage interface for content-addressed Pica backup repositories.
///
/// Keys are always clean forward-slash relative paths such as:
/// - `repo.json`
/// - `blobs/ab/<64-hex-sha256>`
/// - `snapshots/<snapshot-id>.json`
pub trait SyncBackend: Send + Sync {
    /// Stores `bytes` atomically under `key`.
    fn put_object(&self, key: &str, bytes: &[u8]) -> SyncResult<()>;

    /// Reads the raw bytes stored at `key`, or `Ok(None)` if absent.
    fn get_object(&self, key: &str) -> SyncResult<Option<Vec<u8>>>;

    /// Checks whether `key` already exists (used to skip redundant image uploads).
    fn head_object(&self, key: &str) -> SyncResult<bool>;

    /// Lists every object key starting with `prefix` (e.g. `"snapshots/"`, `"blobs/"`).
    fn list_prefix(&self, prefix: &str) -> SyncResult<Vec<String>>;

    /// Lists every object key starting with `prefix` together with its stored byte
    /// size from metadata (directory stat, S3 `<Size>`, or WebDAV `<getcontentlength>`),
    /// avoiding full object downloads during garbage collection.
    fn list_prefix_with_sizes(&self, prefix: &str) -> SyncResult<Vec<(String, u64)>> {
        Ok(self
            .list_prefix(prefix)?
            .into_iter()
            .map(|k| (k, 0))
            .collect())
    }

    /// Deletes `key` if it exists (idempotent no-op when already absent).
    fn delete_object(&self, key: &str) -> SyncResult<()>;

    /// Verifies connectivity and write/read reachability for the configured target.
    fn test_connection(&self) -> SyncResult<()>;
}

/// Instantiates the concrete [`SyncBackend`] for a [`BackendConfig`] and its secrets.
pub fn open_backend(
    config: &BackendConfig,
    secrets: &crate::credentials::RepoSecrets,
) -> SyncResult<Box<dyn SyncBackend>> {
    match config {
        BackendConfig::LocalDir { path } => Ok(Box::new(LocalDirBackend::new(path.clone())?)),
        BackendConfig::S3 {
            endpoint,
            region,
            bucket,
            prefix,
            access_key_id,
            path_style,
        } => {
            let secret = secrets.s3_secret_key.clone().ok_or_else(|| {
                SyncError::MissingCredential("S3 Secret Access Key not found in keychain".into())
            })?;
            Ok(Box::new(S3Backend::new(
                endpoint,
                region,
                bucket,
                prefix,
                access_key_id,
                secret,
                *path_style,
            )?))
        }
        BackendConfig::WebDav {
            base_url,
            username,
            root_path,
        } => {
            let password = secrets.webdav_password.clone().ok_or_else(|| {
                SyncError::MissingCredential("WebDAV password not found in keychain".into())
            })?;
            Ok(Box::new(WebDavBackend::new(
                base_url, username, password, root_path,
            )?))
        }
    }
}

/// Validates and normalizes an object key inside a repository (`a/b/c`, no `..`).
pub(super) fn sanitize_key(key: &str) -> SyncResult<String> {
    let trimmed = key.trim_start_matches('/');
    if trimmed.is_empty() || trimmed.contains('\\') || trimmed.contains('\0') {
        return Err(SyncError::UnsafePath(key.to_owned()));
    }
    for comp in trimmed.split('/') {
        if comp.is_empty() || comp == "." || comp == ".." {
            return Err(SyncError::UnsafePath(key.to_owned()));
        }
    }
    Ok(trimmed.to_owned())
}

pub(super) fn build_http_agent() -> ureq::Agent {
    ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .timeout_global(Some(HTTP_TIMEOUT))
            .http_status_as_error(false)
            .allow_non_standard_methods(true)
            .max_redirects(2)
            .user_agent("Pica-Sync/1.0")
            .build(),
    )
}

pub(super) fn validate_endpoint_scheme(url: &Url, label: &str) -> SyncResult<()> {
    match url.scheme() {
        "https" => Ok(()),
        "http" => {
            let host = url.host_str().unwrap_or("");
            if matches!(host, "127.0.0.1" | "localhost" | "::1") {
                Ok(())
            } else {
                Err(SyncError::InvalidConfig(format!(
                    "{label} endpoint must use HTTPS (got http://{host})"
                )))
            }
        }
        other => Err(SyncError::InvalidConfig(format!(
            "{label} endpoint uses unsupported scheme '{other}'"
        ))),
    }
}

pub(super) fn uri_encode_segment(input: &str) -> String {
    utf8_percent_encode(input, RFC3986_SEGMENT).to_string()
}

pub(super) fn percent_decode(input: &str) -> String {
    percent_decode_str(input).decode_utf8_lossy().into_owned()
}

pub(super) fn child_text<'a>(node: roxmltree::Node<'a, 'a>, local_name: &str) -> Option<String> {
    node.descendants()
        .find(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case(local_name))
        .map(|el| {
            el.children()
                .filter(roxmltree::Node::is_text)
                .filter_map(|t| t.text())
                .collect::<String>()
        })
}

/// Helper to check whether a relative path is safe to materialize inside a workspace.
/// Rejects `..`, empty segments, and any intermediate or leaf symlink on disk so a
/// malicious or accidental symlink inside `root` can never redirect writes outside `root`.
pub(crate) fn validate_workspace_rel_path(root: &Path, rel: &str) -> SyncResult<PathBuf> {
    let clean = sanitize_key(rel)?;
    let mut cur = root.to_path_buf();
    for seg in clean.split('/') {
        cur.push(seg);
        if let Ok(meta) = fs::symlink_metadata(&cur)
            && meta.file_type().is_symlink()
        {
            return Err(SyncError::UnsafePath(rel.to_owned()));
        }
    }
    if !cur.starts_with(root) {
        return Err(SyncError::UnsafePath(rel.to_owned()));
    }
    Ok(cur)
}

#[cfg(test)]
mod tests {
    use super::s3::parse_s3_list_xml;
    use super::webdav::parse_webdav_propfind_xml;

    #[test]
    fn xml_parsers_handle_namespaces_cdata_and_numeric_entities() {
        let s3_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<s3:ListBucketResult xmlns:s3="http://s3.amazonaws.com/doc/2006-03-01/">
  <s3:Contents>
    <s3:Key><![CDATA[blobs/aa/hello&world.bin]]></s3:Key>
    <s3:Size>42</s3:Size>
  </s3:Contents>
  <s3:Contents>
    <s3:Key>snapshots/s&#49;.json</s3:Key>
    <s3:Size>100</s3:Size>
  </s3:Contents>
  <s3:IsTruncated>true</s3:IsTruncated>
  <s3:NextContinuationToken>tok&amp;2</s3:NextContinuationToken>
</s3:ListBucketResult>"#;
        let (items, token) = parse_s3_list_xml(s3_xml).expect("parse s3");
        assert_eq!(
            items,
            vec![
                ("blobs/aa/hello&world.bin".to_owned(), 42),
                ("snapshots/s1.json".to_owned(), 100),
            ]
        );
        assert_eq!(token.as_deref(), Some("tok&2"));

        let dav_xml = r#"<?xml version="1.0" encoding="utf-8"?>
<D:multistatus xmlns:D="DAV:">
  <D:response>
    <D:href>/dav/repo/blobs/&#97;b/note%201.bin</D:href>
    <D:propstat><D:prop><D:resourcetype/><D:getcontentlength>77</D:getcontentlength></D:prop></D:propstat>
  </D:response>
  <D:response>
    <D:href><![CDATA[/dav/repo/snapshots/]]></D:href>
    <D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop></D:propstat>
  </D:response>
</D:multistatus>"#;
        let entries = parse_webdav_propfind_xml(dav_xml).expect("parse dav");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].0, "/dav/repo/blobs/ab/note%201.bin");
        assert!(!entries[0].1);
        assert_eq!(entries[0].2, 77);
        assert!(entries[1].1);
    }
}
