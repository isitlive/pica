//! Editor input language, IME engine, letter case and preedit projection.
//! A keyboard layout or engine name alone does not identify an IME's active mode.
//!
//! Strictly pure safe Rust (`unsafe_code = "forbid"`), driven natively by Rune's
//! `App::on_input_source_change` / `SharedWindowSpec::on_input_source_change`
//! (`#11131`), `KeyModifierState::caps_lock()`, `Mods::shift`, and
//! `Ime::Preedit` / `Ime::Commit` / `Key::Text` transitions.

use std::ops::Range;

use rune::{Color, InputConversionMode, InputSource, KeyModifierState, Span};

use crate::i18n::{tr, tr_fmt};
use crate::theme::WorkbenchTheme;

/// Specific input method family shown on the editor caret and status bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum InputMethodKind {
    /// No input method signal observed yet.
    #[default]
    Unknown,
    /// Direct Latin / ASCII keyboard layout.
    English,
    /// Chinese Pinyin IME (Apple SCIM Pinyin, Fcitx5/IBus Pinyin, MS Pinyin).
    Pinyin,
    /// Chinese Shuangpin (Double Pinyin) IME.
    Shuangpin,
    /// Chinese Wubi IME.
    Wubi,
    /// Rime / Squirrel / Weasel IME engine.
    Rime,
    /// Traditional Chinese Zhuyin / Bopomofo IME.
    Zhuyin,
    /// Traditional Chinese Cangjie / Sucheng IME.
    Cangjie,
    /// Named input engines whose IDs do not imply a particular spelling scheme.
    Sogou,
    Baidu,
    WeType,
    /// Other Chinese IME engine.
    ChineseOther,
    /// Japanese IME (Kotoeri, Mozc, Anthy, KKC, SKK).
    Japanese,
    /// Korean Hangul IME.
    Korean,
}

/// The language typed by the next key, independently of which IME is selected.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum InputLanguage {
    #[default]
    Unknown,
    English,
    Chinese,
    Japanese,
    Korean,
}

impl InputMethodKind {
    fn language(self) -> InputLanguage {
        match self {
            Self::Unknown => InputLanguage::Unknown,
            Self::English => InputLanguage::English,
            Self::Japanese => InputLanguage::Japanese,
            Self::Korean => InputLanguage::Korean,
            _ => InputLanguage::Chinese,
        }
    }

    fn engine_label(self) -> Option<String> {
        Some(match self {
            Self::Pinyin => tr("ime.pinyin"),
            Self::Sogou => tr("ime.sogou"),
            Self::Baidu => tr("ime.baidu"),
            Self::WeType => tr("ime.wetype"),
            Self::Shuangpin => tr("ime.shuangpin"),
            Self::Wubi => tr("ime.wubi"),
            Self::Rime => "Rime".to_owned(),
            Self::Zhuyin => tr("ime.zhuyin"),
            Self::Cangjie => tr("ime.cangjie"),
            _ => return None,
        })
    }

    /// Stable lowercase identifier used in `editor.ime_display.engines`.
    #[must_use]
    pub(crate) const fn slug(self) -> Option<&'static str> {
        Some(match self {
            Self::Pinyin => "pinyin",
            Self::Shuangpin => "shuangpin",
            Self::Wubi => "wubi",
            Self::Rime => "rime",
            Self::Zhuyin => "zhuyin",
            Self::Cangjie => "cangjie",
            Self::Sogou => "sogou",
            Self::Baidu => "baidu",
            Self::WeType => "wetype",
            _ => return None,
        })
    }

    /// Built-in 1-character compact badge when `editor.ime_display.show_engine` is enabled.
    #[must_use]
    pub(crate) const fn default_short_tag(self) -> Option<&'static str> {
        Some(match self {
            Self::Pinyin => "拼",
            Self::Shuangpin => "双",
            Self::Wubi => "五",
            Self::Rime => "R",
            Self::Zhuyin => "注",
            Self::Cangjie => "仓",
            Self::Sogou => "搜",
            Self::Baidu => "百",
            Self::WeType => "微",
            _ => return None,
        })
    }
}

/// Classifies a platform keyboard layout, IME engine identifier, 16-bit Windows
/// LANGID (`"0x0804"`), or 32-bit Windows HKL (`"0x08040804"`, `"0xe0010804"`).
#[must_use]
pub(crate) fn classify_engine_id(raw: &str) -> InputMethodKind {
    let id = raw.trim().to_ascii_lowercase();
    if id.is_empty() {
        return InputMethodKind::Unknown;
    }
    if let Some(hex) = id.strip_prefix("0x")
        && let Ok(val) = u32::from_str_radix(hex, 16)
    {
        let lang_id = (val & 0xFFFF) as u16;
        match lang_id {
            // A LANGID identifies a language, not a specific input engine.
            0x0804 | 0x1004 | 0x0404 | 0x0C04 | 0x1404 => return InputMethodKind::ChineseOther,
            0x0411 => return InputMethodKind::Japanese,
            0x0412 => return InputMethodKind::Korean,
            0x0409 | 0x0809 | 0x0C09 | 0x1009 => return InputMethodKind::English,
            _ => {}
        }
    }
    if ["keyboard-us", "keyboard-gb", "xkb:us:", "xkb:gb:"]
        .iter()
        .any(|prefix| id.starts_with(prefix))
        || id.rsplit_once(".keylayout.").is_some_and(|(_, name)| {
            matches!(
                name,
                "abc" | "us" | "british" | "dvorak" | "usinternational-pc"
            )
        })
        || id.ends_with(".roman")
        || matches!(
            id.as_str(),
            "abc"
                | "us"
                | "u.s."
                | "en"
                | "eng"
                | "english"
                | "british"
                | "roman"
                | "dvorak"
                | "colemak"
        )
    {
        return InputMethodKind::English;
    }
    if id.contains("shuangpin") {
        return InputMethodKind::Shuangpin;
    }
    if id.contains("wubi") || id.contains("wbx") || id.contains("wbpy") {
        return InputMethodKind::Wubi;
    }
    if id.contains("rime") || id.contains("squirrel") || id.contains("weasel") {
        return InputMethodKind::Rime;
    }
    if id.contains("zhuyin") || id.contains("bopomofo") || id.contains("chewing") {
        return InputMethodKind::Zhuyin;
    }
    if id.contains("cangjie") || id.contains("sucheng") {
        return InputMethodKind::Cangjie;
    }
    if id.contains("kotoeri")
        || id.contains("mozc")
        || id.contains("anthy")
        || id.contains("japanese")
        || id.contains(".kkc")
        || id.contains("skk")
    {
        return InputMethodKind::Japanese;
    }
    if id.contains("hangul") || id.contains("korean") {
        return InputMethodKind::Korean;
    }
    if id.contains("sogou") {
        return InputMethodKind::Sogou;
    }
    if id.contains("baidu") {
        return InputMethodKind::Baidu;
    }
    if id.contains("wetype") {
        return InputMethodKind::WeType;
    }
    const PINYIN_MARKERS: [&str; 4] = ["pinyin", "itabc", "mspy", "sunpy"];
    if PINYIN_MARKERS.iter().any(|marker| id.contains(marker)) {
        return InputMethodKind::Pinyin;
    }
    if ["tcim", "scim", "chinese"].iter().any(|m| id.contains(m)) {
        return InputMethodKind::ChineseOther;
    }
    InputMethodKind::Unknown
}

/// Normalize one Rune snapshot. Keep an engine name even in its Latin sub-mode.
pub(crate) fn classify_input_source(source: &InputSource) -> (InputMethodKind, InputLanguage) {
    use InputLanguage as Lang;
    let id = source.source_id.as_deref().unwrap_or("");
    let engine = classify_engine_id(id);
    let language = match source
        .language
        .as_deref()
        .unwrap_or("")
        .split(['-', '_'])
        .next()
    {
        Some(lang) if lang.eq_ignore_ascii_case("ja") => Lang::Japanese,
        Some(lang) if lang.eq_ignore_ascii_case("ko") => Lang::Korean,
        Some(lang) if lang.eq_ignore_ascii_case("zh") => Lang::Chinese,
        Some(lang) if lang.eq_ignore_ascii_case("en") => Lang::English,
        _ => Lang::Unknown,
    };
    let native = if engine == InputMethodKind::Unknown {
        language
    } else {
        engine.language()
    };
    let mac_ime_capability = source.ascii_capable == Some(true)
        && source.uses_ime
        && id.to_ascii_lowercase().contains(".inputmethod.")
        && !id.starts_with("com.apple.");
    let mode = match source.conversion_mode {
        // Rune's macOS TIS adapter derives this flag from ASCII *capability*.
        // Squirrel and other third-party engines keep that flag in both modes.
        InputConversionMode::Alphanumeric if mac_ime_capability => Lang::Unknown,
        InputConversionMode::Alphanumeric if source.uses_ime => Lang::English,
        InputConversionMode::Native => native,
        _ if !source.uses_ime => native,
        _ => Lang::Unknown,
    };
    (engine, mode)
}

/// Live letter-case modifier state shown on the editor caret.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum CaseState {
    /// Normal lowercase input.
    #[default]
    Lower,
    /// Temporary uppercase (`Shift` held).
    ShiftUpper,
    /// Persistent uppercase (`Caps Lock` active; highest priority).
    CapsLock,
}

/// Complete visual modality rendered by the active editor caret.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct CaretModality {
    /// Detected input method family (`English`, `Pinyin`, `Wubi`, `Rime`, ...).
    pub(crate) method: InputMethodKind,
    /// Current mode, which can be English even for a Chinese IME.
    pub(crate) language: InputLanguage,
    /// Only the last input, not the system, identified the language.
    pub(crate) inferred: bool,
    /// Live case state (`Lower`, `ShiftUpper`, `CapsLock`).
    pub(crate) case: CaseState,
    /// Whether an OS IME composition (`Ime::Preedit`) is currently active.
    pub(crate) composing: bool,
    /// Whether the active preedit text contains uppercase Latin letters.
    pub(crate) preedit_uppercase: bool,
}

impl CaretModality {
    #[must_use]
    pub(crate) const fn is_cjk(self) -> bool {
        matches!(
            self.language,
            InputLanguage::Chinese | InputLanguage::Japanese | InputLanguage::Korean
        )
    }

    /// Returns `true` when Caps Lock is engaged.
    #[must_use]
    pub(crate) const fn is_caps_lock(self) -> bool {
        matches!(self.case, CaseState::CapsLock)
    }

    /// Returns `true` when Shift-uppercase or uppercase Pinyin is active.
    #[must_use]
    pub(crate) const fn is_shift_or_upper_preedit(self) -> bool {
        matches!(self.case, CaseState::ShiftUpper) || (self.composing && self.preedit_uppercase)
    }

    const fn has_reported_language(self) -> bool {
        !self.inferred && !matches!(self.language, InputLanguage::Unknown)
    }

    /// Last input describes the previous keystroke. Keep that history in
    /// the status bar so the floating hint cannot obscure the preceding line.
    #[must_use]
    pub(crate) const fn has_caret_hint(self) -> bool {
        self.composing || self.has_reported_language() || !matches!(self.case, CaseState::Lower)
    }

    /// Pair modifiers with a reported language. During preedit or when
    /// the OS provides only the modifier, show just that modifier.
    #[must_use]
    pub(crate) fn tag_label(self) -> Option<String> {
        if self.composing || (!self.has_reported_language() && self.case != CaseState::Lower) {
            return match self.case {
                CaseState::CapsLock => Some("⇪".into()),
                CaseState::ShiftUpper => Some("⇧".into()),
                CaseState::Lower if self.preedit_uppercase => Some("⇧".into()),
                CaseState::Lower => None,
            };
        }
        let mut tag = match self.language {
            InputLanguage::Unknown => "?".to_owned(),
            InputLanguage::English => tr("ime.short_english"),
            InputLanguage::Chinese => tr("ime.short_chinese"),
            InputLanguage::Japanese => tr("ime.short_japanese"),
            InputLanguage::Korean => tr("ime.short_korean"),
        };
        if self.inferred {
            tag.push('?');
        }
        match self.case {
            CaseState::CapsLock => tag.push('⇪'),
            CaseState::ShiftUpper => tag.push('⇧'),
            CaseState::Lower => {}
        }
        Some(tag)
    }

    /// Compact, user-configurable status-bar readout (e.g. `中`, `EN`, `EN ⇧`, `中·微`),
    /// leaving the full localized description for hover tooltips and accessibility labels.
    #[must_use]
    pub(crate) fn compact_status_label(self, cfg: &pica_settings::ImeDisplayConfig) -> String {
        let non_empty = |custom: &str, fallback: &str| -> String {
            let trimmed = custom.trim();
            if trimmed.is_empty() {
                fallback.to_owned()
            } else {
                trimmed.to_owned()
            }
        };
        let mut out = match self.language {
            InputLanguage::Unknown if self.composing => String::new(),
            InputLanguage::Unknown => "?".to_owned(),
            InputLanguage::English => non_empty(&cfg.english, "EN"),
            InputLanguage::Chinese => non_empty(&cfg.chinese, "中"),
            InputLanguage::Japanese => non_empty(&cfg.japanese, "日"),
            InputLanguage::Korean => non_empty(&cfg.korean, "한"),
        };
        if self.inferred && !out.is_empty() {
            out.push('?');
        }
        if let Some(slug) = self.method.slug() {
            let custom_engine = cfg
                .engines
                .get(slug)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty());
            let engine_tag = custom_engine.or_else(|| {
                cfg.show_engine
                    .then(|| self.method.default_short_tag())
                    .flatten()
            });
            if let Some(tag) = engine_tag {
                if !out.is_empty() {
                    out.push('·');
                }
                out.push_str(tag);
            }
        }
        if self.composing && out.is_empty() {
            out.push('…');
        }
        let modifier = if self.is_caps_lock() {
            Some(non_empty(&cfg.caps_lock, "⇪"))
        } else if self.case == CaseState::ShiftUpper {
            Some(non_empty(&cfg.shift, "⇧"))
        } else {
            None
        };
        if let Some(m) = modifier {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&m);
        }
        out
    }

    /// The editor corner, status bar tooltip and accessible label use the full wording.
    #[must_use]
    pub(crate) fn status_label(self) -> String {
        let mut label = match self.language {
            InputLanguage::Unknown if self.composing => String::new(),
            InputLanguage::Unknown => tr("ime.unknown"),
            InputLanguage::English => tr("ime.english"),
            InputLanguage::Chinese => tr("ime.chinese"),
            InputLanguage::Japanese => tr("ime.japanese"),
            InputLanguage::Korean => tr("ime.korean"),
        };
        if self.inferred {
            label = tr_fmt!("ime.last_input", language => label);
        }
        let mut add = |part: &str| {
            if !label.is_empty() {
                label.push_str(" · ");
            }
            label.push_str(part);
        };
        if let Some(engine) = self.method.engine_label() {
            add(&engine);
        }
        if self.composing {
            add(&tr("ime.composing"));
        }
        if self.is_caps_lock() {
            add(&tr("ime.caps_lock"));
        } else if self.case == CaseState::ShiftUpper {
            add("Shift");
        }
        label
    }

    /// Thickened vertical caret shaft width calibrated to input method and case state.
    #[must_use]
    pub(crate) const fn caret_width(self) -> f32 {
        if self.is_caps_lock() || self.composing {
            3.0
        } else if self.is_cjk() || matches!(self.case, CaseState::ShiftUpper) {
            2.8
        } else {
            2.6
        }
    }

    /// The key floats above the caret. Kept compact so it fits cleanly inside
    /// normal inter-line leading without obscuring glyphs on the line above (#737).
    #[must_use]
    pub(crate) fn above_badge_size(self) -> (f32, f32) {
        if self.composing || !self.has_reported_language() {
            return if self.is_caps_lock() || self.is_shift_or_upper_preedit() {
                (17.0, 11.5)
            } else {
                (10.0, 3.0)
            };
        }
        let width = if self.case == CaseState::Lower {
            17.0
        } else {
            26.0
        };
        (width, 11.5)
    }

    /// Caret vertical bar color calibrated to Pica's monochrome-ink + single-accent
    /// palette so CJK / IME mode stands out clearly from direct English input.
    #[must_use]
    pub(crate) fn caret_color(self, theme: WorkbenchTheme) -> Color {
        if self.composing || self.is_cjk() {
            theme.accent
        } else if matches!(self.case, CaseState::CapsLock | CaseState::ShiftUpper) {
            theme.strong
        } else {
            theme.ink.alpha(0.92)
        }
    }
}

/// Read-only view of an active IME preedit for leaf, trailing-line, and
/// 2D table-cell projection.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PreeditDisplay<'a> {
    /// Ephemeral composition string spliced at the caret.
    pub(crate) text: &'a str,
    /// Clamped UTF-8 byte cursor/selection `(start, end)` within `text`.
    pub(crate) cursor: Option<(usize, usize)>,
    /// Resolved UTF-8 byte offset within `text` where the visible caret sits.
    pub(crate) caret: usize,
    /// Active conversion clauses within `text` as reported by the OS IME.
    pub(crate) clauses: &'a [rune::Clause],
}

impl<'a> PreeditDisplay<'a> {
    /// Wraps plain preedit text with no explicit sub-cursor or clause metadata.
    #[cfg(test)]
    #[must_use]
    pub(crate) const fn plain(text: &'a str) -> Self {
        Self {
            text,
            cursor: None,
            caret: text.len(),
            clauses: &[],
        }
    }

    /// UTF-8 byte offset within `self.text` where the visible caret sits.
    #[must_use]
    pub(crate) fn caret_byte(self) -> usize {
        self.text.floor_char_boundary(self.caret)
    }

    /// Appends understated preedit underline and segmented target-clause
    /// highlights for `self` spliced at byte offset `start` inside a rendered leaf.
    pub(crate) fn push_styled_spans(
        self,
        start: usize,
        theme: WorkbenchTheme,
        spans: &mut Vec<Span>,
        highlights: &mut Vec<(Range<usize>, Color)>,
    ) {
        let len = self.text.len();
        if len == 0 {
            return;
        }
        let end = start + len;
        let base_ul = if self.clauses.len() > 1 { 0.42 } else { 0.62 };
        spans.push(
            Span::new(start, end)
                .color(theme.preedit)
                .underline(theme.preedit.alpha(base_ul)),
        );
        let target_wash = theme.preedit.alpha(if theme.dark { 0.14 } else { 0.09 });
        let mut drew_target_clause = false;
        for clause in self.clauses {
            let r = clause.range();
            let a = self.text.floor_char_boundary(r.start);
            let b = self.text.floor_char_boundary(r.end);
            if a < b && clause.is_target() {
                drew_target_clause = true;
                spans.push(
                    Span::new(start + a, start + b)
                        .color(theme.preedit)
                        .underline(theme.preedit),
                );
                highlights.push(((start + a)..(start + b), target_wash));
            }
        }
        if !drew_target_clause && let Some((raw_a, raw_b)) = self.cursor {
            let a = self.text.floor_char_boundary(raw_a.min(raw_b));
            let b = self.text.floor_char_boundary(raw_a.max(raw_b));
            if a < b {
                spans.push(
                    Span::new(start + a, start + b)
                        .color(theme.preedit)
                        .underline(theme.preedit),
                );
                highlights.push(((start + a)..(start + b), target_wash));
            }
        }
    }
}

/// Clamps and orders an OS-supplied IME preedit cursor/selection pair to valid
/// UTF-8 character boundaries within `text`.
#[must_use]
pub(crate) fn clamp_preedit_cursor(
    text: &str,
    cursor: Option<(usize, usize)>,
) -> Option<(usize, usize)> {
    let (raw_a, raw_b) = cursor?;
    let a = text.floor_char_boundary(raw_a);
    let b = text.floor_char_boundary(raw_b);
    Some((a.min(b), a.max(b)))
}

/// Resolves the visible caret byte offset inside `text` across macOS, Windows,
/// Wayland, and X11 IME conventions.
#[must_use]
pub(crate) fn resolve_preedit_caret(
    text: &str,
    cursor: Option<(usize, usize)>,
    clauses: &[rune::Clause],
    prev_text: Option<&str>,
    prev_caret: Option<usize>,
) -> usize {
    if text.is_empty() {
        return 0;
    }
    let Some((_, end)) = clamp_preedit_cursor(text, cursor) else {
        return text.len();
    };
    if end > 0 {
        return end;
    }
    if prev_text == Some(text) && prev_caret.is_some_and(|p| p > 0) {
        return 0;
    }
    if let Some(target_end) = clauses
        .iter()
        .find(|c| c.is_target() && c.range().end > 0)
        .map(|c| text.floor_char_boundary(c.range().end))
        .filter(|&e| e > 0)
    {
        return target_end;
    }
    text.len()
}

/// Per-window input-method modality state machine backed by Rune `#11131`
/// (`App::on_input_source_change`) and modifier/IME callbacks.
#[derive(Default)]
pub(crate) struct InputModalityTracker {
    method: InputMethodKind,
    reported: InputLanguage,
    last_input: InputLanguage,
    caps_lock: bool,
    shift_held: bool,
}

impl InputModalityTracker {
    /// Creates a fresh tracker without assuming a keyboard layout.
    #[must_use]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Clears transient Shift state when the window loses focus.
    pub(crate) fn on_window_focus(&mut self, focused: bool) -> bool {
        if focused {
            false
        } else {
            let changed = self.last_input != InputLanguage::Unknown;
            self.last_input = InputLanguage::Unknown;
            self.sync_shift(false) || changed
        }
    }

    /// Resolves the complete [`CaretModality`] for the current composition state.
    #[must_use]
    pub(crate) fn modality(&self, preedit_text: Option<&str>) -> CaretModality {
        let composing = preedit_text.is_some_and(|t| !t.is_empty());
        let preedit_uppercase =
            preedit_text.is_some_and(|t| t.chars().any(|c| c.is_ascii_uppercase()));
        let case = if self.caps_lock {
            CaseState::CapsLock
        } else if self.shift_held {
            CaseState::ShiftUpper
        } else {
            CaseState::Lower
        };
        let inferred = !composing
            && self.reported == InputLanguage::Unknown
            && self.last_input != InputLanguage::Unknown;
        CaretModality {
            method: self.method,
            language: if inferred {
                self.last_input
            } else {
                self.reported
            },
            inferred,
            case,
            composing,
            preedit_uppercase,
        }
    }

    /// Synchronizes Caps Lock state from Rune's [`KeyModifierState`].
    pub(crate) fn sync_modifier_state(&mut self, state: KeyModifierState) -> bool {
        let next = state.caps_lock();
        let changed = self.caps_lock != next;
        self.caps_lock = next;
        changed
    }

    /// Synchronizes live `Shift` held state from Rune's [`rune::Mods`].
    pub(crate) fn sync_shift(&mut self, shift: bool) -> bool {
        let changed = self.shift_held != shift;
        self.shift_held = shift;
        changed
    }

    /// Synchronizes both `Caps Lock` and `Shift` in one call.
    pub(crate) fn sync_modifiers(&mut self, state: KeyModifierState, mods: rune::Mods) -> bool {
        let a = self.sync_modifier_state(state);
        let b = self.sync_shift(mods.shift);
        a || b
    }

    /// Synchronizes modifier state for a logical key event.
    pub(crate) fn on_key_event(&mut self, mods: KeyModifierState) {
        self.sync_modifier_state(mods);
    }

    /// Observes a physical input event on the editor surface so standalone
    /// `Caps Lock` and `Shift` changes update the caret immediately.
    pub(crate) fn on_physical_input(
        &mut self,
        event: &rune::PhysicalInput,
        state: KeyModifierState,
        mods: rune::Mods,
    ) -> bool {
        let mut changed = self.sync_modifiers(state, mods);
        match event {
            rune::PhysicalInput::Modifiers(m) => {
                changed |= self.sync_shift(m.shift);
            }
            rune::PhysicalInput::FocusLost => {
                changed |= self.sync_shift(false);
            }
            rune::PhysicalInput::Key { .. } => {}
        }
        changed
    }

    /// Only accepted keystrokes and IME commits provide evidence for unreported modes.
    /// An inline candidate can contain Han characters even when it is later cancelled.
    pub(crate) fn on_text_input(&mut self, text: &str) -> bool {
        use InputLanguage as Lang;
        if self.reported != Lang::Unknown || text.is_empty() {
            return false;
        }
        let mut observed = Lang::Unknown;
        for ch in text.chars() {
            match ch {
                '\u{3041}'..='\u{3096}' | '\u{30A1}'..='\u{30FA}' => {
                    observed = Lang::Japanese;
                    break;
                }
                '\u{AC00}'..='\u{D7AF}' | '\u{1100}'..='\u{11FF}' => {
                    observed = Lang::Korean;
                    break;
                }
                '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' => {
                    observed = if self.method == InputMethodKind::Japanese {
                        Lang::Japanese
                    } else {
                        Lang::Chinese
                    };
                }
                _ if ch.is_ascii_alphabetic() && observed == Lang::Unknown => {
                    observed = Lang::English;
                }
                _ => {}
            }
        }
        if observed == Lang::Unknown || self.last_input == observed {
            return false;
        }
        self.last_input = observed;
        true
    }

    /// Every source change supersedes previous per-window evidence, even if
    /// the new source does not expose its internal English/native toggle.
    pub(crate) fn apply_os_source(&mut self, source: &InputSource) -> bool {
        let before = self.modality(None);
        (self.method, self.reported) = classify_input_source(source);
        self.last_input = InputLanguage::Unknown;
        self.modality(None) != before
    }
}
