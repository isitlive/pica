//! WebDAV backend authenticated via HTTPS Basic Auth (`PUT`, `GET`, `HEAD`, `MKCOL`, `PROPFIND`, `DELETE`).

use std::collections::BTreeMap;

use secrecy::{ExposeSecret as _, SecretString};
use ureq::http::{Method, Request};
use url::Url;

use super::{
    MAX_OBJECT_BYTES, SyncBackend, build_http_agent, child_text, percent_decode, sanitize_key,
    uri_encode_segment, validate_endpoint_scheme,
};
use crate::crypto::base64_encode;
use crate::error::{SyncError, SyncResult};

/// WebDAV backend authenticated via HTTPS Basic Auth (`PUT`, `GET`, `HEAD`, `MKCOL`, `PROPFIND`, `DELETE`).
pub struct WebDavBackend {
    agent: ureq::Agent,
    base_url: Url,
    root_path: String,
    auth_header: SecretString,
}

impl std::fmt::Debug for WebDavBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebDavBackend")
            .field("base_url", &self.base_url.as_str())
            .field("root_path", &self.root_path)
            .finish_non_exhaustive()
    }
}

pub(super) fn parse_webdav_propfind_xml(xml: &str) -> SyncResult<Vec<(String, bool, u64)>> {
    let doc = roxmltree::Document::parse(xml)
        .map_err(|e| SyncError::Backend(format!("invalid WebDAV PROPFIND XML: {e}")))?;
    let mut out = Vec::new();
    for resp in doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case("response"))
    {
        let Some(href) = child_text(resp, "href") else {
            continue;
        };
        let is_collection = resp
            .descendants()
            .filter(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case("resourcetype"))
            .any(|rt| {
                rt.descendants().any(|c| {
                    c.is_element() && c.tag_name().name().eq_ignore_ascii_case("collection")
                })
            });
        let size = child_text(resp, "getcontentlength")
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(0);
        out.push((href, is_collection, size));
    }
    Ok(out)
}

impl WebDavBackend {
    /// Constructs a validated WebDAV backend (requires HTTPS unless loopback for tests).
    pub fn new(
        base_url: &str,
        username: &str,
        password: SecretString,
        root_path: &str,
    ) -> SyncResult<Self> {
        let parsed = Url::parse(base_url.trim())
            .map_err(|e| SyncError::InvalidConfig(format!("invalid WebDAV URL: {e}")))?;
        validate_endpoint_scheme(&parsed, "WebDAV")?;
        if username.trim().is_empty() || password.expose_secret().is_empty() {
            return Err(SyncError::MissingCredential(
                "WebDAV username and password are required".into(),
            ));
        }
        let creds = format!("{}:{}", username.trim(), password.expose_secret());
        let auth_header = SecretString::from(format!("Basic {}", base64_encode(creds.as_bytes())));
        Ok(Self {
            agent: build_http_agent(),
            base_url: parsed,
            root_path: root_path.trim_matches('/').to_owned(),
            auth_header,
        })
    }

    fn url_for_base_rel(&self, rel: &str) -> String {
        let base = self.base_url.as_str().trim_end_matches('/');
        let encoded: Vec<String> = rel
            .split('/')
            .filter(|s| !s.is_empty())
            .map(uri_encode_segment)
            .collect();
        if encoded.is_empty() {
            base.to_owned()
        } else {
            format!("{base}/{}", encoded.join("/"))
        }
    }

    fn url_for_rel(&self, rel: &str) -> String {
        let base = self.base_url.as_str().trim_end_matches('/');
        let mut parts = Vec::new();
        if !self.root_path.is_empty() {
            for seg in self.root_path.split('/').filter(|s| !s.is_empty()) {
                parts.push(uri_encode_segment(seg));
            }
        }
        for seg in rel.split('/').filter(|s| !s.is_empty()) {
            parts.push(uri_encode_segment(seg));
        }
        if parts.is_empty() {
            format!("{base}/")
        } else {
            format!("{base}/{}", parts.join("/"))
        }
    }

    fn run_raw(
        &self,
        method: &str,
        url: &str,
        extra_headers: &[(&str, &str)],
        body: &[u8],
    ) -> SyncResult<(u16, Vec<u8>)> {
        let m = Method::from_bytes(method.as_bytes())
            .map_err(|e| SyncError::Backend(format!("invalid WebDAV method: {e}")))?;
        let mut builder = Request::builder()
            .method(m)
            .uri(url)
            .header("Authorization", self.auth_header.expose_secret());
        for (k, v) in extra_headers {
            builder = builder.header(*k, *v);
        }
        let req = builder
            .body(body.to_vec())
            .map_err(|e| SyncError::Backend(format!("build WebDAV request: {e}")))?;
        let mut resp = self
            .agent
            .run(req)
            .map_err(|e| SyncError::Backend(format!("WebDAV {method} failed: {e}")))?;
        let status = resp.status().as_u16();
        let data = if method == "HEAD" {
            Vec::new()
        } else {
            resp.body_mut()
                .with_config()
                .limit(MAX_OBJECT_BYTES)
                .read_to_vec()
                .map_err(|e| SyncError::Backend(format!("read WebDAV body: {e}")))?
        };
        Ok((status, data))
    }

    fn ensure_collections(&self, key: &str) -> SyncResult<()> {
        let mut all_segs: Vec<&str> = self
            .root_path
            .split('/')
            .filter(|s| !s.is_empty())
            .collect();
        let key_dirs: Vec<&str> = key.split('/').collect();
        if key_dirs.len() > 1 {
            all_segs.extend(&key_dirs[..key_dirs.len() - 1]);
        }
        let mut acc = String::new();
        for seg in all_segs {
            if !acc.is_empty() {
                acc.push('/');
            }
            acc.push_str(seg);
            let url = format!("{}/", self.url_for_base_rel(&acc));
            let (status, _) = self.run_raw("MKCOL", &url, &[], &[])?;
            if !(200..300).contains(&status) && !matches!(status, 301 | 405 | 409) {
                return Err(SyncError::Backend(format!(
                    "WebDAV MKCOL {acc} returned HTTP {status}"
                )));
            }
        }
        Ok(())
    }

    fn list_dir_recursive(&self, rel_dir: &str, out: &mut BTreeMap<String, u64>) -> SyncResult<()> {
        let url = format!("{}/", self.url_for_rel(rel_dir).trim_end_matches('/'));
        let propfind_body = br#"<?xml version="1.0" encoding="utf-8"?><d:propfind xmlns:d="DAV:"><d:prop><d:resourcetype/><d:getcontentlength/></d:prop></d:propfind>"#;
        let (status, body) = self.run_raw(
            "PROPFIND",
            &url,
            &[("Depth", "1"), ("Content-Type", "application/xml")],
            propfind_body,
        )?;
        if status == 404 {
            return Ok(());
        }
        if !(200..300).contains(&status) {
            return Err(SyncError::Backend(format!(
                "WebDAV PROPFIND {rel_dir} returned HTTP {status}"
            )));
        }
        let xml = String::from_utf8_lossy(&body);
        let base_path = self.base_url.path().trim_end_matches('/');
        let repo_prefix = if self.root_path.is_empty() {
            format!("{base_path}/")
        } else {
            format!("{base_path}/{}/", self.root_path.trim_matches('/'))
        };
        let norm_self = rel_dir.trim_matches('/');
        for (href, is_collection, size) in parse_webdav_propfind_xml(&xml)? {
            let path_only = Url::parse(&href)
                .ok()
                .map_or_else(|| href.clone(), |u| u.path().to_owned());
            let decoded_path = percent_decode(&path_only);
            let Some(rel) = decoded_path.strip_prefix(&repo_prefix) else {
                continue;
            };
            let trimmed = rel.trim_matches('/');
            if trimmed.is_empty() || trimmed == norm_self {
                continue;
            }
            if is_collection || decoded_path.ends_with('/') {
                self.list_dir_recursive(trimmed, out)?;
            } else {
                out.insert(trimmed.to_owned(), size);
            }
        }
        Ok(())
    }
}

impl SyncBackend for WebDavBackend {
    fn put_object(&self, key: &str, bytes: &[u8]) -> SyncResult<()> {
        let clean = sanitize_key(key)?;
        self.ensure_collections(&clean)?;
        let url = self.url_for_rel(&clean);
        let (status, _) = self.run_raw("PUT", &url, &[], bytes)?;
        if (200..300).contains(&status) {
            Ok(())
        } else {
            Err(SyncError::Backend(format!(
                "WebDAV PUT {clean} returned HTTP {status}"
            )))
        }
    }

    fn get_object(&self, key: &str) -> SyncResult<Option<Vec<u8>>> {
        let clean = sanitize_key(key)?;
        let url = self.url_for_rel(&clean);
        let (status, body) = self.run_raw("GET", &url, &[], &[])?;
        if status == 404 {
            Ok(None)
        } else if (200..300).contains(&status) {
            Ok(Some(body))
        } else {
            Err(SyncError::Backend(format!(
                "WebDAV GET {clean} returned HTTP {status}"
            )))
        }
    }

    fn head_object(&self, key: &str) -> SyncResult<bool> {
        let clean = sanitize_key(key)?;
        let url = self.url_for_rel(&clean);
        let (status, _) = self.run_raw("HEAD", &url, &[], &[])?;
        if status == 404 {
            Ok(false)
        } else if (200..300).contains(&status) {
            Ok(true)
        } else {
            Err(SyncError::Backend(format!(
                "WebDAV HEAD {clean} returned HTTP {status}"
            )))
        }
    }

    fn list_prefix(&self, prefix: &str) -> SyncResult<Vec<String>> {
        Ok(self
            .list_prefix_with_sizes(prefix)?
            .into_iter()
            .map(|(k, _)| k)
            .collect())
    }

    fn list_prefix_with_sizes(&self, prefix: &str) -> SyncResult<Vec<(String, u64)>> {
        let norm = prefix.trim_matches('/');
        let mut out = BTreeMap::new();
        self.list_dir_recursive(norm, &mut out)?;
        Ok(out
            .into_iter()
            .filter(|(k, _)| k.starts_with(prefix.trim_start_matches('/')))
            .collect())
    }

    fn delete_object(&self, key: &str) -> SyncResult<()> {
        let clean = sanitize_key(key)?;
        let url = self.url_for_rel(&clean);
        let (status, _) = self.run_raw("DELETE", &url, &[], &[])?;
        if (200..300).contains(&status) || status == 404 {
            Ok(())
        } else {
            Err(SyncError::Backend(format!(
                "WebDAV DELETE {clean} returned HTTP {status}"
            )))
        }
    }

    fn test_connection(&self) -> SyncResult<()> {
        let url = format!("{}/", self.url_for_rel("").trim_end_matches('/'));
        let _ = self.run_raw("MKCOL", &url, &[], &[])?;
        let (status, _) = self.run_raw("PROPFIND", &url, &[("Depth", "0")], &[])?;
        if (200..300).contains(&status) {
            Ok(())
        } else {
            Err(SyncError::Backend(format!(
                "WebDAV connection check returned HTTP {status}"
            )))
        }
    }
}
