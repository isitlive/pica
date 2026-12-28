#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use crate::release::PackageKind;
use crate::testing::{Canned, Server};
use crate::transport;

fn package(data: &[u8]) -> ReleasePackage {
    ReleasePackage {
        kind: PackageKind::WindowsZip,
        name: "Pica-1.0.0-windows-x86_64.zip".to_owned(),
        url: "https://github.com/isitlive/pica/releases/download/v1.0.0/Pica-1.0.0-windows-x86_64.zip".to_owned(),
        bytes: data.len() as u64,
        digest: Sha256::digest(data).into(),
    }
}

#[test]
fn verified_stream_is_published_once_and_reused_only_if_identical() {
    let directory = tempfile::tempdir().unwrap();
    let data = vec![15; 3 * BLOCK_BYTES + 7];
    let server = Server::start(vec![Canned::bytes(200, data.clone())]).unwrap();
    let agent = transport::agent(false);
    let mut steps = Vec::new();
    let asset = package(&data);
    let path = asset
        .save_with(
            directory.path(),
            &DownloadControl::default(),
            |p| {
                steps.push(p);
                true
            },
            || {
                let response = fetch_with(&agent, &format!("{}/download", server.base()))?;
                Ok(response.into_body().into_reader())
            },
        )
        .unwrap();
    assert!(steps.len() > 3 && steps.is_sorted());
    assert_eq!(steps.last(), Some(&asset.bytes));
    assert_eq!(path, directory.path().join(asset.file_name()));
    assert_eq!(fs::read(&path).unwrap(), data);
    let seen = server.seen();
    assert_eq!(seen.len(), 1);
    assert!(seen[0].header("authorization").is_none());
    assert!(seen[0].header("cookie").is_none());
    assert_eq!(seen[0].header("accept-encoding"), Some("identity"));

    let offline = || -> Result<&'static [u8], DownloadError> { panic!("unexpected request") };
    assert_eq!(
        asset.save_with(
            directory.path(),
            &DownloadControl::default(),
            |_| true,
            offline
        ),
        Ok(path.clone())
    );
    let existing = vec![0; data.len()];
    fs::write(&path, &existing).unwrap();
    assert_eq!(
        asset.save_with(
            directory.path(),
            &DownloadControl::default(),
            |_| true,
            offline
        ),
        Err(DownloadError::Conflict)
    );
    assert_eq!(fs::read(&path).unwrap(), existing);
}

#[test]
fn rechecking_a_download_rejects_missing_renamed_changed_and_linked_files() {
    let directory = tempfile::tempdir().unwrap();
    let asset = package(b"update");
    let path = directory.path().join(asset.file_name());
    assert!(asset.verify_download(&path).is_err());
    fs::write(&path, b"update").unwrap();
    assert_eq!(asset.verify_download(&path), Ok(()));
    let other = directory.path().join("other.msi");
    fs::rename(&path, &other).unwrap();
    assert!(asset.verify_download(&other).is_err());
    fs::write(&path, b"tamper").unwrap();
    assert!(asset.verify_download(&path).is_err());
    fs::remove_file(&path).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(other, &path).unwrap();
        assert!(asset.verify_download(&path).is_err());
    }
}

#[test]
fn wrong_length_digest_cancellation_and_network_failure_remove_partial_files() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let data = vec![0xaa; 2 * BLOCK_BYTES + 2];
    let asset = package(&data);
    for body in [
        vec![0xaa; 2],
        vec![0; data.len()],
        vec![0xaa; data.len() + 1],
    ] {
        assert_eq!(
            asset.save_with(
                dir,
                &DownloadControl::default(),
                |_| true,
                || Ok(body.as_slice())
            ),
            Err(DownloadError::Integrity)
        );
    }
    assert_eq!(
        asset.save_with(
            dir,
            &DownloadControl::default(),
            |n| n < BLOCK_BYTES as u64,
            || Ok(data.as_slice())
        ),
        Err(DownloadError::Cancelled),
    );
    assert_eq!(
        asset.save_with(
            dir,
            &DownloadControl::default(),
            |_| false,
            || -> Result<&[u8], _> { panic!("cancelled before fetch") }
        ),
        Err(DownloadError::Cancelled),
    );
    assert_eq!(
        asset.save_with(
            dir,
            &DownloadControl::default(),
            |_| true,
            || -> Result<&[u8], _> { Err(DownloadError::Network) }
        ),
        Err(DownloadError::Network),
    );
    assert_eq!(fs::read_dir(dir).unwrap().count(), 0);
}

#[test]
fn a_destination_created_during_transfer_is_never_overwritten() {
    let directory = tempfile::tempdir().unwrap();
    let asset = package(b"update");
    let path = directory.path().join(asset.file_name());
    assert_eq!(
        asset.save_with(
            directory.path(),
            &DownloadControl::default(),
            |_| true,
            || {
                fs::write(&path, b"other").unwrap();
                Ok(&b"update"[..])
            }
        ),
        Err(DownloadError::Conflict),
    );
    assert_eq!(fs::read(&path).unwrap(), b"other");
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
}

#[test]
#[cfg(unix)]
fn a_symlink_to_an_identical_file_is_not_a_verified_package() {
    let directory = tempfile::tempdir().unwrap();
    let asset = package(b"data");
    let path = directory.path().join(asset.file_name());
    let original = directory.path().join("original");
    fs::write(&original, b"data").unwrap();
    std::os::unix::fs::symlink(&original, &path).unwrap();
    assert_eq!(
        asset.save_with(
            directory.path(),
            &DownloadControl::default(),
            |_| true,
            || Ok(&b"data"[..])
        ),
        Err(DownloadError::Conflict),
    );
    assert!(path.is_symlink());
}

#[test]
fn only_github_release_storage_is_accepted_for_a_single_redirect() {
    let asset =
        "release-assets.githubusercontent.com/github-production-release-asset/12/abcd?sig=test";
    assert!(allowed_asset_url(&format!("https://{asset}")));
    for url in [
        format!("http://{asset}"),
        format!("https://token@{asset}"),
        format!("https://{asset}#fragment"),
        format!("https://{ASSET_HOST}:8443/github-production-release-asset/12/test"),
        format!("https://{ASSET_HOST}/other/"),
        format!("https://{ASSET_HOST}.invalid/github-production-release-asset/12/test"),
        format!("https://{ASSET_HOST}@example.org/github-production-release-asset/12/test"),
    ] {
        assert!(!allowed_asset_url(&url), "{url}");
    }
    let server = Server::start(vec![
        Canned::bytes(302, vec![]).with_header("Location", "https://example.org/asset?secret"),
        Canned::bytes(206, vec![1]),
        Canned::bytes(404, vec![]),
    ])
    .unwrap();
    let agent = transport::agent(false);
    let url = server.base();
    for error in [
        DownloadError::Redirect,
        DownloadError::Network,
        DownloadError::Network,
    ] {
        assert_eq!(fetch_with(&agent, url).unwrap_err(), error);
    }
    assert_eq!(server.seen().len(), 3);
}

#[test]
fn window_exit_unlinks_the_partial_file_without_waiting_for_the_network() {
    use std::sync::mpsc;
    let dir = tempfile::tempdir().unwrap();
    let directory = dir.path();
    let asset = package(b"data");
    let control = DownloadControl::default();
    let other = directory.join(".pica-unrelated.part");
    fs::write(&other, b"never touch").unwrap();
    let (started, ready) = mpsc::channel();
    let (resume, paused) = mpsc::channel();
    std::thread::scope(|scope| {
        let asset = &asset;
        let token = &control;
        let download = scope.spawn(move || {
            asset.save_with(
                directory,
                token,
                |_| true,
                || {
                    started.send(()).unwrap();
                    paused.recv_timeout(Duration::from_secs(5)).unwrap();
                    Ok(&b"data"[..])
                },
            )
        });
        ready.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(fs::read_dir(directory).unwrap().count(), 2);
        control.cancel();
        assert_eq!(fs::read_dir(directory).unwrap().count(), 1);
        resume.send(()).unwrap();
        assert_eq!(download.join().unwrap(), Err(DownloadError::Cancelled));
    });
    assert_eq!(fs::read_dir(directory).unwrap().count(), 1);
    assert_eq!(fs::read(&other).unwrap(), b"never touch");
    assert!(control.is_cancelled());
}

use crate::testing::closed_port;

fn release(tag: &str, url: &str) -> String {
    serde_json::json!({
        "tag_name": tag,
        "html_url": url,
        "draft": false,
        "prerelease": false
    })
    .to_string()
}

#[test]
fn only_a_newer_stable_release_is_an_update() {
    let newer = evaluate(
        "0.1.0",
        &release(
            "v0.2.0",
            "https://github.com/isitlive/pica/releases/tag/v0.2.0",
        ),
    )
    .expect("newer release");
    assert!(newer.is_update_available());
    assert_eq!(newer.latest, Version::new(0, 2, 0));

    for current in ["0.2.0", "0.3.0"] {
        let check = evaluate(
            current,
            &release(
                "v0.2.0",
                "https://github.com/isitlive/pica/releases/tag/v0.2.0",
            ),
        )
        .expect("same or older release");
        assert!(!check.is_update_available());
    }
}

#[test]
fn drafts_prereleases_and_malformed_versions_are_not_stable_updates() {
    let url = "https://github.com/isitlive/pica/releases/tag/v0.2.0";
    for flag in ["draft", "prerelease"] {
        let json = format!("{{\"tag_name\":\"v0.2.0\",\"html_url\":\"{url}\",\"{flag}\":true}}");
        assert!(matches!(
            evaluate("0.1.0", &json),
            Err(UpdateError::InvalidMetadata(_))
        ));
    }
    for (current, tag) in [
        ("not-a-version", "v0.2.0"),
        ("0.1.0", "latest"),
        ("0.1.0", "v0.2.0-beta.1"),
    ] {
        assert!(matches!(
            evaluate(current, &release(tag, url)),
            Err(UpdateError::InvalidMetadata(_))
        ));
    }
}

#[test]
fn release_links_cannot_leave_the_repository_or_inject_controls() {
    for url in [
        "https://github.com.example.com/isitlive/pica/releases/tag/v2",
        "https://github.com/isitlive/other/releases/tag/v2",
        "http://github.com/isitlive/pica/releases/tag/v2",
        "https://github.com/isitlive/pica/releases/",
        "https://github.com/isitlive/pica/releases/tag/v2\nhttps://evil.example",
        "https://github.com/isitlive/pica/releases/tag/v9.9.9",
    ] {
        assert!(
            matches!(
                evaluate("0.1.0", &release("v0.2.0", url)),
                Err(UpdateError::InvalidMetadata(_))
            ),
            "{url}"
        );
    }
}

#[test]
fn malformed_json_is_an_error_without_echoing_its_contents() {
    let error = evaluate("0.1.0", "secret response body").expect_err("invalid JSON");
    assert!(matches!(error, UpdateError::InvalidMetadata(_)));
    assert!(!error.to_string().contains("secret response body"));
}

#[test]
fn http_rate_limits_and_redirects_are_not_followed() {
    let server = Server::start(vec![
        Canned::bytes(302, b"not a release".to_vec()).with_header("Location", "/redirected"),
        Canned::bytes(429, b"not a release".to_vec()),
    ])
    .expect("start loopback server");
    let endpoint = format!("{}/release", server.base());
    for status in [302, 429] {
        assert!(matches!(
            fetch_latest_from(&endpoint),
            Err(UpdateError::HttpStatus(returned)) if returned == status
        ));
    }
    assert_eq!(server.seen().len(), 2);
    assert_eq!(
        server.seen()[0].header("user-agent"),
        Some(RELEASE_USER_AGENT)
    );
}

#[test]
fn responses_stop_at_the_fixed_size_limit() {
    let server = Server::start(vec![
        Canned::bytes(200, vec![b' '; MAX_RESPONSE_BYTES as usize]),
        Canned::bytes(200, vec![b' '; MAX_RESPONSE_BYTES as usize + 1]),
    ])
    .expect("start loopback server");
    let endpoint = format!("{}/release", server.base());
    assert_eq!(
        fetch_latest_from(&endpoint).unwrap().len() as u64,
        MAX_RESPONSE_BYTES
    );
    assert!(matches!(
        fetch_latest_from(&endpoint),
        Err(UpdateError::ResponseTooLarge)
    ));
}

#[test]
fn non_utf8_bodies_are_invalid_metadata() {
    let server =
        Server::start(vec![Canned::bytes(200, vec![0xff])]).expect("start loopback server");
    let endpoint = format!("{}/release", server.base());
    assert!(matches!(
        fetch_latest_from(&endpoint),
        Err(UpdateError::InvalidMetadata(_))
    ));
}

#[test]
fn an_offline_endpoint_is_a_transport_error() {
    let port = closed_port().expect("reserve local address");
    let endpoint = format!("http://127.0.0.1:{port}/release");
    assert!(matches!(
        fetch_latest_from(&endpoint),
        Err(UpdateError::Transport(_))
    ));
}
use crate::release::evaluate_for;
use serde_json::json;

fn asset(name: &str) -> serde_json::Value {
    json!({
        "name": name, "size": 1234, "state": "uploaded",
        "browser_download_url": format!("{RELEASES_URL}/download/v1.0.0/{name}"),
        "digest": format!("sha256:{}", "aB".repeat(32)),
    })
}

fn response(assets: &[serde_json::Value]) -> String {
    json!({
        "tag_name": "v1.0.0",
        "html_url": format!("{RELEASES_URL}/tag/v1.0.0"),
        "assets": assets,
    })
    .to_string()
}

#[test]
fn native_packages_match_their_own_architecture_and_installation_type() {
    let cases = [
        ("macos", "aarch64", false, "Pica-1.0.0-arm64.dmg"),
        ("windows", "x86_64", true, "Pica-1.0.0-windows-x86_64.msi"),
        ("windows", "x86_64", false, "Pica-1.0.0-windows-x86_64.zip"),
        ("linux", "x86_64", true, "Pica-1.0.0-linux-amd64.deb"),
        ("linux", "x86_64", false, "Pica-1.0.0-linux-x86_64.tar.gz"),
    ];
    let json = response(&cases.iter().map(|case| asset(case.3)).collect::<Vec<_>>());
    for (os, arch, installed, name) in cases {
        let target = target_for(os, arch, installed);
        let check = evaluate_for("0.1.0", &json, target).unwrap();
        let package = check.package.expect("native package");
        assert_eq!(package.file_name(), name);
        assert_eq!(package.digest, [0xab; 32]);
        assert_eq!(package.size(), 1234);
        for version in ["1.0.0", "1.0.0+local", "2.0.0"] {
            let check = evaluate_for(version, &json, target).unwrap();
            assert!(!check.is_update_available());
            assert!(check.package.is_none());
        }
    }
    assert!(target_for("macos", "x86_64", false).is_none());
    let intel_check = evaluate_for("0.9.0", &json, target_for("macos", "x86_64", false)).unwrap();
    assert!(intel_check.is_update_available());
    assert!(intel_check.package.is_none());
    for os in ["freebsd", "windows", "linux"] {
        let target = target_for(os, "aarch64", false);
        let check = evaluate_for("0.9.0", &json, target).unwrap();
        assert!(check.is_update_available());
        assert!(check.package.is_none());
    }
}

#[test]
fn incomplete_ambiguous_or_misdirected_assets_fall_back_to_the_release_page() {
    let target = target_for("macos", "aarch64", false);
    let valid = asset("Pica-1.0.0-arm64.dmg");
    let mut cases = vec![vec![], vec![valid.clone(), valid.clone()]];
    for (field, value) in [
        ("name", json!("../Pica-1.0.0-arm64.dmg")),
        ("state", json!("starter")),
        ("size", json!(0)),
        ("size", json!(MAX_PACKAGE_BYTES + 1)),
        ("digest", json!(null)),
        ("digest", json!("sha256:01")),
        ("digest", json!(format!("sha256:{}", "中1".repeat(16)))),
        ("digest", json!(format!("sha256:{}", "z0".repeat(32)))),
        (
            "browser_download_url",
            json!("https://github.com/other/repo/download/evil"),
        ),
        (
            "browser_download_url",
            json!(format!(
                "{RELEASES_URL}/download/v2.0.0/Pica-1.0.0-arm64.dmg"
            )),
        ),
    ] {
        let mut bad = valid.clone();
        bad[field] = value;
        cases.push(vec![bad]);
    }
    for case in cases {
        let check = evaluate_for("0.9.0", &response(&case), target).unwrap();
        assert!(
            check.is_update_available() && check.package.is_none(),
            "{case:?}"
        );
    }
}
