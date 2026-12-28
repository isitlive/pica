//! Anonymous stable-release checks and native packages for Pica.
//!
//! Only the official latest-release endpoint determines the package size,
//! SHA-256 and URL. Downloading is a separate explicit operation.

use crate::{lock_or_recover, transport};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use ureq::http::{Response, Uri};

#[cfg(test)]
#[path = "release_tests.rs"]
mod tests;

/// The only metadata endpoint the built-in checker contacts.
pub const LATEST_RELEASE_URL: &str = "https://api.github.com/repos/isitlive/pica/releases/latest";
/// The repository release page a result may link to.
pub const RELEASES_URL: &str = "https://github.com/isitlive/pica/releases";
/// Official bilingual documentation website hosted on GitHub Pages.
pub const DOCS_URL: &str = "https://isitlive.github.io/pica/";
/// Zero-cost macOS install and update command (HTTPS + SHA-256 verified, no browser quarantine).
pub const MACOS_INSTALL_COMMAND: &str =
    "curl -fsSL https://isitlive.github.io/pica/install-macos.sh | bash";
/// Homebrew Cask install command for macOS (`isitlive/homebrew-tap`).
pub const MACOS_BREW_INSTALL_COMMAND: &str = "brew install --cask isitlive/tap/pica";
/// Homebrew Cask upgrade command for macOS.
pub const MACOS_BREW_UPGRADE_COMMAND: &str = "brew upgrade --cask pica";

const MAX_RESPONSE_BYTES: u64 = 256 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
const RELEASE_URL_PREFIX: &str = "https://github.com/isitlive/pica/releases/tag/";
const RELEASE_USER_AGENT: &str = concat!("Pica/", env!("CARGO_PKG_VERSION"));

/// A checked release and its relationship to the running version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateCheck {
    /// The running version.
    pub current: Version,
    /// The newest stable version returned by GitHub.
    pub latest: Version,
    /// A validated HTTPS GitHub Releases page.
    pub release_url: String,
    /// A complete, digest-pinned package for this installation, when newer.
    pub package: Option<ReleasePackage>,
}

impl UpdateCheck {
    /// Whether the stable release is newer than the running version.
    #[must_use]
    pub fn is_update_available(&self) -> bool {
        self.latest.cmp_precedence(&self.current).is_gt()
    }
}

/// Why a release check could not produce a trustworthy result.
#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    /// The machine is offline, the request timed out, or the transport failed.
    #[error("release transport unavailable: {0}")]
    Transport(String),
    /// GitHub returned an HTTP error status.
    #[error("release endpoint returned HTTP {0}")]
    HttpStatus(u16),
    /// The response was not a supported stable-release record.
    #[error("invalid release metadata: {0}")]
    InvalidMetadata(String),
    /// The response exceeded the fixed memory bound.
    #[error("release metadata exceeds the size limit")]
    ResponseTooLarge,
}

#[derive(Deserialize)]
struct ReleaseRecord {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

/// Checks GitHub for the latest stable release, using the running crate version.
///
/// # Errors
///
/// Returns a transport, status, size-limit or metadata error. No error contains
/// response bodies, so a server cannot inject its content into logs.
pub fn check_latest() -> Result<UpdateCheck, UpdateError> {
    check_version(env!("CARGO_PKG_VERSION"))
}

/// Checks GitHub for a stable release newer than `current`.
///
/// # Errors
///
/// See [`check_latest`]. This function blocks and must run off the UI thread.
pub fn check_version(current: &str) -> Result<UpdateCheck, UpdateError> {
    let json = fetch_latest()?;
    evaluate(current, &json)
}

/// Evaluates an already bounded JSON response without performing network I/O.
///
/// # Errors
///
/// Rejects an invalid current version, malformed JSON, drafts, prereleases,
/// invalid SemVer tags and release URLs outside this repository.
pub fn evaluate(current: &str, json: &str) -> Result<UpdateCheck, UpdateError> {
    evaluate_for(current, json, native_target())
}

/// Simulates a portable or installed copy in cross-platform UI tests.
///
/// # Errors
/// Returns the same metadata validation errors as [`evaluate`].
#[cfg(feature = "test-support")]
pub fn evaluate_test_target(
    current: &str,
    json: &str,
    os: &str,
    arch: &str,
    installed: bool,
) -> Result<UpdateCheck, UpdateError> {
    evaluate_for(current, json, target_for(os, arch, installed))
}

fn evaluate_for(
    current: &str,
    json: &str,
    target: Option<Target>,
) -> Result<UpdateCheck, UpdateError> {
    let current = parse_version(current)?;
    let record: ReleaseRecord = serde_json::from_str(json).map_err(|_| {
        UpdateError::InvalidMetadata("release metadata response is not valid JSON".to_owned())
    })?;
    if record.draft || record.prerelease {
        return Err(UpdateError::InvalidMetadata(
            "the latest stable endpoint returned a draft or prerelease".to_owned(),
        ));
    }
    let latest = parse_version(&record.tag_name)?;
    if !latest.pre.is_empty() {
        return Err(UpdateError::InvalidMetadata(
            "the release tag is not a stable SemVer version".to_owned(),
        ));
    }
    let expected_url = format!("{RELEASE_URL_PREFIX}{}", record.tag_name);
    if record.html_url != expected_url {
        return Err(UpdateError::InvalidMetadata(
            "release URL does not match this repository and tag".to_owned(),
        ));
    }
    let package = target
        .filter(|_| latest.cmp_precedence(&current).is_gt())
        .and_then(|target| target.select(&latest, &record.tag_name, &record.assets));
    Ok(UpdateCheck {
        package,
        current,
        latest,
        release_url: record.html_url,
    })
}

fn parse_version(input: &str) -> Result<Version, UpdateError> {
    Version::parse(input.strip_prefix('v').unwrap_or(input))
        .map_err(|error| UpdateError::InvalidMetadata(error.to_string()))
}

fn fetch_latest() -> Result<String, UpdateError> {
    fetch_latest_from(LATEST_RELEASE_URL)
}

fn fetch_latest_from(endpoint: &str) -> Result<String, UpdateError> {
    // The release checker always makes a direct connection with a 5 s timeout.
    let agent = transport::agent_with(REQUEST_TIMEOUT, false, RELEASE_USER_AGENT);
    let mut response = agent
        .get(endpoint)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .call()
        .map_err(|error| UpdateError::Transport(error.to_string()))?;
    if response.status() != 200 {
        return Err(UpdateError::HttpStatus(response.status().as_u16()));
    }
    let bytes = response
        .body_mut()
        .with_config()
        .limit(MAX_RESPONSE_BYTES)
        .read_to_vec()
        .map_err(|error| match error {
            ureq::Error::BodyExceedsLimit(_) => UpdateError::ResponseTooLarge,
            error => UpdateError::Transport(error.to_string()),
        })?;
    String::from_utf8(bytes).map_err(|error| UpdateError::InvalidMetadata(error.to_string()))
}

// ── download.rs ─────────────────────────────────────────────────────────────────
// A package is downloaded outside the editor, in the destination directory.
// The final name appears only after the body, size and digest have been checked.

const ASSET_HOST: &str = "release-assets.githubusercontent.com";
const BLOCK_BYTES: usize = 64 * 1024;

/// A failed download leaves the running app and existing files alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DownloadError {
    /// The user cancelled the operation.
    #[error("download cancelled")]
    Cancelled,
    /// The transport failed, stalled or returned a non-success status.
    #[error("could not download the release package")]
    Network,
    /// The server tried to move the download outside GitHub release storage.
    #[error("unexpected release download destination")]
    Redirect,
    /// The package contents differ from GitHub's release metadata.
    #[error("release package size or SHA-256 mismatch")]
    Integrity,
    /// A different file already has this name, or the name is a link.
    #[error("the destination already contains a different file")]
    Conflict,
    /// The package could not be saved to local storage.
    #[error("could not save the release package")]
    Storage,
}

/// Shared by one download and the window that owns it. The owner can unlink
/// its own partial file on exit even if the worker is blocked in a network read.
#[derive(Default)]
pub struct DownloadControl {
    cancelled: AtomicBool,
    partial: Mutex<Option<tempfile::TempPath>>,
}

impl DownloadControl {
    /// Cancel this transfer and release its temporary name, never the destination.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        let partial = lock_or_recover(&self.partial).take();
        drop(partial);
    }

    /// Whether the user or the owning window has cancelled the transfer.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    fn stage(
        &self,
        path: tempfile::TempPath,
        write: impl FnOnce() -> Result<(), DownloadError>,
    ) -> Result<tempfile::TempPath, DownloadError> {
        {
            let mut slot = lock_or_recover(&self.partial);
            if self.is_cancelled() {
                return Err(DownloadError::Cancelled);
            }
            if slot.is_some() {
                return Err(DownloadError::Storage);
            }
            *slot = Some(path);
        }
        // Never hold the lock across I/O or progress callbacks.
        let result = write();
        let path = lock_or_recover(&self.partial)
            .take()
            .ok_or(DownloadError::Cancelled)?;
        result?;
        Ok(path)
    }
}

impl ReleasePackage {
    /// Streams a package into an existing directory. An identical existing file
    /// can be reused after verification. Different files are never overwritten.
    /// The callback receives the bytes processed, and returns false to cancel.
    /// Run this on a worker. No login, proxy, cookies or editor state are used.
    ///
    /// # Errors
    /// Returns a bounded, URL-free error on failure or cancellation.
    pub fn download_to(
        &self,
        directory: &Path,
        progress: impl FnMut(u64) -> bool,
    ) -> Result<PathBuf, DownloadError> {
        self.download_cancellable(directory, &DownloadControl::default(), progress)
    }

    /// Download with an externally cancellable staging file. Use a separate
    /// [`DownloadControl`] per transfer and cancel it before the window exits.
    ///
    /// # Errors
    /// As for [`Self::download_to`], including cancellation by the owner.
    pub fn download_cancellable(
        &self,
        directory: &Path,
        control: &DownloadControl,
        progress: impl FnMut(u64) -> bool,
    ) -> Result<PathBuf, DownloadError> {
        self.save_with(directory, control, progress, || {
            let response = fetch_package(&self.url)?;
            Ok(response.into_body().into_reader())
        })
    }

    fn save_with<R: Read>(
        &self,
        directory: &Path,
        control: &DownloadControl,
        mut progress: impl FnMut(u64) -> bool,
        fetch: impl FnOnce() -> Result<R, DownloadError>,
    ) -> Result<PathBuf, DownloadError> {
        let mut progress = |bytes| !control.is_cancelled() && progress(bytes);
        if !progress(0) {
            return Err(DownloadError::Cancelled);
        }
        let destination = directory.join(&self.name);
        if self.existing(&destination, &mut progress)? {
            return Ok(destination);
        }

        let tmp = tempfile::Builder::new()
            .prefix(".pica-")
            .suffix(".part")
            .tempfile_in(directory)
            .map_err(|_| DownloadError::Storage)?;
        let (mut file, path) = tmp.into_parts();
        let path = control.stage(path, || {
            let body = fetch()?;
            self.verify(body, &mut file, &mut progress)?;
            file.sync_all().map_err(|_| DownloadError::Storage)
        })?;
        drop(file);
        mark_internet_origin(&path).map_err(|_| DownloadError::Storage)?;
        if !progress(self.bytes) {
            return Err(DownloadError::Cancelled);
        }
        path.persist_noclobber(&destination).map_err(|err| {
            if err.error.kind() == io::ErrorKind::AlreadyExists {
                DownloadError::Conflict
            } else {
                DownloadError::Storage
            }
        })?;
        Ok(destination)
    }

    /// Rechecks an already downloaded package locally before a user-requested
    /// handoff to the OS. Run on a worker, as this reads the whole file.
    ///
    /// # Errors
    /// Rejects missing files, unexpected filenames, symlinks, and changed bytes.
    pub fn verify_download(&self, path: &Path) -> Result<(), DownloadError> {
        if path.file_name() != Some(self.name.as_ref()) || !self.existing(path, |_| true)? {
            return Err(DownloadError::Integrity);
        }
        Ok(())
    }

    fn existing(
        &self,
        path: &Path,
        progress: impl FnMut(u64) -> bool,
    ) -> Result<bool, DownloadError> {
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.is_file() && meta.len() == self.bytes => {
                let file = File::open(path).map_err(|_| DownloadError::Storage)?;
                self.verify(file, io::sink(), progress)
                    .map_err(|error| match error {
                        DownloadError::Cancelled => error,
                        _ => DownloadError::Conflict,
                    })?;
                Ok(true)
            }
            Ok(_) => Err(DownloadError::Conflict),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(_) => Err(DownloadError::Storage),
        }
    }

    fn verify(
        &self,
        mut source: impl Read,
        mut target: impl Write,
        mut progress: impl FnMut(u64) -> bool,
    ) -> Result<(), DownloadError> {
        let mut buffer = vec![0; BLOCK_BYTES];
        let mut digest = Sha256::new();
        let mut total = 0;
        loop {
            if !progress(total) {
                return Err(DownloadError::Cancelled);
            }
            let n = source
                .read(&mut buffer)
                .map_err(|_| DownloadError::Network)?;
            if n == 0 {
                break;
            }
            total += n as u64;
            if total > self.bytes {
                return Err(DownloadError::Integrity);
            }
            digest.update(&buffer[..n]);
            target
                .write_all(&buffer[..n])
                .map_err(|_| DownloadError::Storage)?;
        }
        let actual: [u8; 32] = digest.finalize().into();
        if total != self.bytes || actual != self.digest {
            return Err(DownloadError::Integrity);
        }
        Ok(())
    }
}

fn fetch_package(url: &str) -> Result<Response<ureq::Body>, DownloadError> {
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(15 * 60)))
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_recv_response(Some(Duration::from_secs(20)))
            .http_status_as_error(false)
            .https_only(true)
            .max_redirects(0)
            .user_agent(RELEASE_USER_AGENT)
            .proxy(None)
            .build(),
    );
    fetch_with(&agent, url)
}

fn fetch_with(agent: &ureq::Agent, url: &str) -> Result<Response<ureq::Body>, DownloadError> {
    let get = |url: &str| {
        agent
            .get(url)
            .header("Accept", "application/octet-stream")
            .header("Accept-Encoding", "identity")
            .call()
            .map_err(|_| DownloadError::Network)
    };
    let mut response = get(url)?;
    if matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
        // GitHub returns a short-lived signed URL. Never log it, send credentials
        // to it, or follow further redirects.
        let location = response
            .headers()
            .get("location")
            .and_then(|value| value.to_str().ok())
            .filter(|location| allowed_asset_url(location))
            .ok_or(DownloadError::Redirect)?;
        response = get(location)?;
    }
    match response.status().as_u16() {
        200 => Ok(response),
        300..=399 => Err(DownloadError::Redirect),
        _ => Err(DownloadError::Network),
    }
}

fn allowed_asset_url(location: &str) -> bool {
    !location.contains(['#', '\\'])
        && location.parse::<Uri>().is_ok_and(|uri| {
            uri.scheme_str() == Some("https")
                && uri
                    .authority()
                    .is_some_and(|authority| authority.as_str() == ASSET_HOST)
                && uri.path().starts_with("/github-production-release-asset/")
        })
}

// Keep Windows Mark-of-the-Web on downloaded installers. On macOS, Pica builds
// use ad-hoc signing (not Apple notarized) while already enforcing strict HTTPS
// host allowlisting and exact SHA-256 digest verification above, so we avoid
// stamping an artificial browser `com.apple.quarantine` xattr that would cause
// Gatekeeper to falsely report a verified in-app update as "damaged".
#[cfg(target_os = "windows")]
fn mark_internet_origin(path: &Path) -> io::Result<()> {
    let mut zone = path.as_os_str().to_owned();
    zone.push(":Zone.Identifier");
    fs::write(zone, b"[ZoneTransfer]\r\nZoneId=3\r\n")
}

#[cfg(not(target_os = "windows"))]
fn mark_internet_origin(_: &Path) -> io::Result<()> {
    Ok(())
}

// ── package.rs ─────────────────────────────────────────────────────────────────
// Keep installer identity local. A release cannot supply a path or choose
// another architecture, a different package type, or an unrelated repository.

/// An installed copy should be upgraded by its original installation method.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackageKind {
    /// A macOS disk image containing Pica.app.
    MacDmg,
    /// An in-place, per-user Windows setup program.
    WindowsMsi,
    /// A Windows archive for a portable installation.
    WindowsZip,
    /// A Debian package managed by the system.
    Debian,
    /// A Linux user installation or unpacked portable copy.
    LinuxTar,
}

impl PackageKind {
    /// Formats the user can hand to the operating system for installation.
    /// Portable archives are only revealed in the file manager.
    #[must_use]
    pub const fn is_installer(self) -> bool {
        matches!(self, Self::MacDmg | Self::WindowsMsi | Self::Debian)
    }
}

/// A package authenticated by the metadata from Pica's GitHub release.
/// All fields are private so the downloader never accepts an arbitrary URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleasePackage {
    kind: PackageKind,
    name: String,
    url: String,
    bytes: u64,
    digest: [u8; 32],
}

impl ReleasePackage {
    /// Installation instructions depend on the package format.
    #[must_use]
    pub const fn kind(&self) -> PackageKind {
        self.kind
    }

    /// A locally generated filename with no directory components.
    #[must_use]
    pub fn file_name(&self) -> &str {
        &self.name
    }

    /// Exact size declared by GitHub.
    #[must_use]
    pub const fn size(&self) -> u64 {
        self.bytes
    }
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    #[serde(default)]
    browser_download_url: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    digest: Option<String>,
    #[serde(default)]
    size: u64,
}

const MAX_PACKAGE_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Clone, Copy)]
struct Target {
    kind: PackageKind,
    arch: &'static str,
}

fn native_target() -> Option<Target> {
    // Only the installer and the .deb ship a marker next to the executable.
    // This also works for custom install directories and symlinked launchers.
    let installed = std::env::current_exe().is_ok_and(|exe| {
        exe.with_file_name("pica-installed").is_file()
            || std::fs::canonicalize(&exe)
                .is_ok_and(|canon| canon.with_file_name("pica-installed").is_file())
    });
    target_for(std::env::consts::OS, std::env::consts::ARCH, installed)
}

fn target_for(os: &str, arch: &str, installed: bool) -> Option<Target> {
    use PackageKind::{Debian, LinuxTar, MacDmg, WindowsMsi, WindowsZip};
    let (kind, arch) = match (os, arch, installed) {
        ("macos", "aarch64", _) => (MacDmg, "arm64"),
        ("macos", "x86_64", _) => (MacDmg, "x86_64"),
        ("windows", "x86_64", true) => (WindowsMsi, "x86_64"),
        ("windows", "x86_64", false) => (WindowsZip, "x86_64"),
        ("linux", "x86_64", true) => (Debian, "amd64"),
        ("linux", "x86_64", false) => (LinuxTar, "x86_64"),
        ("linux", "aarch64", false) => (LinuxTar, "aarch64"),
        _ => return None,
    };
    Some(Target { kind, arch })
}

impl Target {
    fn name(self, version: &Version) -> String {
        let arch = self.arch;
        match self.kind {
            PackageKind::MacDmg => format!("Pica-{version}-{arch}.dmg"),
            PackageKind::WindowsMsi => format!("Pica-{version}-windows-{arch}.msi"),
            PackageKind::WindowsZip => format!("Pica-{version}-windows-{arch}.zip"),
            PackageKind::Debian => format!("Pica-{version}-linux-{arch}.deb"),
            PackageKind::LinuxTar => format!("Pica-{version}-linux-{arch}.tar.gz"),
        }
    }

    fn select(self, version: &Version, tag: &str, assets: &[Asset]) -> Option<ReleasePackage> {
        let name = self.name(version);
        let url = format!("{RELEASES_URL}/download/{tag}/{name}");
        let mut matching = assets.iter().filter(|asset| asset.name == name);
        let asset = matching.next()?;
        if matching.next().is_some()
            || asset.state != "uploaded"
            || asset.browser_download_url != url
            || !(1..=MAX_PACKAGE_BYTES).contains(&asset.size)
        {
            return None;
        }
        let digest = parse_digest(asset.digest.as_deref()?)?;
        Some(ReleasePackage {
            kind: self.kind,
            name,
            bytes: asset.size,
            digest,
            url,
        })
    }
}

fn parse_digest(value: &str) -> Option<[u8; 32]> {
    let hex = value.strip_prefix("sha256:")?;
    if hex.len() != 64 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let mut digest = [0; 32];
    for (index, byte) in digest.iter_mut().enumerate() {
        let start = index * 2;
        *byte = u8::from_str_radix(hex.get(start..start + 2)?, 16).ok()?;
    }
    Some(digest)
}
