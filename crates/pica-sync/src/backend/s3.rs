//! S3-compatible object storage backend authenticated via pure-Rust AWS SigV4.

use std::collections::BTreeMap;

use chrono::Utc;
use secrecy::{ExposeSecret as _, SecretString};
use ureq::http::{Method, Request};
use url::Url;

use super::{
    MAX_OBJECT_BYTES, SyncBackend, build_http_agent, child_text, sanitize_key, uri_encode_segment,
    validate_endpoint_scheme,
};
use crate::crypto::{hex_encode, hmac_sha256, sha256_hex};
use crate::error::{SyncError, SyncResult};

/// S3-compatible object storage backend authenticated via pure-Rust AWS SigV4.
pub struct S3Backend {
    agent: ureq::Agent,
    endpoint: Url,
    region: String,
    bucket: String,
    prefix: String,
    access_key_id: String,
    secret_access_key: SecretString,
    path_style: bool,
}

impl std::fmt::Debug for S3Backend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("S3Backend")
            .field("endpoint", &self.endpoint.as_str())
            .field("region", &self.region)
            .field("bucket", &self.bucket)
            .field("prefix", &self.prefix)
            .field("path_style", &self.path_style)
            .finish_non_exhaustive()
    }
}

impl S3Backend {
    /// Constructs a validated S3 backend (requires HTTPS unless loopback for tests).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        endpoint: &str,
        region: &str,
        bucket: &str,
        prefix: &str,
        access_key_id: &str,
        secret_access_key: SecretString,
        path_style: bool,
    ) -> SyncResult<Self> {
        let parsed = Url::parse(endpoint.trim())
            .map_err(|e| SyncError::InvalidConfig(format!("invalid S3 endpoint URL: {e}")))?;
        validate_endpoint_scheme(&parsed, "S3")?;
        if bucket.trim().is_empty() {
            return Err(SyncError::InvalidConfig(
                "S3 bucket name cannot be empty".into(),
            ));
        }
        if access_key_id.trim().is_empty() || secret_access_key.expose_secret().is_empty() {
            return Err(SyncError::MissingCredential(
                "S3 Access Key ID and Secret Access Key are required".into(),
            ));
        }
        let region = if region.trim().is_empty() {
            "auto".to_owned()
        } else {
            region.trim().to_owned()
        };
        Ok(Self {
            agent: build_http_agent(),
            endpoint: parsed,
            region,
            bucket: bucket.trim().to_owned(),
            prefix: prefix.trim_matches('/').to_owned(),
            access_key_id: access_key_id.trim().to_owned(),
            secret_access_key,
            path_style,
        })
    }

    fn full_key(&self, key: &str) -> SyncResult<String> {
        let clean = sanitize_key(key)?;
        if self.prefix.is_empty() {
            Ok(clean)
        } else {
            Ok(format!("{}/{clean}", self.prefix))
        }
    }

    fn strip_prefix<'a>(&self, full: &'a str) -> Option<&'a str> {
        if self.prefix.is_empty() {
            Some(full)
        } else {
            full.strip_prefix(&format!("{}/", self.prefix))
        }
    }

    fn object_target(&self, object_key: Option<&str>) -> (String, String, String) {
        let base_host = self.endpoint.host_str().unwrap_or("localhost");
        let port_suffix = self
            .endpoint
            .port()
            .map_or(String::new(), |p| format!(":{p}"));
        let (host_header, canonical_uri) = if self.path_style {
            let mut uri = format!("/{}", uri_encode_segment(&self.bucket));
            if let Some(k) = object_key {
                for seg in k.split('/') {
                    uri.push('/');
                    uri.push_str(&uri_encode_segment(seg));
                }
            }
            (format!("{base_host}{port_suffix}"), uri)
        } else {
            let host = format!("{}.{base_host}{port_suffix}", self.bucket);
            let mut uri = String::new();
            if let Some(k) = object_key {
                for seg in k.split('/') {
                    uri.push('/');
                    uri.push_str(&uri_encode_segment(seg));
                }
            } else {
                uri.push('/');
            }
            (host, uri)
        };
        let url = format!("{}://{host_header}{canonical_uri}", self.endpoint.scheme());
        (url, host_header, canonical_uri)
    }

    fn signed_request(
        &self,
        method: &str,
        object_key: Option<&str>,
        query: &[(&str, &str)],
        payload: &[u8],
    ) -> SyncResult<(u16, Vec<u8>)> {
        let (base_url, host_header, canonical_uri) = self.object_target(object_key);
        let mut sorted_q: Vec<(String, String)> = query
            .iter()
            .map(|(k, v)| (uri_encode_segment(k), uri_encode_segment(v)))
            .collect();
        sorted_q.sort();
        let canonical_query = sorted_q
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("&");
        let full_url = if canonical_query.is_empty() {
            base_url
        } else {
            format!("{base_url}?{canonical_query}")
        };

        let now = Utc::now();
        let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
        let date_stamp = now.format("%Y%m%d").to_string();
        let payload_hash = sha256_hex(payload);

        let canonical_headers = format!(
            "host:{host_header}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{amz_date}\n"
        );
        let signed_headers = "host;x-amz-content-sha256;x-amz-date";
        let canonical_request = format!(
            "{method}\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
        );

        let credential_scope = format!("{date_stamp}/{}/s3/aws4_request", self.region);
        let string_to_sign = format!(
            "AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{}",
            sha256_hex(canonical_request.as_bytes())
        );

        let k_secret = format!("AWS4{}", self.secret_access_key.expose_secret());
        let k_date = hmac_sha256(k_secret.as_bytes(), date_stamp.as_bytes());
        let k_region = hmac_sha256(&k_date, self.region.as_bytes());
        let k_service = hmac_sha256(&k_region, b"s3");
        let k_signing = hmac_sha256(&k_service, b"aws4_request");
        let signature = hex_encode(&hmac_sha256(&k_signing, string_to_sign.as_bytes()));

        let authorization = format!(
            "AWS4-HMAC-SHA256 Credential={}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}",
            self.access_key_id
        );

        let parsed_method = Method::from_bytes(method.as_bytes())
            .map_err(|e| SyncError::Backend(format!("invalid HTTP method: {e}")))?;
        let req = Request::builder()
            .method(parsed_method)
            .uri(&full_url)
            .header("Host", &host_header)
            .header("x-amz-date", &amz_date)
            .header("x-amz-content-sha256", &payload_hash)
            .header("Authorization", &authorization)
            .body(payload.to_vec())
            .map_err(|e| SyncError::Backend(format!("build S3 request: {e}")))?;

        let mut resp = self
            .agent
            .run(req)
            .map_err(|e| SyncError::Backend(format!("S3 {method} failed: {e}")))?;
        let status = resp.status().as_u16();
        let body = if method == "HEAD" {
            Vec::new()
        } else {
            resp.body_mut()
                .with_config()
                .limit(MAX_OBJECT_BYTES)
                .read_to_vec()
                .map_err(|e| SyncError::Backend(format!("read S3 body: {e}")))?
        };
        Ok((status, body))
    }
}

type S3ListPage = (Vec<(String, u64)>, Option<String>);

pub(super) fn parse_s3_list_xml(xml: &str) -> SyncResult<S3ListPage> {
    let doc = roxmltree::Document::parse(xml)
        .map_err(|e| SyncError::Backend(format!("invalid S3 ListObjectsV2 XML: {e}")))?;
    let mut items = Vec::new();
    for node in doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case("Contents"))
    {
        if let Some(key) = child_text(node, "Key") {
            let size = child_text(node, "Size")
                .and_then(|s| s.trim().parse::<u64>().ok())
                .unwrap_or(0);
            items.push((key, size));
        }
    }
    let truncated = child_text(doc.root_element(), "IsTruncated")
        .is_some_and(|s| s.trim().eq_ignore_ascii_case("true"));
    let next = if truncated {
        child_text(doc.root_element(), "NextContinuationToken")
    } else {
        None
    };
    Ok((items, next))
}

impl SyncBackend for S3Backend {
    fn put_object(&self, key: &str, bytes: &[u8]) -> SyncResult<()> {
        let full = self.full_key(key)?;
        let (status, body) = self.signed_request("PUT", Some(&full), &[], bytes)?;
        if (200..300).contains(&status) {
            Ok(())
        } else {
            Err(SyncError::Backend(format!(
                "S3 PUT {full} returned HTTP {status}: {}",
                String::from_utf8_lossy(&body)
            )))
        }
    }

    fn get_object(&self, key: &str) -> SyncResult<Option<Vec<u8>>> {
        let full = self.full_key(key)?;
        let (status, body) = self.signed_request("GET", Some(&full), &[], &[])?;
        if status == 404 {
            Ok(None)
        } else if (200..300).contains(&status) {
            Ok(Some(body))
        } else {
            Err(SyncError::Backend(format!(
                "S3 GET {full} returned HTTP {status}"
            )))
        }
    }

    fn head_object(&self, key: &str) -> SyncResult<bool> {
        let full = self.full_key(key)?;
        let (status, _) = self.signed_request("HEAD", Some(&full), &[], &[])?;
        if status == 404 {
            Ok(false)
        } else if (200..300).contains(&status) {
            Ok(true)
        } else {
            Err(SyncError::Backend(format!(
                "S3 HEAD {full} returned HTTP {status}"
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
        let norm = prefix.trim_start_matches('/');
        let full_prefix = if self.prefix.is_empty() {
            norm.to_owned()
        } else if norm.is_empty() {
            format!("{}/", self.prefix)
        } else {
            format!("{}/{norm}", self.prefix)
        };
        let mut results: BTreeMap<String, u64> = BTreeMap::new();
        let mut continuation: Option<String> = None;
        loop {
            let mut query: Vec<(&str, &str)> = vec![("list-type", "2")];
            if !full_prefix.is_empty() {
                query.push(("prefix", &full_prefix));
            }
            if let Some(ref tok) = continuation {
                query.push(("continuation-token", tok.as_str()));
            }
            let (status, body) = self.signed_request("GET", None, &query, &[])?;
            if !(200..300).contains(&status) {
                return Err(SyncError::Backend(format!(
                    "S3 ListObjectsV2 returned HTTP {status}: {}",
                    String::from_utf8_lossy(&body)
                )));
            }
            let xml = String::from_utf8_lossy(&body);
            let (entries, next_tok) = parse_s3_list_xml(&xml)?;
            for (raw_key, size) in entries {
                if let Some(stripped) = self.strip_prefix(&raw_key)
                    && stripped.starts_with(norm)
                {
                    results.insert(stripped.to_owned(), size);
                }
            }
            continuation = next_tok;
            if continuation.is_none() {
                break;
            }
        }
        Ok(results.into_iter().collect())
    }

    fn delete_object(&self, key: &str) -> SyncResult<()> {
        let full = self.full_key(key)?;
        let (status, _) = self.signed_request("DELETE", Some(&full), &[], &[])?;
        if (200..300).contains(&status) || status == 404 {
            Ok(())
        } else {
            Err(SyncError::Backend(format!(
                "S3 DELETE {full} returned HTTP {status}"
            )))
        }
    }

    fn test_connection(&self) -> SyncResult<()> {
        let query = [("list-type", "2"), ("max-keys", "1")];
        let (status, body) = self.signed_request("GET", None, &query, &[])?;
        if (200..300).contains(&status) {
            Ok(())
        } else {
            Err(SyncError::Backend(format!(
                "S3 bucket check returned HTTP {status}: {}",
                String::from_utf8_lossy(&body)
            )))
        }
    }
}
