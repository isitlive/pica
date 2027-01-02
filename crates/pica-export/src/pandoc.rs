//! Running the bundled Pandoc (and, for PDF, Typst).
//!
//! Pandoc only ever receives the JSON AST (`--from=json`); it never parses
//! Markdown. Both tools are started from argument arrays, never through a
//! shell, with an empty private environment.

use crate::ast::PandocDocument;
use crate::error::ExportError;
use crate::process::{Job, run};
use crate::runtime::sandbox::PrivateWorld;
use crate::runtime::{ReadyRuntime, ToolInfo};
use serde_json::Value;
use std::ffi::{OsStr, OsString};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tempfile::TempPath;

// ── args.rs ─────────────────────────────────────────────────────────────────
// The argument arrays of the bundled tools. Pure functions, so every flag is
// unit-tested without starting a process. Nothing here is shell-quoted
// because no shell is ever involved.

fn flag(name: &str, value: &Path) -> OsString {
    let mut argument = OsString::from(name);
    argument.push(value);
    argument
}

/// `pandoc --from=json …` writing `output`. PDF is written as Typst source;
/// Pica's template is the `template.typst` partial under `--data-dir`, which
/// no user directory can shadow. The bundled Typst compiles it afterwards.
fn pandoc_args(
    runtime: &ReadyRuntime,
    request: &ExportRequest<'_>,
    output: &Path,
) -> Result<Vec<OsString>, ExportError> {
    let pdf = request.format == ExportFormat::Pdf;
    let writer = if pdf {
        "typst"
    } else {
        request.format.as_pandoc_writer()
    };
    let mut args: Vec<OsString> = vec![
        "--from=json".into(),
        format!("--to={writer}").into(),
        flag("--output=", output),
        flag("--data-dir=", &runtime.data_dir()),
    ];
    if pdf || request.standalone {
        args.push("--standalone".into());
    }
    if !request.resource_paths.is_empty() {
        let joined = std::env::join_paths(request.resource_paths)
            .map_err(|error| ExportError::invalid_argument(error.to_string()))?;
        let mut argument = OsString::from("--resource-path=");
        argument.push(joined);
        args.push(argument);
    }
    if !pdf {
        for stylesheet in request.stylesheets {
            args.push(flag("--css=", stylesheet));
        }
        if request.embed_resources {
            args.push("--embed-resources".into());
        }
    }
    for (key, value) in request.metadata {
        if key.is_empty() || key.contains('=') {
            return Err(ExportError::invalid_argument(format!(
                "metadata key {key:?} is empty or contains '='"
            )));
        }
        args.push(format!("--metadata={key}={value}").into());
    }
    Ok(args)
}

/// The private directories a Typst compile is confined to.
struct TypstPaths<'a> {
    /// The only directory Typst may read files from.
    pub root: &'a Path,
    /// The Typst source, inside `root`.
    pub input: &'a Path,
    /// The PDF to write.
    pub output: &'a Path,
    /// An empty local package store.
    pub packages: &'a Path,
    /// An empty package cache.
    pub package_cache: &'a Path,
}

/// `typst compile` with the bundled fonts only and no package source.
fn typst_args(runtime: &ReadyRuntime, paths: &TypstPaths<'_>) -> Vec<OsString> {
    vec![
        "compile".into(),
        "--format=pdf".into(),
        flag("--root=", paths.root),
        flag("--font-path=", &runtime.fonts_dir()),
        "--ignore-system-fonts".into(),
        flag("--package-path=", paths.packages),
        flag("--package-cache-path=", paths.package_cache),
        paths.input.into(),
        paths.output.into(),
    ]
}

// ── feed.rs ─────────────────────────────────────────────────────────────────
// Streaming a Pandoc JSON AST into a child's standard input.
//
// The AST is serialised straight into the pipe through a small buffer, so a
// large document costs no second full copy as a `String` or `Vec`. The bytes
// are exactly those of [`serde_json::Value::to_string`] (compact, sorted
// keys), so what Pandoc reads does not depend on how it was delivered.

/// The most JSON bytes one export feeds to Pandoc (256 MiB). A document that
/// serialises to more is refused instead of exhausting the child's memory.
pub(crate) const MAX_JSON_BYTES: u64 = 256 * 1024 * 1024;

/// Fails with `InvalidData` once more than `left` bytes would pass through.
struct Bounded<W> {
    inner: W,
    left: u64,
    limit: u64,
}

impl<W: Write> Write for Bounded<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let len = buf.len() as u64;
        if len > self.left {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("the document AST is larger than {} bytes", self.limit),
            ));
        }
        self.left -= len;
        self.inner.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Writes `value` as compact JSON to `out`, at most `limit` bytes.
///
/// # Errors
///
/// The error of `out` (a `BrokenPipe` when the reader exited early), or
/// `InvalidData` when the JSON would exceed `limit`.
pub(crate) fn write_json(value: &Value, out: &mut (dyn Write + '_), limit: u64) -> io::Result<()> {
    let mut bounded = Bounded {
        inner: BufWriter::new(out),
        left: limit,
        limit,
    };
    serde_json::to_writer(&mut bounded, value)?;
    bounded.flush()
}

// ── format.rs ─────────────────────────────────────────────────────────────────
// Output formats.

// Keep the enum and the list used by format pickers and schemas in lockstep.
macro_rules! export_formats {
    ($($(#[$doc:meta])* $variant:ident $(= $value:literal)?: $name:literal, $writer:literal, $extension:literal $(| $alias:literal)*;)*) => {
        /// An output format Pica exports to.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum ExportFormat {
            $($(#[$doc])* $variant $(= $value)?,)*
        }

        impl ExportFormat {
            /// All converted formats, in the order used by the desktop and CLI.
            pub const ALL: &'static [Self] = &[$(Self::$variant,)*];

            /// The canonical name used in tool and UI contracts.
            #[must_use]
            pub const fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => $name,)*
                }
            }

            /// The Pandoc writer name. PDF is handled via Typst in the runner.
            #[must_use]
            pub const fn as_pandoc_writer(self) -> &'static str {
                match self {
                    $(Self::$variant => $writer,)*
                }
            }

            /// The conventional file extension, without the dot.
            #[must_use]
            pub const fn default_extension(self) -> &'static str {
                match self {
                    $(Self::$variant => $extension,)*
                }
            }

            /// The format for a file extension (case-insensitive, without the dot).
            #[must_use]
            pub fn from_extension(extension: &str) -> Option<Self> {
                match extension.to_ascii_lowercase().as_str() {
                    $($extension $(| $alias)* => Some(Self::$variant),)*
                    _ => None,
                }
            }
        }
    };
}

// Canonical name, Pandoc writer, default extension, additional extensions.
// The explicit values preserve the public enum discriminants in display order.
export_formats! {
    /// HTML 5.
    Html: "html", "html5", "html" | "htm";
    /// PDF, compiled by the bundled Typst after Pandoc writes Typst source.
    Pdf = 8: "pdf", "pdf", "pdf";
    /// Word (`.docx`).
    Docx = 1: "docx", "docx", "docx";
    /// EPUB.
    Epub: "epub", "epub", "epub";
    /// OpenDocument text.
    Odt: "odt", "odt", "odt";
    /// Rich text format.
    Rtf: "rtf", "rtf", "rtf";
    /// LaTeX source.
    Latex: "latex", "latex", "tex" | "latex";
    /// Typst source.
    Typst: "typst", "typst", "typ";
    /// PowerPoint.
    Pptx: "pptx", "pptx", "pptx";
    /// Plain text.
    Plain = 9: "plain", "plain", "txt" | "text";
    /// Pandoc Markdown.
    Markdown: "markdown", "markdown", "md" | "markdown";
}

impl ExportFormat {
    /// Whether this format is rendered natively in pure Rust with zero Pandoc
    /// or Typst process spawns.
    #[must_use]
    pub const fn is_native(self) -> bool {
        matches!(
            self,
            Self::Html | Self::Markdown | Self::Plain | Self::Typst
        )
    }

    /// Whether this format requires the bundled Pandoc binary.
    #[must_use]
    pub const fn needs_pandoc(self) -> bool {
        matches!(
            self,
            Self::Docx | Self::Epub | Self::Odt | Self::Rtf | Self::Latex | Self::Pptx
        )
    }

    /// Whether this format requires the bundled Typst binary.
    #[must_use]
    pub const fn needs_typst(self) -> bool {
        matches!(self, Self::Pdf)
    }

    /// Parses a case-insensitive tool name, file extension, or the legacy `ppt` alias.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|format| format.name().eq_ignore_ascii_case(name))
            .or_else(|| {
                if name.eq_ignore_ascii_case("ppt") {
                    Some(Self::Pptx)
                } else {
                    Self::from_extension(name)
                }
            })
    }
}

// ── run.rs ─────────────────────────────────────────────────────────────────
// Running an export.

/// The Typst source Pandoc writes inside the compile root.
const TYPST_SOURCE: &str = "pica-document.typ";

/// Distinguishes temporary files of exports started in the same process.
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);
static NEXT_CANCEL_WAITER: AtomicU64 = AtomicU64::new(1);

type CancelCallback = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct CancelInner {
    flag: AtomicBool,
    waiters: Mutex<Vec<(u64, CancelCallback)>>,
}

impl std::fmt::Debug for CancelInner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CancelInner")
            .field("cancelled", &self.flag.load(Ordering::Relaxed))
            .finish()
    }
}

/// Removes a registered cancellation wakeup callback on drop.
pub(crate) struct CancelSubscription {
    inner: Arc<CancelInner>,
    id: u64,
}

impl Drop for CancelSubscription {
    fn drop(&mut self) {
        let mut waiters = self
            .inner
            .waiters
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        waiters.retain(|(id, _)| *id != self.id);
    }
}

/// A shared flag that cancels a running export. Cloning is cheap; all clones
/// refer to the same flag.
#[derive(Clone, Debug, Default)]
pub struct CancelToken {
    inner: Arc<CancelInner>,
}

impl CancelToken {
    /// Creates a token that is not cancelled.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Cancels every export that watches this token.
    pub fn cancel(&self) {
        self.inner.flag.store(true, Ordering::Release);
        let waiters = {
            let mut guard = self
                .inner
                .waiters
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            std::mem::take(&mut *guard)
        };
        for (_, wake) in waiters {
            wake();
        }
    }

    /// Returns `true` once [`cancel`](Self::cancel) was called.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.inner.flag.load(Ordering::Acquire)
    }

    pub(crate) fn subscribe(&self, wake: impl FnOnce() + Send + 'static) -> CancelSubscription {
        let id = NEXT_CANCEL_WAITER.fetch_add(1, Ordering::Relaxed);
        let mut waiters = self
            .inner
            .waiters
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.inner.flag.load(Ordering::Acquire) {
            drop(waiters);
            wake();
        } else {
            waiters.push((id, Box::new(wake)));
        }
        CancelSubscription {
            inner: Arc::clone(&self.inner),
            id,
        }
    }
}

/// One export to run.
#[derive(Clone, Copy, Debug)]
pub struct ExportRequest<'a> {
    /// The document, fed to pandoc as JSON.
    pub document: &'a PandocDocument,
    /// The output format.
    pub format: ExportFormat,
    /// The file to write. It only changes when the export succeeds.
    pub output: &'a Path,
    /// Produce a complete document (`--standalone`).
    pub standalone: bool,
    /// Directories pandoc searches for resources such as images.
    pub resource_paths: &'a [PathBuf],
    /// Task-owned stylesheets passed as `--css` (normally HTML only).
    pub stylesheets: &'a [PathBuf],
    /// Embed resources into a standalone output instead of linking temp files.
    pub embed_resources: bool,
    /// The private directory holding every file a PDF may read (copied
    /// images, generated diagrams); it becomes Typst's `--root`. `None`
    /// compiles in an empty directory. Used for [`ExportFormat::Pdf`] only.
    pub staging_root: Option<&'a Path>,
    /// Metadata passed as `--metadata=key=value`. Pandoc parses the value as
    /// YAML (`true` becomes a boolean); put text that must stay a string in
    /// the document's own `meta` instead.
    pub metadata: &'a [(String, String)],
    /// How long the whole conversion (both stages of a PDF) may run before
    /// its processes are killed.
    pub timeout: Duration,
    /// Cancels the export when set.
    pub cancel: Option<&'a CancelToken>,
}

/// A successful export that has been written to a temporary sibling of its
/// target but has not been published yet.
///
/// Dropping this value without publishing it removes the temporary output.
#[derive(Debug)]
#[must_use = "dropping the staged export deletes its temporary output"]
pub struct StagedExport {
    temp: TempPath,
    output: PathBuf,
}

impl StagedExport {
    /// Returns the staged byte length without publishing the output.
    ///
    /// # Errors
    ///
    /// Returns [`ExportError::Io`] if the temporary file cannot be inspected.
    pub fn byte_len(&self) -> Result<u64, ExportError> {
        std::fs::metadata(&self.temp)
            .map(|metadata| metadata.len())
            .map_err(|error| ExportError::io("inspecting the staged export", error))
    }

    /// Publishes the export, atomically replacing the target if it exists.
    ///
    /// # Errors
    ///
    /// Returns [`ExportError::Io`] if the temporary output cannot be moved to
    /// the target. The temporary output is removed on failure.
    pub fn publish(self) -> Result<(), ExportError> {
        let Self { temp, output } = self;
        temp.persist(&output).map(|_| ()).map_err(|error| {
            ExportError::io(
                format!("moving the result to {}", output.display()),
                error.error,
            )
        })
    }

    /// Publishes the export without replacing an existing target.
    ///
    /// # Errors
    ///
    /// Returns [`ExportError::OutputExists`] if the target already exists, or
    /// [`ExportError::Io`] if publication fails for another reason. The
    /// temporary output is removed on failure.
    pub fn publish_new(self) -> Result<(), ExportError> {
        let Self { temp, output } = self;
        temp.persist_noclobber(&output)
            .map(|_| ())
            .map_err(|error| {
                if error.error.kind() == std::io::ErrorKind::AlreadyExists {
                    ExportError::OutputExists {
                        path: output.clone(),
                    }
                } else {
                    ExportError::io(
                        format!("moving the result to {}", output.display()),
                        error.error,
                    )
                }
            })
    }
}

/// Creates a sibling of `output` with the same extension (pandoc picks PDF
/// output by extension) and a name unique to this export.
fn temp_file(output: &Path) -> Result<TempPath, ExportError> {
    let name = output.file_name().unwrap_or_else(|| OsStr::new("export"));
    let unique = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let prefix = format!(".pica-{}-{unique}-", std::process::id());
    let parent = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let temp = tempfile::Builder::new()
        .prefix(&prefix)
        .suffix(name)
        .tempfile_in(parent)
        .map_err(|error| {
            ExportError::io(
                format!("creating a temporary output next to {}", output.display()),
                error,
            )
        })?
        .into_temp_path();
    // Pandoc must create the output itself. Keeping an empty pre-created file
    // would make a successful process that never wrote look like an empty export.
    std::fs::remove_file(&temp).map_err(|error| {
        ExportError::io(
            format!("preparing a temporary output next to {}", output.display()),
            error,
        )
    })?;
    Ok(temp)
}

/// Runs one bundled tool to completion in the private world.
fn run_tool(
    world: &PrivateWorld,
    tool: &ToolInfo,
    name: &'static str,
    args: &[OsString],
    request: &ExportRequest<'_>,
    started: Instant,
    stdin: Option<&crate::process::Feed<'_>>,
) -> Result<(), ExportError> {
    let tool_dir = tool
        .path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let captured = run(&Job {
        program: &tool.path,
        args,
        env: &world.environment(&tool_dir, name == "typst"),
        current_dir: &world.work_dir(),
        stdin,
        timeout: request.timeout.saturating_sub(started.elapsed()),
        cancel: request.cancel,
    })?;
    if captured.status.success() {
        Ok(())
    } else {
        Err(ExportError::Failed {
            tool: name,
            status: captured.status.code(),
            stderr: String::from_utf8_lossy(&captured.stderr).into_owned(),
        })
    }
}

/// Runs the bundled Pandoc on the document, writing `output`.
fn run_pandoc(
    runtime: &ReadyRuntime,
    world: &PrivateWorld,
    request: &ExportRequest<'_>,
    output: &Path,
    started: Instant,
) -> Result<(), ExportError> {
    let args = pandoc_args(runtime, request, output)?;
    run_tool(
        world,
        runtime.pandoc(),
        "pandoc",
        &args,
        request,
        started,
        Some(&|out| write_json(request.document.as_value(), out, MAX_JSON_BYTES)),
    )
}

/// Refuses a document that carries a raw Typst element.
///
/// Pica's converter never emits one. A hand-built AST could, and Typst would
/// then run its source, including `#import "@preview/…"`. Code that merely
/// shows Typst is an ordinary `CodeBlock` and is not affected. The dead proxy
/// and the empty package directories in the child's environment remain the
/// barrier against any package download.
pub(crate) fn refuse_raw_typst(node: &serde_json::Value) -> Result<(), ExportError> {
    if has_raw_typst(node) {
        return Err(ExportError::invalid_argument(
            "the document contains a raw Typst element, which is never compiled",
        ));
    }
    Ok(())
}

fn has_raw_typst(node: &serde_json::Value) -> bool {
    use serde_json::Value;
    match node {
        Value::Object(map) => {
            let raw = matches!(
                map.get("t").and_then(Value::as_str),
                Some("RawBlock" | "RawInline")
            );
            (raw && map["c"][0]
                .as_str()
                .is_some_and(|format| format.eq_ignore_ascii_case("typst")))
                || map.values().any(has_raw_typst)
        }
        Value::Array(items) => items.iter().any(has_raw_typst),
        _ => false,
    }
}

/// Returns `true` if the Pandoc JSON AST contains any `Math` inline node.
///
/// Used to route math-bearing PDF/Typst exports through bundled Pandoc's
/// Haskell `texmath` translator for 100% LaTeX fidelity while keeping
/// non-math PDF/Typst exports on the zero-Pandoc native Rust path.
pub(crate) fn doc_has_math(node: &serde_json::Value) -> bool {
    use serde_json::Value;
    match node {
        Value::Object(map) => {
            map.get("t").and_then(Value::as_str) == Some("Math") || map.values().any(doc_has_math)
        }
        Value::Array(items) => items.iter().any(doc_has_math),
        _ => false,
    }
}

/// PDF in two stages: native Rust writes Typst source into the compile root
/// when the document contains no `Math` nodes, or bundled Pandoc translates
/// Stage-1 `.typ` when `Math` nodes are present (ensuring Pandoc verification)
/// or in `test-support` mock harnesses; then the bundled Typst compiles it
/// with the bundled fonts only.
fn run_pdf(
    runtime: &ReadyRuntime,
    world: &PrivateWorld,
    request: &ExportRequest<'_>,
    temp: &Path,
    started: Instant,
) -> Result<(), ExportError> {
    let empty_root = world.empty_root();
    let root = request.staging_root.unwrap_or(&empty_root);
    let input = root.join(TYPST_SOURCE);
    refuse_raw_typst(request.document.as_value())?;
    let use_pandoc = runtime.force_pandoc_subprocess() || doc_has_math(request.document.as_value());
    if use_pandoc {
        let pandoc_runtime =
            runtime
                .ensure_pandoc_verified()?
                .ok_or_else(|| ExportError::RuntimeUnavailable {
                    detail: "bundled Pandoc is required to render math in PDF export".to_owned(),
                })?;
        run_pandoc(&pandoc_runtime, world, request, &input, started)?;
    } else {
        let typst_source = crate::native::typst::render(runtime, request, true)?;
        std::fs::write(&input, typst_source.as_bytes()).map_err(|error| {
            ExportError::io(
                format!("writing generated Typst source {}", input.display()),
                error,
            )
        })?;
    }
    let args = typst_args(
        runtime,
        &TypstPaths {
            root,
            input: &input,
            output: temp,
            packages: &world.package_dir(),
            package_cache: &world.package_cache_dir(),
        },
    );
    run_tool(
        world,
        runtime.typst(),
        "typst",
        &args,
        request,
        started,
        None,
    )
}

/// Runs the native Rust writer or bundled converters on the document and stages
/// the result next to `request.output` without publishing it.
///
/// HTML, Static Site pages, Markdown, and Plain text always render directly in
/// pure Rust with zero Pandoc spawns. Typst `.typ` and Stage-1 of PDF render
/// directly in pure Rust when the document contains no `Math` nodes, and route
/// through bundled Pandoc (`pandoc --from=json --to=typst`) when `Math` nodes
/// are present for full LaTeX fidelity. DOCX, EPUB, ODT, RTF, LaTeX, and PPTX
/// run the bundled Pandoc from an argument array with an empty environment, a
/// private home, and an empty working directory; no shell is involved. The
/// result is written to a temporary file next to the output; after a failure,
/// timeout or cancellation the output is untouched and no temporary file is
/// left.
///
/// # Errors
///
/// [`ExportError::Cancelled`], [`ExportError::Timeout`],
/// [`ExportError::Failed`] with the failing tool's standard error,
/// [`ExportError::RuntimeUnavailable`] if a bundled tool vanished, and
/// [`ExportError::Io`].
pub fn stage_export(
    runtime: &ReadyRuntime,
    request: &ExportRequest<'_>,
) -> Result<StagedExport, ExportError> {
    if request.cancel.is_some_and(CancelToken::is_cancelled) {
        return Err(ExportError::Cancelled);
    }
    let started = Instant::now();
    let temp = temp_file(request.output)?;
    let typst_math_pandoc = request.format == ExportFormat::Typst
        && !runtime.force_pandoc_subprocess()
        && doc_has_math(request.document.as_value());
    let verified_typst_pandoc = if typst_math_pandoc {
        runtime.ensure_pandoc_verified()?
    } else {
        None
    };
    if let Some(pandoc_runtime) = verified_typst_pandoc {
        refuse_raw_typst(request.document.as_value())?;
        let world = PrivateWorld::new()?;
        run_pandoc(&pandoc_runtime, &world, request, &temp, started)?;
    } else if request.format.is_native() && !runtime.force_pandoc_subprocess() {
        if let Some(rendered) = crate::native::render_native(runtime, request)? {
            if request.cancel.is_some_and(CancelToken::is_cancelled) {
                return Err(ExportError::Cancelled);
            }
            if started.elapsed() >= request.timeout {
                return Err(ExportError::Timeout);
            }
            std::fs::write(&temp, rendered.as_bytes()).map_err(|error| {
                ExportError::io(
                    format!("writing native {} output", request.format.name()),
                    error,
                )
            })?;
        }
    } else {
        let world = PrivateWorld::new()?;
        if request.format == ExportFormat::Pdf {
            run_pdf(runtime, &world, request, &temp, started)?;
        } else {
            run_pandoc(runtime, &world, request, &temp, started)?;
        }
    }
    let metadata = std::fs::metadata(&temp).map_err(|error| {
        ExportError::io("the converter did not create its temporary output", error)
    })?;
    if !metadata.is_file() {
        return Err(ExportError::io(
            "the converter did not create a regular temporary output",
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "temporary output is not a file",
            ),
        ));
    }
    Ok(StagedExport {
        temp,
        output: request.output.to_path_buf(),
    })
}

/// Runs the bundled converters on the document and writes the result to
/// `request.output`, atomically replacing an existing output on success.
///
/// See [`stage_export`] for process execution, cancellation, and temporary
/// output handling.
///
/// # Errors
///
/// Returns any error from [`stage_export`], or [`ExportError::Io`] if the
/// successful temporary output cannot be published.
pub fn run_export(runtime: &ReadyRuntime, request: &ExportRequest<'_>) -> Result<(), ExportError> {
    stage_export(runtime, request).and_then(StagedExport::publish)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::write_json;

    #[test]
    fn the_stream_equals_the_compact_string() {
        let value = json!({"b": ["汉字 \u{1F600}", 1.5, null], "a": {"z": 1, "y": "\n\"q\""}});
        let mut out = Vec::new();
        write_json(&value, &mut out, 1 << 20).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), value.to_string());
    }

    #[test]
    fn a_document_over_the_limit_is_refused() {
        let value = json!({"t": "x".repeat(100)});
        let mut out = Vec::new();
        let error = write_json(&value, &mut out, 50).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert!(out.len() <= 50);
    }

    #[test]
    fn a_document_exactly_at_the_limit_is_accepted() {
        let value = json!({"t": "x"});
        let length = value.to_string().len() as u64;
        let mut out = Vec::new();
        write_json(&value, &mut out, length).unwrap();
        assert_eq!(out.len() as u64, length);
    }

    #[test]
    fn a_closed_pipe_keeps_its_error_kind() {
        struct Closed;
        impl std::io::Write for Closed {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let value = json!({"t": "x".repeat(20_000)});
        let error = write_json(&value, &mut Closed, 1 << 20).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe);
    }
    use super::ExportFormat;

    #[test]
    fn every_format_round_trips_through_its_name_and_extension() {
        for &format in ExportFormat::ALL {
            assert_eq!(ExportFormat::from_name(format.name()), Some(format));
            assert_eq!(
                ExportFormat::from_name(&format.name().to_ascii_uppercase()),
                Some(format)
            );
            assert_eq!(
                ExportFormat::from_extension(format.default_extension()),
                Some(format)
            );
        }
    }

    #[test]
    fn tool_aliases_and_extension_aliases_keep_their_scopes() {
        use ExportFormat::{Html, Latex, Markdown, Plain, Pptx, Typst};
        for (alias, format) in [
            ("HTM", Html),
            ("tex", Latex),
            ("typ", Typst),
            ("txt", Plain),
            ("text", Plain),
            ("md", Markdown),
        ] {
            assert_eq!(ExportFormat::from_name(alias), Some(format));
            assert_eq!(ExportFormat::from_extension(alias), Some(format));
        }
        assert_eq!(ExportFormat::from_name("PPT"), Some(Pptx));
        for name in ["ppt", "plain", "typst"] {
            assert_eq!(ExportFormat::from_extension(name), None);
        }
        assert_eq!(ExportFormat::from_name("html5"), None);
    }
    use super::{doc_has_math, has_raw_typst, refuse_raw_typst};

    #[test]
    fn only_raw_typst_elements_are_found() {
        let raw = json!({"blocks": [{"t": "Para", "c": [
            {"t": "RawInline", "c": ["Typst", "#import \"@preview/a:1\""]}
        ]}]});
        assert!(has_raw_typst(&raw));
        assert!(refuse_raw_typst(&raw).is_err());
        let block = json!([{"t": "RawBlock", "c": ["typst", "#x"]}]);
        assert!(has_raw_typst(&block));
        let shown = json!([
            {"t": "CodeBlock", "c": [["", ["typst"], []], "#import \"@preview/cetz:0.3.0\""]},
            {"t": "RawBlock", "c": ["html", "<p>typst</p>"]}
        ]);
        assert!(!has_raw_typst(&shown));
        assert!(refuse_raw_typst(&shown).is_ok());
    }

    #[test]
    fn doc_has_math_detects_inline_and_display_math_only() {
        let plain = json!({
            "blocks": [{"t": "Para", "c": [{"t": "Str", "c": "Math: E = mc^2"}]}]
        });
        assert!(!doc_has_math(&plain));
        let inline_math = json!({
            "blocks": [{"t": "Para", "c": [
                {"t": "Math", "c": [{"t": "InlineMath"}, "E = mc^2"]}
            ]}]
        });
        assert!(doc_has_math(&inline_math));
        let display_math = json!({
            "blocks": [{"t": "Para", "c": [
                {"t": "Math", "c": [{"t": "DisplayMath"}, "\\int_0^1 x^2\\,dx"]}
            ]}]
        });
        assert!(doc_has_math(&display_math));
    }
}
