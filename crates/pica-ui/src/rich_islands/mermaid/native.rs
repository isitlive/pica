//! Native `rune-mermaid` diagram drawing and standalone SVG export helpers.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use rune::{Color, El, el};
use rune_mermaid::{DrawingModel, Hover, try_prepare_drawing};

use super::{MAX_CACHE_ENTRIES, MAX_MERMAID_CACHE_BYTES, MermaidDiagram};

#[derive(Clone, PartialEq, Eq, Hash)]
struct UiModelKey {
    source: Arc<str>,
    dark: bool,
    accent: [u32; 4],
    style_hash: u64,
    font_epoch: u64,
    ui_cache_gen: u64,
}

impl UiModelKey {
    fn from_diagram(d: &MermaidDiagram) -> Self {
        use std::hash::{Hash as _, Hasher as _};
        let color_bits = |c: Color| [c.r.to_bits(), c.g.to_bits(), c.b.to_bits(), c.a.to_bits()];
        let mut sh = std::collections::hash_map::DefaultHasher::new();
        d.style.hash(&mut sh);
        Self {
            source: Arc::clone(&d.source),
            dark: d.dark,
            accent: color_bits(d.accent),
            style_hash: sh.finish(),
            font_epoch: rune::text::font_epoch(),
            ui_cache_gen: d.ui_cache_gen,
        }
    }
}

struct UiModelEntry {
    model: DrawingModel,
    cost_bytes: usize,
    used: u64,
}

#[derive(Default)]
struct UiModelCache {
    entries: HashMap<UiModelKey, UiModelEntry>,
    total_bytes: usize,
    clock: u64,
    #[cfg(test)]
    hits: usize,
    #[cfg(test)]
    misses: usize,
}

impl UiModelCache {
    fn get_or_prepare(&mut self, d: &MermaidDiagram) -> Option<DrawingModel> {
        let key = UiModelKey::from_diagram(d);
        if let Some(entry) = self.entries.get_mut(&key) {
            self.clock = self.clock.wrapping_add(1);
            entry.used = self.clock;
            #[cfg(test)]
            {
                self.hits += 1;
            }
            return Some(entry.model.clone());
        }
        #[cfg(test)]
        {
            self.misses += 1;
        }
        let model = try_prepare_drawing(&d.source, &d.style, Hover::Neighbours, d.accent).ok()?;
        let cost = d.cost_bytes.max(256);
        self.clock = self.clock.wrapping_add(1);
        if let Some(prev) = self.entries.insert(
            key,
            UiModelEntry {
                model: model.clone(),
                cost_bytes: cost,
                used: self.clock,
            },
        ) {
            self.total_bytes = self.total_bytes.saturating_sub(prev.cost_bytes);
        }
        self.total_bytes = self.total_bytes.saturating_add(cost);
        self.evict_to(MAX_CACHE_ENTRIES, MAX_MERMAID_CACHE_BYTES);
        Some(model)
    }

    fn evict_to(&mut self, max_entries: usize, max_bytes: usize) {
        while self.entries.len() > max_entries || self.total_bytes > max_bytes {
            let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, e)| e.used)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some(removed) = self.entries.remove(&oldest) {
                self.total_bytes = self.total_bytes.saturating_sub(removed.cost_bytes);
            }
        }
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.total_bytes = 0;
    }
}

thread_local! {
    /// Persistent UI-thread `DrawingModel` LRU cache immune to `rune-mermaid`'s
    /// 24-entry / 4 MiB / `rest_at()` eviction cliff. Holding `DrawingModel`
    /// (`Rc<Scene>`) directly lets `drawing()` call `model.draw(...)` in O(1)
    /// without synchronous parse+layout stalls on scroll-back, >24 diagrams, or
    /// window rest/wake while preserving native `Hover::Neighbours`.
    static UI_MODEL_CACHE: RefCell<UiModelCache> = RefCell::new(UiModelCache::default());
}

/// Drops cached UI-thread `DrawingModel`s when `MermaidStore` clears or changes epoch.
pub(super) fn clear_ui_model_cache() {
    let _ = UI_MODEL_CACHE.try_with(|cell| {
        if let Ok(mut cache) = cell.try_borrow_mut() {
            cache.clear();
        }
    });
}

/// Evicts oldest UI-thread `DrawingModel`s down to `max_bytes`.
pub(super) fn trim_ui_model_cache(max_bytes: usize) {
    let _ = UI_MODEL_CACHE.try_with(|cell| {
        if let Ok(mut cache) = cell.try_borrow_mut() {
            cache.evict_to(MAX_CACHE_ENTRIES, max_bytes);
        }
    });
}

#[cfg(test)]
pub(super) fn ui_model_cache_stats() -> (usize, usize, usize) {
    UI_MODEL_CACHE.with(|cell| {
        let c = cell.borrow();
        (c.entries.len(), c.hits, c.misses)
    })
}

#[cfg(test)]
pub(super) fn reset_ui_model_cache_stats() {
    UI_MODEL_CACHE.with(|cell| {
        let mut c = cell.borrow_mut();
        c.clear();
        c.hits = 0;
        c.misses = 0;
    });
}

impl MermaidDiagram {
    /// Renders the live native `rune-mermaid` interactive diagram on the UI
    /// thread using our persistent `UI_MODEL_CACHE` (64 entries / 32 MiB,
    /// immune to `rune-mermaid`'s `rest_at()` eviction) so `Hover::Neighbours`
    /// works natively without synchronous parse+layout stalls on scroll-back.
    pub(super) fn drawing(&self, w: f32, h: f32) -> El {
        let frame = el().size(w, h);
        let model = UI_MODEL_CACHE.with(|cell| cell.borrow_mut().get_or_prepare(self));
        if let Some(model) = model {
            let drawing = model.draw(|_| Vec::new());
            let [width, height] = drawing.size;
            if width > 0.0 && height > 0.0 {
                let scale = (w / width).min(h / height);
                let layer = if (scale - 1.0).abs() < 1e-4 {
                    el().absolute(0., 0.).size(width, height).child(drawing.el)
                } else {
                    el().absolute(0., 0.)
                        .size(width, height)
                        .origin(0., 0.)
                        .scale(scale)
                        .child(drawing.el)
                };
                return frame.child(layer);
            }
        }
        frame
    }
}

/// Rune 21b8b99 unescapes quoted node text before recognizing line breaks.
/// Translate only single escaped breaks in quoted flowchart labels for layout.
pub(super) fn flowchart_breaks(source: &str) -> std::borrow::Cow<'_, str> {
    let header = source
        .lines()
        .map(str::trim)
        .find(|s| !s.is_empty() && !s.starts_with("%%"))
        .and_then(|line| line.split_whitespace().next());
    if !matches!(header, Some("graph" | "flowchart")) || !source.contains("\\n") {
        return source.into();
    }
    let mut out = String::with_capacity(source.len());
    let mut quoted = false;
    let mut chars = source.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => quoted = !quoted,
            '\n' => quoted = false,
            '\\' if quoted => {
                if chars.next_if_eq(&'n').is_some() {
                    out.push_str("<br/>");
                } else {
                    out.push(ch);
                    out.extend(chars.next());
                }
                continue;
            }
            _ => {}
        }
        out.push(ch);
    }
    out.into()
}

/// Renders a Mermaid diagram directly into a standalone vector SVG string
/// matching Pica's active theme palette.
pub(crate) fn render_mermaid_svg(
    raw: &str,
    theme: crate::theme::WorkbenchTheme,
) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("empty Mermaid diagram".to_owned());
    }
    if raw.len() > super::MAX_SOURCE_BYTES {
        return Err(format!(
            "Mermaid source exceeds {} bytes",
            super::MAX_SOURCE_BYTES
        ));
    }
    let style = theme.mermaid_style(super::LAYOUT_WIDTH).min_scale(1.0);
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let source = flowchart_breaks(trimmed);
        let model = try_prepare_drawing(&source, &style, Hover::Off, theme.accent)
            .map_err(|err| err.to_string())?;
        Ok(model.to_svg())
    }))
    .map_err(|_| "Mermaid SVG export panicked".to_owned())?
}
