//! Sandboxed probing of workspace media files. The content sniffing
//! itself lives in `pica-media`, so export can use it without this crate.

use std::collections::HashMap;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{PoisonError, RwLock};
use std::time::UNIX_EPOCH;

use pica_media::{
    Container, MediaKind, MediaProbe, is_raster_extension, probe_bytes, probe_reader,
};

use crate::error::WorkspaceError;
use crate::path::WorkspacePath;
use crate::session::{EntryKind, WorkspaceConfig, WorkspaceSession, shown};
use crate::visibility::Visibility;
use crate::{sandbox, tree};

/// What identifies one version of a file: path, length and modification time.
type Version = (PathBuf, u64, u128);

struct ProbeCache {
    map: HashMap<Version, (AtomicU64, Option<MediaProbe>)>,
}

/// Probe results by file version, shared by every analysis so an unchanged
/// embed is not re-read (up to 64 KiB plus a `moov`) on every revision of its
/// document. A rewrite that keeps both the length and the mtime is the
/// documented freshness limit, as for the image store.
static PROBES: RwLock<Option<ProbeCache>> = RwLock::new(None);
static PROBE_CLOCK: AtomicU64 = AtomicU64::new(0);
/// Entries kept before evicting the oldest quarter by LRU stamp.
const MAX_CACHED_PROBES: usize = 32_768;

fn cached_probe(version: &Version) -> Option<Option<MediaProbe>> {
    let guard = PROBES.read().unwrap_or_else(PoisonError::into_inner);
    let (stamp, probe) = guard.as_ref()?.map.get(version)?;
    stamp.store(
        PROBE_CLOCK.fetch_add(1, Ordering::Relaxed),
        Ordering::Relaxed,
    );
    Some(probe.clone())
}

fn remember_probe(version: Version, probe: Option<MediaProbe>) {
    let mut guard = PROBES.write().unwrap_or_else(PoisonError::into_inner);
    let cache = guard.get_or_insert_with(|| ProbeCache {
        map: HashMap::new(),
    });
    if cache.map.len() >= MAX_CACHED_PROBES && !cache.map.contains_key(&version) {
        let evict_count = (MAX_CACHED_PROBES / 4).min(cache.map.len());
        let mut entries: Vec<(u64, Version)> = cache
            .map
            .iter()
            .map(|(k, (stamp, _))| (stamp.load(Ordering::Relaxed), k.clone()))
            .collect();
        entries.select_nth_unstable_by_key(evict_count.saturating_sub(1), |(stamp, _)| *stamp);
        for (_, key) in entries.into_iter().take(evict_count) {
            cache.map.remove(&key);
        }
    }
    let stamp = PROBE_CLOCK.fetch_add(1, Ordering::Relaxed);
    cache.map.insert(version, (AtomicU64::new(stamp), probe));
}

/// Why a path could not be probed as media.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MediaProbeError {
    /// Nothing exists at the path.
    #[error("file does not exist")]
    Missing,
    /// The path leaves the workspace, is hidden or ignored, or is a link that
    /// escapes.
    #[error("file is outside the workspace or not listed")]
    Unsafe,
    /// The path is not a regular file.
    #[error("not a regular file")]
    NotAFile,
    /// The file could not be read.
    #[error("cannot read file: {0}")]
    Io(String),
    /// The content is not a recognised image, audio or video container.
    #[error("content is not a recognised image, audio or video")]
    Unrecognised,
}

/// A sandboxed, probed media file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedMedia {
    /// The canonical file the bytes live in; valid until the file changes.
    pub real: PathBuf,
    /// What the content is.
    pub probe: MediaProbe,
}

/// An owned prober that is safe to move to a background executor: it holds
/// only the canonical root and the file-tree rules.
#[derive(Clone, Debug)]
pub struct MediaProber {
    root: PathBuf,
    config: WorkspaceConfig,
}

impl MediaProber {
    /// A prober for the workspace rooted at the canonical `root`.
    #[must_use]
    pub fn new(root: PathBuf, config: WorkspaceConfig) -> Self {
        Self { root, config }
    }

    /// [`MediaProber::probe`] for an absolute path (or a workspace-relative
    /// one) as the editor resolves it lexically from a Markdown destination.
    /// The path is sandbox-resolved again here, so a lexical result is never
    /// trusted.
    ///
    /// # Errors
    ///
    /// See [`MediaProbeError`].
    pub fn probe_path(&self, path: &std::path::Path) -> Result<ResolvedMedia, MediaProbeError> {
        let input = path.to_str().ok_or(MediaProbeError::Unsafe)?;
        let path = sandbox::resolve(&self.root, input).map_err(|error| match error {
            WorkspaceError::NotFound { .. } => MediaProbeError::Missing,
            _ => MediaProbeError::Unsafe,
        })?;
        self.probe(&path)
    }

    /// Re-validates `path` against the file system now (canonical sandbox and
    /// `is_listed`) and probes its content. Never writes, never follows a
    /// link out of the workspace, reads at most a bounded prefix.
    ///
    /// # Errors
    ///
    /// See [`MediaProbeError`].
    pub fn probe(&self, path: &WorkspacePath) -> Result<ResolvedMedia, MediaProbeError> {
        let real =
            sandbox::check_real(&self.root, path, &shown(path)).map_err(|error| match error {
                WorkspaceError::NotFound { .. } => MediaProbeError::Missing,
                _ => MediaProbeError::Unsafe,
            })?;
        let version = match std::fs::metadata(&real) {
            Ok(metadata) if metadata.is_file() => {
                let modified = metadata
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |elapsed| elapsed.as_nanos());
                (real.clone(), metadata.len(), modified)
            }
            Ok(_) => return Err(MediaProbeError::NotAFile),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(MediaProbeError::Missing);
            }
            Err(error) => return Err(MediaProbeError::Io(error.to_string())),
        };
        if !crate::is_managed_media_path(path) {
            match tree::is_listed(&self.root, &self.config, path) {
                Ok(true) => {}
                Ok(false) | Err(_) => return Err(MediaProbeError::Unsafe),
            }
        }
        let probe = match cached_probe(&version) {
            Some(probe) => probe,
            None => {
                let mut file =
                    File::open(&real).map_err(|error| MediaProbeError::Io(error.to_string()))?;
                let probe = probe_reader(&mut file)
                    .map_err(|error| MediaProbeError::Io(error.to_string()))?;
                remember_probe(version, probe.clone());
                probe
            }
        }
        .ok_or(MediaProbeError::Unrecognised)?;
        Ok(ResolvedMedia { real, probe })
    }
    /// Finds the closest listed raster images in the same directory, in the
    /// Files tree's order. Only the file signatures are read.
    #[must_use]
    pub fn adjacent_images(&self, path: &WorkspacePath) -> [Option<WorkspacePath>; 2] {
        use std::cmp::Ordering;

        let parent = path.parent();
        let directory = match &parent {
            Some(parent) => match sandbox::check_real(&self.root, parent, &shown(parent)) {
                Ok(real) => real,
                Err(_) => return [None, None],
            },
            None => self.root.clone(),
        };
        let target_name = path.file_name();
        if target_name.is_empty() {
            return [None, None];
        }
        let visibility = Visibility::new(&self.root, &self.config);
        if !visibility.admits_chain(&directory) {
            return [None, None];
        }
        let Ok(children) = std::fs::read_dir(&directory) else {
            return [None, None];
        };

        let make_wp = |name: &str| match &parent {
            Some(parent) => parent.join(name),
            None => WorkspacePath::from_normalized(name.to_owned()),
        };

        let mut found_target = false;
        let mut best_prev: Option<(String, WorkspacePath)> = None;
        let mut best_next: Option<(String, WorkspacePath)> = None;

        // Single O(N) pass: avoid sorting all directory entries and only run
        // visibility/classify checks on candidates that beat the current
        // predecessor/successor (expected O(ln N) times).
        for entry in children.flatten() {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if name == target_name {
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                let entry_path = entry.path();
                if visibility.admits(&entry_path, file_type.is_dir())
                    && tree::classify(&self.root, &entry_path, file_type, &name).is_some()
                {
                    found_target = true;
                }
                continue;
            }
            let Some(ext) = Path::new(&name).extension().and_then(|e| e.to_str()) else {
                continue;
            };
            if !is_raster_extension(ext) {
                continue;
            }
            match cmp_tree_names(&name, target_name) {
                Ordering::Less => {
                    if best_prev.as_ref().is_some_and(|(prev_name, _)| {
                        cmp_tree_names(&name, prev_name) != Ordering::Greater
                    }) {
                        continue;
                    }
                    let Ok(file_type) = entry.file_type() else {
                        continue;
                    };
                    let entry_path = entry.path();
                    if visibility.admits(&entry_path, file_type.is_dir())
                        && tree::classify(&self.root, &entry_path, file_type, &name)
                            == Some(EntryKind::Other)
                    {
                        let wp = make_wp(&name);
                        best_prev = Some((name, wp));
                    }
                }
                Ordering::Greater => {
                    if best_next.as_ref().is_some_and(|(next_name, _)| {
                        cmp_tree_names(&name, next_name) != Ordering::Less
                    }) {
                        continue;
                    }
                    let Ok(file_type) = entry.file_type() else {
                        continue;
                    };
                    let entry_path = entry.path();
                    if visibility.admits(&entry_path, file_type.is_dir())
                        && tree::classify(&self.root, &entry_path, file_type, &name)
                            == Some(EntryKind::Other)
                    {
                        let wp = make_wp(&name);
                        best_next = Some((name, wp));
                    }
                }
                Ordering::Equal => {}
            }
        }

        if !found_target {
            return [None, None];
        }

        let is_valid_image = |wp: &WorkspacePath| {
            self.probe(wp)
                .is_ok_and(|media| media.probe.kind == MediaKind::Image)
        };

        let mut prev_ok = None;
        let mut need_prev_fallback = false;
        if let Some((_, wp)) = best_prev {
            if is_valid_image(&wp) {
                prev_ok = Some(wp);
            } else {
                need_prev_fallback = true;
            }
        }

        let mut next_ok = None;
        let mut need_next_fallback = false;
        if let Some((_, wp)) = best_next {
            if is_valid_image(&wp) {
                next_ok = Some(wp);
            } else {
                need_next_fallback = true;
            }
        }

        // Rare fallback when the immediate raster-extension neighbor is a
        // disguised or corrupt non-image: scan only raster-extension candidates
        // on the needed side(s).
        if need_prev_fallback || need_next_fallback {
            let mut prev_candidates: Vec<String> = Vec::new();
            let mut next_candidates: Vec<String> = Vec::new();
            if let Ok(children) = std::fs::read_dir(&directory) {
                for entry in children.flatten() {
                    let Ok(name) = entry.file_name().into_string() else {
                        continue;
                    };
                    if name == target_name {
                        continue;
                    }
                    let Some(ext) = Path::new(&name).extension().and_then(|e| e.to_str()) else {
                        continue;
                    };
                    if !is_raster_extension(ext) {
                        continue;
                    }
                    let side = cmp_tree_names(&name, target_name);
                    let want = (side == Ordering::Less && need_prev_fallback)
                        || (side == Ordering::Greater && need_next_fallback);
                    if !want {
                        continue;
                    }
                    let Ok(file_type) = entry.file_type() else {
                        continue;
                    };
                    let entry_path = entry.path();
                    if visibility.admits(&entry_path, file_type.is_dir())
                        && tree::classify(&self.root, &entry_path, file_type, &name)
                            == Some(EntryKind::Other)
                    {
                        if side == Ordering::Less {
                            prev_candidates.push(name);
                        } else {
                            next_candidates.push(name);
                        }
                    }
                }
            }
            if need_prev_fallback {
                prev_candidates.sort_by(|a, b| cmp_tree_names(b, a));
                prev_ok = prev_candidates
                    .into_iter()
                    .map(|name| make_wp(&name))
                    .find(|wp| is_valid_image(wp));
            }
            if need_next_fallback {
                next_candidates.sort_by(|a, b| cmp_tree_names(a, b));
                next_ok = next_candidates
                    .into_iter()
                    .map(|name| make_wp(&name))
                    .find(|wp| is_valid_image(wp));
            }
        }

        [prev_ok, next_ok]
    }
}

/// Exact same case-insensitive name order as `tree::list_dir` without heap
/// allocations when both names are ASCII.
fn cmp_tree_names(a: &str, b: &str) -> std::cmp::Ordering {
    if a.is_ascii() && b.is_ascii() {
        a.bytes()
            .map(|byte| byte.to_ascii_lowercase())
            .cmp(b.bytes().map(|byte| byte.to_ascii_lowercase()))
            .then_with(|| a.cmp(b))
    } else {
        a.to_lowercase()
            .cmp(&b.to_lowercase())
            .then_with(|| a.cmp(b))
    }
}

impl WorkspaceSession {
    /// A [`MediaProber`] for this workspace, movable to a background thread.
    #[must_use]
    pub fn media_prober(&self) -> MediaProber {
        MediaProber::new(self.root().to_path_buf(), *self.config())
    }
}

/// Fast header-only MIME + pixel dimension sniffer backed by `pica-media`'s
/// container probe (never decodes full raster bitmaps). Falls back to
/// `path`'s extension for formats outside `pica-media::probe_bytes` (such as
/// AVIF).
#[must_use]
pub fn sniff_image_header(bytes: &[u8], path: &Path) -> (Option<&'static str>, Option<(u32, u32)>) {
    if let Some(probe) = probe_bytes(bytes)
        && probe.kind == MediaKind::Image
    {
        let mime = match probe.container {
            Container::Png => "image/png",
            Container::Jpeg => "image/jpeg",
            Container::Gif => "image/gif",
            Container::WebP => "image/webp",
            Container::Bmp => "image/bmp",
            Container::Svg => "image/svg+xml",
            _ => return (extension_image_mime(path), None),
        };
        let dims = image_header_dimensions(probe.container, bytes);
        return (Some(mime), dims);
    }
    (extension_image_mime(path), None)
}

fn image_header_dimensions(container: Container, bytes: &[u8]) -> Option<(u32, u32)> {
    match container {
        Container::Png if bytes.len() >= 24 => Some((
            u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]),
            u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]),
        )),
        Container::Gif if bytes.len() >= 10 => Some((
            u32::from(u16::from_le_bytes([bytes[6], bytes[7]])),
            u32::from(u16::from_le_bytes([bytes[8], bytes[9]])),
        )),
        Container::Bmp if bytes.len() >= 26 => Some((
            i32::from_le_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]).unsigned_abs(),
            i32::from_le_bytes([bytes[22], bytes[23], bytes[24], bytes[25]]).unsigned_abs(),
        )),
        Container::WebP => webp_dimensions(bytes),
        Container::Jpeg => jpeg_dimensions(bytes),
        _ => None,
    }
}

fn webp_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    match bytes.get(12..16)? {
        b"VP8X" if bytes.len() >= 30 => {
            let w = 1
                + (u32::from(bytes[24])
                    | (u32::from(bytes[25]) << 8)
                    | (u32::from(bytes[26]) << 16));
            let h = 1
                + (u32::from(bytes[27])
                    | (u32::from(bytes[28]) << 8)
                    | (u32::from(bytes[29]) << 16));
            Some((w, h))
        }
        b"VP8 " if bytes.len() >= 30 => Some((
            u32::from(u16::from_le_bytes([bytes[26], bytes[27]]) & 0x3FFF),
            u32::from(u16::from_le_bytes([bytes[28], bytes[29]]) & 0x3FFF),
        )),
        b"VP8L" if bytes.len() >= 25 => {
            let bits = u32::from_le_bytes([bytes[21], bytes[22], bytes[23], bytes[24]]);
            Some(((bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1))
        }
        _ => None,
    }
}

fn jpeg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut i = 2;
    while i + 3 < bytes.len() {
        if bytes[i] != 0xFF {
            i += 1;
            continue;
        }
        while i < bytes.len() && bytes[i] == 0xFF {
            i += 1;
        }
        let &marker = bytes.get(i)?;
        i += 1;
        if marker == 0xD9 || marker == 0xDA {
            break;
        }
        if matches!(marker, 0x01 | 0xD0..=0xD7) {
            continue;
        }
        let seg_len = usize::from(u16::from_be_bytes([*bytes.get(i)?, *bytes.get(i + 1)?]));
        if seg_len < 2 || i + seg_len > bytes.len() {
            break;
        }
        if matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF) && seg_len >= 7 {
            let h = u32::from(u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]));
            let w = u32::from(u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]));
            return Some((w, h));
        }
        i += seg_len;
    }
    None
}

fn extension_image_mime(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?;
    match ext.to_ascii_lowercase().as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "bmp" => Some("image/bmp"),
        "svg" => Some("image/svg+xml"),
        "avif" => Some("image/avif"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniff_image_header_reads_dimensions_and_falls_back_by_extension() {
        let png = [
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0,
            0, 0, 16, 0, 0, 0, 9,
        ];
        assert_eq!(
            sniff_image_header(&png, Path::new("pic.bin")),
            (Some("image/png"), Some((16, 9)))
        );

        let gif = [b'G', b'I', b'F', b'8', b'9', b'a', 4, 0, 5, 0];
        assert_eq!(
            sniff_image_header(&gif, Path::new("anim.bin")),
            (Some("image/gif"), Some((4, 5)))
        );

        assert_eq!(
            sniff_image_header(b"<svg xmlns='http://www.w3.org/2000/svg'/>", Path::new("x")),
            (Some("image/svg+xml"), None)
        );
        assert_eq!(
            sniff_image_header(b"unknown", Path::new("photo.avif")),
            (Some("image/avif"), None)
        );
    }
}
