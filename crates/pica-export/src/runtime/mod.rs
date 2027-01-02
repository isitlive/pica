//! The bundled, locked export runtime: Pandoc, Typst, templates and fonts.
//!
//! The runtime is found in one place only, relative to the running
//! executable, and is used only after its manifest, files, digests and
//! versions check out. There is no environment variable, setting, `PATH`
//! search or user directory that changes this, and nothing is ever downloaded
//! at run time. Anything unexpected is a [`RuntimeStatus`] other than
//! `Ready`, and the export refuses to start (fail closed).

mod manifest;
pub(crate) mod sandbox;
mod verify;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use sha2::{Digest, Sha256};

use crate::error::ExportError;
use crate::pandoc::ExportFormat;
pub(crate) use manifest::{DATA_DIR, FONTS_DIR, RUNTIME_DIR};
pub use manifest::{PANDOC_VERSION, TYPST_VERSION};
use verify::VerifyScope;

/// An installed executable and the version it was verified to report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolInfo {
    /// The absolute path of the bundled executable.
    pub path: PathBuf,
    /// The version it reports, equal to the pinned one.
    pub version: String,
}

/// Whether the bundled Pandoc binary has been verified for this runtime handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PandocVerifyState {
    /// Pandoc passed manifest, digest, and version verification (or is a
    /// `ReadyRuntime::for_tests` handle).
    Verified,
    /// Constructed from a Typst-only check or native-capable `ExportRuntime`;
    /// Pandoc must be verified lazily via `source` before spawning.
    Deferred,
    /// Pure in-process `ReadyRuntime::native()` with no bundled runtime on disk.
    NativeOnly,
}

/// A runtime that passed every check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadyRuntime(Arc<ReadyRuntimeData>);

#[derive(Debug)]
struct ReadyRuntimeData {
    root: PathBuf,
    pandoc: ToolInfo,
    typst: ToolInfo,
    fingerprint: [u8; 32],
    pandoc_verify: PandocVerifyState,
    source: Option<ExportRuntime>,
    #[cfg(all(unix, feature = "test-support"))]
    force_pandoc_subprocess: bool,
}

impl PartialEq for ReadyRuntimeData {
    fn eq(&self, other: &Self) -> bool {
        self.root == other.root
            && self.pandoc == other.pandoc
            && self.typst == other.typst
            && self.fingerprint == other.fingerprint
    }
}

impl Eq for ReadyRuntimeData {}

impl ReadyRuntime {
    /// A pure-Rust runtime handle for native formats (`Html`, `Markdown`,
    /// `Plain`, `Typst`) that require zero external binaries or disk hashing.
    #[must_use]
    pub fn native() -> Self {
        Self::native_inner(PandocVerifyState::NativeOnly, None)
    }

    fn native_with_runtime(source: ExportRuntime) -> Self {
        Self::native_inner(PandocVerifyState::Deferred, Some(source))
    }

    fn native_inner(pandoc_verify: PandocVerifyState, source: Option<ExportRuntime>) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(b"pica-native-export-v1\0");
        hasher.update(env!("CARGO_PKG_VERSION").as_bytes());
        let fingerprint: [u8; 32] = hasher.finalize().into();
        let root = source
            .as_ref()
            .and_then(|rt| rt.root.clone())
            .unwrap_or_default();
        Self(Arc::new(ReadyRuntimeData {
            root,
            pandoc: ToolInfo {
                path: PathBuf::new(),
                version: PANDOC_VERSION.to_owned(),
            },
            typst: ToolInfo {
                path: PathBuf::new(),
                version: TYPST_VERSION.to_owned(),
            },
            fingerprint,
            pandoc_verify,
            source,
            #[cfg(all(unix, feature = "test-support"))]
            force_pandoc_subprocess: false,
        }))
    }

    /// A runtime that was never verified, for fake environments in tests.
    /// Nothing here starts a process; real runs use [`ExportRuntime`].
    #[doc(hidden)]
    #[must_use]
    pub fn for_tests(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        let tool = |name: &str, version: &str| ToolInfo {
            path: root.join("bin").join(name),
            version: version.to_owned(),
        };
        Self(Arc::new(ReadyRuntimeData {
            pandoc: tool("pandoc", PANDOC_VERSION),
            typst: tool("typst", TYPST_VERSION),
            root,
            fingerprint: [0; 32],
            pandoc_verify: PandocVerifyState::Verified,
            source: None,
            #[cfg(all(unix, feature = "test-support"))]
            force_pandoc_subprocess: false,
        }))
    }

    /// Ensures the bundled Pandoc executable has passed manifest, digest, and
    /// version verification before spawning it.
    ///
    /// Returns `Ok(Some(verified))` when bundled Pandoc is verified and ready,
    /// `Ok(None)` when this handle is a pure-Rust [`ReadyRuntime::native()`]
    /// with no bundled runtime installed, or [`ExportError::RuntimeUnavailable`]
    /// if the bundled runtime fails verification.
    pub(crate) fn ensure_pandoc_verified(&self) -> Result<Option<Self>, ExportError> {
        match self.0.pandoc_verify {
            PandocVerifyState::Verified => Ok(Some(self.clone())),
            PandocVerifyState::NativeOnly => Ok(None),
            PandocVerifyState::Deferred => {
                let Some(source) = &self.0.source else {
                    return Err(ExportError::RuntimeUnavailable {
                        detail: "bundled Pandoc has not been verified".to_owned(),
                    });
                };
                match source.verify_pandoc() {
                    RuntimeStatus::Ready(ready) => Ok(Some(ready)),
                    other => Err(ExportError::RuntimeUnavailable {
                        detail: other.problem().unwrap_or("unknown").to_owned(),
                    }),
                }
            }
        }
    }

    #[inline]
    pub(crate) fn force_pandoc_subprocess(&self) -> bool {
        #[cfg(all(unix, feature = "test-support"))]
        {
            self.0.force_pandoc_subprocess
        }
        #[cfg(not(all(unix, feature = "test-support")))]
        {
            false
        }
    }

    /// The bundled Pandoc.
    #[must_use]
    pub fn pandoc(&self) -> &ToolInfo {
        &self.0.pandoc
    }

    /// The bundled Typst, the only PDF engine.
    #[must_use]
    pub fn typst(&self) -> &ToolInfo {
        &self.0.typst
    }

    /// The runtime directory.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.0.root
    }

    pub(crate) fn fingerprint(&self) -> [u8; 32] {
        self.0.fingerprint
    }

    pub(crate) fn data_dir(&self) -> PathBuf {
        self.0.root.join(DATA_DIR)
    }

    pub(crate) fn fonts_dir(&self) -> PathBuf {
        self.0.root.join(FONTS_DIR)
    }
}

/// The health of the bundled runtime.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuntimeStatus {
    /// Versions and digests match this Pica build.
    Ready(ReadyRuntime),
    /// The runtime, or a file it lists, is not installed.
    Missing {
        /// What is absent.
        what: String,
    },
    /// A digest, file type, permission or unlisted file says the install is
    /// damaged.
    Corrupt {
        /// What is wrong.
        what: String,
    },
    /// The versions, schema or platform differ from the ones this Pica pins.
    Incompatible {
        /// What differs.
        what: String,
    },
}

impl RuntimeStatus {
    /// The ready runtime, when there is one.
    #[must_use]
    pub fn ready(&self) -> Option<&ReadyRuntime> {
        match self {
            Self::Ready(ready) => Some(ready),
            _ => None,
        }
    }

    /// The reason the runtime is unusable, for diagnostics.
    #[must_use]
    pub fn problem(&self) -> Option<&str> {
        match self {
            Self::Ready(_) => None,
            Self::Missing { what } | Self::Corrupt { what } | Self::Incompatible { what } => {
                Some(what)
            }
        }
    }
}

/// Where the runtime of an executable at `exe` lives, first match wins: the
/// macOS bundle's `Resources`, the Linux `bin` + `share/pica` installation,
/// then next to the executable for portable packages and development builds.
fn candidates(exe: &Path) -> Vec<PathBuf> {
    let Some(dir) = exe.parent() else {
        return Vec::new();
    };
    let mut found = Vec::new();
    if cfg!(target_os = "macos") {
        found.push(dir.join("../Resources").join(RUNTIME_DIR));
    }
    if cfg!(target_os = "linux") {
        found.push(dir.join("../share/pica").join(RUNTIME_DIR));
    }
    found.push(dir.join(RUNTIME_DIR));
    found
}

/// The first existing candidate; the first one when none exists, so the
/// resulting status names where the runtime was expected.
fn locate(exe: &Path) -> Option<PathBuf> {
    let all = candidates(exe);
    all.iter()
        .find(|candidate| candidate.is_dir())
        .or_else(|| all.first())
        .cloned()
}

#[derive(Default, Debug)]
struct RuntimeCache {
    full: Option<RuntimeStatus>,
    pandoc: Option<RuntimeStatus>,
    typst: Option<RuntimeStatus>,
}

/// The bundled export runtime of this installation, verified lazily per tool
/// and cached.
///
/// Cloning shares the cache. Full verification hashes every installed file, so
/// call [`Self::status_for_format`], [`Self::verify_pandoc`], or
/// [`Self::verify_typst`] when only one converter is needed.
#[derive(Clone, Debug)]
pub struct ExportRuntime {
    root: Option<PathBuf>,
    cache: Arc<Mutex<RuntimeCache>>,
}

impl ExportRuntime {
    /// The runtime next to the running executable. The same instance is
    /// returned for the whole process, so the digests are computed once.
    #[must_use]
    pub fn installed() -> Self {
        static INSTALLED: OnceLock<ExportRuntime> = OnceLock::new();
        INSTALLED
            .get_or_init(|| {
                let exe = std::env::current_exe().and_then(std::fs::canonicalize).ok();
                Self::new(exe.as_deref().and_then(locate))
            })
            .clone()
    }

    /// A runtime at an explicit directory. This is the test and packaging
    /// seam; no user-facing setting, flag or variable reaches it.
    #[doc(hidden)]
    #[must_use]
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self::new(Some(root.into()))
    }

    fn new(root: Option<PathBuf>) -> Self {
        Self {
            root,
            cache: Arc::default(),
        }
    }

    /// The cached full-runtime status, verifying every bundled file and tool on
    /// first use.
    #[must_use]
    pub fn status(&self) -> RuntimeStatus {
        let Ok(mut cache) = self.cache.lock() else {
            return self.verify_scope(VerifyScope::All);
        };
        cache
            .full
            .get_or_insert_with(|| self.verify_scope(VerifyScope::All))
            .clone()
    }

    /// Lazily verifies only the bundled Pandoc binary (skipping Typst and
    /// bundled font hashing and `typst --version`).
    #[must_use]
    pub fn verify_pandoc(&self) -> RuntimeStatus {
        let Ok(mut cache) = self.cache.lock() else {
            return self.verify_scope(VerifyScope::PandocOnly);
        };
        if let Some(full) = &cache.full {
            return full.clone();
        }
        cache
            .pandoc
            .get_or_insert_with(|| self.verify_scope(VerifyScope::PandocOnly))
            .clone()
    }

    /// Lazily verifies only the bundled Typst binary, fonts, and template
    /// (skipping the 170 MB Pandoc hash and `pandoc --version`).
    #[must_use]
    pub fn verify_typst(&self) -> RuntimeStatus {
        let Ok(mut cache) = self.cache.lock() else {
            return self.verify_scope(VerifyScope::TypstOnly);
        };
        if let Some(full) = &cache.full {
            return full.clone();
        }
        cache
            .typst
            .get_or_insert_with(|| self.verify_scope(VerifyScope::TypstOnly))
            .clone()
    }

    /// Lazily verifies only the runtime components actually required by
    /// `format`: zero disk I/O and zero subprocess spawns for native Rust
    /// formats (`Html`, `Markdown`, `Plain`, `Typst`), Typst-only for `Pdf`,
    /// and Pandoc-only for container formats (`Docx`, `Epub`, `Odt`, `Rtf`,
    /// `Latex`, `Pptx`).
    #[must_use]
    pub fn status_for_format(&self, format: ExportFormat) -> RuntimeStatus {
        #[cfg(all(unix, feature = "test-support"))]
        if self
            .root
            .as_deref()
            .is_some_and(crate::testing::is_registered_fake_runtime)
        {
            return self.status();
        }
        if format == ExportFormat::Typst {
            if self.root.as_deref().is_some_and(Path::is_dir) {
                RuntimeStatus::Ready(ReadyRuntime::native_with_runtime(self.clone()))
            } else {
                RuntimeStatus::Ready(ReadyRuntime::native())
            }
        } else if format.is_native() {
            RuntimeStatus::Ready(ReadyRuntime::native())
        } else if format.needs_typst() {
            self.verify_typst()
        } else {
            self.verify_pandoc()
        }
    }

    /// Verifies again and replaces the cached status (the Retry action).
    #[must_use]
    pub fn recheck(&self) -> RuntimeStatus {
        let status = self.verify_scope(VerifyScope::All);
        if let Ok(mut cache) = self.cache.lock() {
            cache.full = Some(status.clone());
            cache.pandoc = None;
            cache.typst = None;
        }
        status
    }

    fn verify_scope(&self, scope: VerifyScope) -> RuntimeStatus {
        match &self.root {
            Some(root) => verify::verify_scoped(root, scope, Some(self.clone())),
            None => RuntimeStatus::Missing {
                what: RUNTIME_DIR.to_owned(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_runtime_uses_only_fixed_installation_relative_locations() {
        let exe = Path::new("/opt/pica/bin/pica");
        let found = candidates(exe);
        assert_eq!(
            found.last().unwrap(),
            Path::new("/opt/pica/bin/export-runtime")
        );
        if cfg!(target_os = "macos") {
            assert_eq!(
                found.first().unwrap(),
                Path::new("/opt/pica/bin/../Resources/export-runtime")
            );
        }
        if cfg!(target_os = "linux") {
            assert_eq!(
                found.first().unwrap(),
                Path::new("/opt/pica/bin/../share/pica/export-runtime")
            );
            assert_eq!(
                found.last().unwrap(),
                &exe.parent().unwrap().join("export-runtime")
            );
        } else {
            assert!(
                found
                    .iter()
                    .all(|path| path.starts_with(exe.parent().unwrap()))
            );
        }
    }

    #[test]
    fn a_missing_runtime_is_reported_not_guessed() {
        let dir = tempfile::tempdir().unwrap();
        let status = ExportRuntime::at(dir.path().join("export-runtime")).status();
        assert!(
            matches!(status, RuntimeStatus::Missing { .. }),
            "{status:?}"
        );
        assert!(matches!(
            ExportRuntime::new(None).status(),
            RuntimeStatus::Missing { .. }
        ));
    }
}
