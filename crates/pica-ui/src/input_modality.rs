//! Editor caret input-method modality tracking (`en` / `EN` / `CAPS` / `拼` /
//! `拼·A` / `五` / `双` / `Rime` / composing) and IME preedit cursor/clause
//! projection helpers.
//!
//! Strictly pure safe Rust (`unsafe_code = "forbid"`), driven natively by Rune's
//! `App::on_input_source_change` / `SharedWindowSpec::on_input_source_change`
//! (`#11131`), `KeyModifierState::caps_lock()`, `Mods::shift`, and
//! `Ime::Preedit` / `Ime::Commit` / `Key::Text` transitions.

use std::ops::Range;

use rune::{Color, InputConversionMode, InputSource, KeyModifierState, Span};

use crate::theme::WorkbenchTheme;

/// Specific input method family shown on the editor caret and status bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum InputMethodKind {
    /// No input method signal observed yet.
    #[default]
    Unknown,
    /// Direct Latin / ASCII keyboard layout.
    English,
    /// Chinese Pinyin IME (Apple SCIM Pinyin, Fcitx5/IBus Pinyin, Sogou, WeType, MS Pinyin).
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
    /// Other Chinese IME engine.
    ChineseOther,
    /// Japanese IME (Kotoeri, Mozc, Anthy, KKC, SKK).
    Japanese,
    /// Korean Hangul IME.
    Korean,
}

impl InputMethodKind {
    /// Returns `true` when this input method is a CJK / IME layout rather than
    /// direct Latin keyboard input.
    #[must_use]
    pub(crate) const fn is_cjk(self) -> bool {
        !matches!(self, Self::Unknown | Self::English)
    }

    /// Compact typographic label for the caret badge in lowercase / normal mode.
    #[must_use]
    pub(crate) const fn lower_tag(self) -> &'static str {
        match self {
            Self::Unknown | Self::English => "en",
            Self::Pinyin => "拼",
            Self::Shuangpin => "双",
            Self::Wubi => "五",
            Self::Rime => "Rime",
            Self::Zhuyin => "注",
            Self::Cangjie => "仓",
            Self::ChineseOther => "中",
            Self::Japanese => "あ",
            Self::Korean => "한",
        }
    }

    /// Compact typographic label when Shift is held in this input method.
    #[must_use]
    pub(crate) const fn shift_tag(self) -> &'static str {
        match self {
            Self::Unknown | Self::English => "EN",
            Self::Pinyin => "拼⇧",
            Self::Shuangpin => "双⇧",
            Self::Wubi => "五⇧",
            Self::Rime => "Rime⇧",
            Self::Zhuyin => "注⇧",
            Self::Cangjie => "仓⇧",
            Self::ChineseOther => "中⇧",
            Self::Japanese => "あ⇧",
            Self::Korean => "한⇧",
        }
    }

    /// Compact typographic label when Caps Lock is toggled on.
    #[must_use]
    pub(crate) const fn caps_tag(self) -> &'static str {
        match self {
            Self::Unknown | Self::English => "CAPS",
            Self::Pinyin => "拼·A",
            Self::Shuangpin => "双·A",
            Self::Wubi => "五·A",
            Self::Rime => "Rime·A",
            Self::Zhuyin => "注·A",
            Self::Cangjie => "仓·A",
            Self::ChineseOther => "中·A",
            Self::Japanese => "あ·A",
            Self::Korean => "한·A",
        }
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
            0x0804 | 0x1004 => return InputMethodKind::Pinyin,
            0x0404 | 0x0C04 => return InputMethodKind::Zhuyin,
            0x0411 => return InputMethodKind::Japanese,
            0x0412 => return InputMethodKind::Korean,
            0x0409 | 0x0809 | 0x0C09 | 0x1009 => return InputMethodKind::English,
            _ => {}
        }
    }
    if id.starts_with("keyboard-")
        || id.starts_with("xkb:")
        || id.contains(".keylayout.")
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
    const PINYIN_MARKERS: [&str; 9] = [
        "pinyin", "itabc", "sogou", "wetype", "baidu", "scim", "mspy", "sunpy", "chinese",
    ];
    if PINYIN_MARKERS.iter().any(|marker| id.contains(marker)) {
        return InputMethodKind::Pinyin;
    }
    if id.contains("tcim") || id.contains("cjk") {
        return InputMethodKind::ChineseOther;
    }
    InputMethodKind::Unknown
}

/// Classifies a Rune `#11131` [`InputSource`] snapshot into [`InputMethodKind`].
#[must_use]
pub(crate) fn classify_input_source(source: &InputSource) -> InputMethodKind {
    let raw_id = source.source_id.as_deref().unwrap_or("");
    let classified = classify_engine_id(raw_id);
    if source.uses_ime && source.conversion_mode == InputConversionMode::Alphanumeric {
        let lower_id = raw_id.to_ascii_lowercase();
        let is_third_party_macos_cjk = source.ascii_capable == Some(true)
            && classified.is_cjk()
            && lower_id.contains(".inputmethod.")
            && !lower_id.contains(".scim.")
            && !lower_id.contains(".tcim.")
            && !lower_id.contains(".kotoeri.");
        if is_third_party_macos_cjk {
            return classified;
        }
        return InputMethodKind::English;
    }
    if classified != InputMethodKind::Unknown {
        return classified;
    }
    if let Some(lang) = source.language.as_deref() {
        let lower = lang.trim().to_ascii_lowercase();
        if lower.starts_with("ja") {
            return InputMethodKind::Japanese;
        }
        if lower.starts_with("ko") {
            return InputMethodKind::Korean;
        }
        if lower.starts_with("zh") {
            return InputMethodKind::ChineseOther;
        }
        if lower.starts_with("en") {
            return InputMethodKind::English;
        }
    }
    if source.uses_ime && source.conversion_mode == InputConversionMode::Native {
        InputMethodKind::ChineseOther
    } else if !source.uses_ime && source.ascii_capable == Some(true) {
        InputMethodKind::English
    } else {
        InputMethodKind::Unknown
    }
}

fn is_cjk_or_fullwidth_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{3000}'..='\u{30FF}'
            | '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{AC00}'..='\u{D7AF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{FE10}'..='\u{FE6F}'
            | '\u{FF01}'..='\u{FF60}'
    )
}

fn is_japanese_kana(ch: char) -> bool {
    matches!(ch, '\u{3040}'..='\u{30FF}')
}

fn is_korean_hangul(ch: char) -> bool {
    matches!(ch, '\u{AC00}'..='\u{D7AF}' | '\u{1100}'..='\u{11FF}')
}

fn is_unambiguous_ascii_input(ch: char) -> bool {
    ch.is_ascii_alphabetic()
        || matches!(
            ch,
            '!' | '"'
                | '#'
                | '$'
                | '%'
                | '&'
                | '\''
                | '('
                | ')'
                | '*'
                | '+'
                | ','
                | '-'
                | '.'
                | '/'
                | ':'
                | ';'
                | '<'
                | '='
                | '>'
                | '?'
                | '@'
                | '['
                | '\\'
                | ']'
                | '^'
                | '_'
                | '`'
                | '{'
                | '|'
                | '}'
                | '~'
        )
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
    /// Live case state (`Lower`, `ShiftUpper`, `CapsLock`).
    pub(crate) case: CaseState,
    /// Whether an OS IME composition (`Ime::Preedit`) is currently active.
    pub(crate) composing: bool,
    /// Whether the active preedit text contains uppercase Latin letters.
    pub(crate) preedit_uppercase: bool,
}

impl CaretModality {
    /// Resolved input method, defaulting to `English` before any CJK signal arrives
    /// so the caret immediately communicates its active state on focus.
    #[must_use]
    pub(crate) const fn effective_method(self) -> InputMethodKind {
        match self.method {
            InputMethodKind::Unknown => InputMethodKind::English,
            other => other,
        }
    }

    /// Returns `true` when the active input method is a CJK / IME layout.
    #[must_use]
    pub(crate) const fn is_cjk(self) -> bool {
        self.effective_method().is_cjk()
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

    /// Compact typographic badge label shown above the caret shoulder.
    ///
    /// - Idle: always indicates both active input method AND case (`en`, `EN`,
    ///   `CAPS`, `拼`, `拼⇧`, `拼·A`, `五`, `双`, `Rime`, `中`, ...).
    /// - Composing: hidden during normal lowercase Pinyin so it never crowds
    ///   typing or the OS candidate popup; displays `A` / `⇧A` when uppercase
    ///   Pinyin or Caps Lock is active.
    #[must_use]
    pub(crate) const fn tag_label(self) -> Option<&'static str> {
        if self.composing {
            return match self.case {
                CaseState::CapsLock => Some("A"),
                CaseState::ShiftUpper => Some("⇧A"),
                CaseState::Lower if self.preedit_uppercase => Some("⇧A"),
                CaseState::Lower => None,
            };
        }
        let method = self.effective_method();
        Some(match self.case {
            CaseState::CapsLock => method.caps_tag(),
            CaseState::ShiftUpper => method.shift_tag(),
            CaseState::Lower => method.lower_tag(),
        })
    }

    /// Semantic modality label used for accessibility metadata and state
    /// inspection (e.g. `en`, `EN`, `CAPS`, `拼`, `拼⇧`, `拼·A`, `拼·输入`).
    #[must_use]
    pub(crate) const fn status_label(self) -> &'static str {
        match self.tag_label() {
            Some(tag) => tag,
            None => "拼·输入",
        }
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

    /// Unified above-caret indicator badge dimensions `(width, height)` for the
    /// active input method and letter-case state (`None` composing -> slim accent
    /// cap; idle/uppercase -> non-clipping readable pill above the caret).
    #[must_use]
    pub(crate) fn above_badge_size(self) -> (f32, f32) {
        match self.tag_label() {
            None => (10.0, 3.0),
            Some("A") => (14.0, 12.0),
            Some("拼" | "双" | "五" | "注" | "仓" | "中" | "あ" | "한") => (16.0, 12.0),
            Some("en" | "EN") => (19.0, 12.0),
            Some("⇧A") => (22.0, 12.0),
            Some("拼⇧" | "双⇧" | "五⇧" | "注⇧" | "仓⇧" | "中⇧" | "あ⇧" | "한⇧") => {
                (24.0, 12.0)
            }
            Some("CAPS" | "Rime") => (28.0, 12.0),
            Some("拼·A" | "双·A" | "五·A" | "注·A" | "仓·A" | "中·A" | "あ·A" | "한·A") => {
                (30.0, 12.0)
            }
            Some("Rime⇧" | "Rime·A") => (38.0, 12.0),
            Some(_) => (28.0, 12.0),
        }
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
    caps_lock: bool,
    shift_held: bool,
}

impl InputModalityTracker {
    /// Creates a fresh tracker defaulting to unknown input source (displayed as `en`).
    #[must_use]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Clears transient Shift state when the window loses focus.
    pub(crate) fn on_window_focus(&mut self, focused: bool) -> bool {
        if focused {
            false
        } else {
            self.sync_shift(false)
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
        CaretModality {
            method: self.method,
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

    /// Records a non-empty IME preedit update, latching the matching CJK family
    /// while preserving a more specific engine detected from the OS (e.g. Rime/Wubi).
    pub(crate) fn on_ime_preedit(&mut self, text: &str) -> bool {
        let before = self.method;
        if !text.is_empty() {
            if text.chars().any(is_japanese_kana) {
                self.method = InputMethodKind::Japanese;
            } else if text.chars().any(is_korean_hangul) {
                self.method = InputMethodKind::Korean;
            } else if !self.method.is_cjk()
                && (text.chars().any(is_cjk_or_fullwidth_char)
                    || text.chars().any(|c| c.is_ascii_alphabetic()))
            {
                self.method = InputMethodKind::Pinyin;
            }
        }
        self.method != before
    }

    /// Records an IME commit event, updating CJK vs English heuristics.
    pub(crate) fn on_ime_commit(&mut self, text: &str, was_composing: bool) -> bool {
        let before = self.method;
        if text.chars().any(is_japanese_kana) {
            self.method = InputMethodKind::Japanese;
        } else if text.chars().any(is_korean_hangul) {
            self.method = InputMethodKind::Korean;
        } else if text.chars().any(is_cjk_or_fullwidth_char) {
            if !self.method.is_cjk() {
                self.method = InputMethodKind::Pinyin;
            }
        } else if !was_composing && text.chars().any(is_unambiguous_ascii_input) {
            self.method = InputMethodKind::English;
        }
        self.method != before
    }

    /// Records a direct non-IME `Key::Text` character press.
    pub(crate) fn on_key_text(&mut self, text: &str) -> bool {
        let before = self.method;
        if text.chars().any(is_japanese_kana) {
            self.method = InputMethodKind::Japanese;
        } else if text.chars().any(is_korean_hangul) {
            self.method = InputMethodKind::Korean;
        } else if text.chars().any(is_cjk_or_fullwidth_char) {
            if !self.method.is_cjk() {
                self.method = InputMethodKind::Pinyin;
            }
        } else if text.chars().any(is_unambiguous_ascii_input) {
            self.method = InputMethodKind::English;
        }
        self.method != before
    }

    /// Applies an authoritative OS input-source snapshot delivered by Rune `#11131`.
    pub(crate) fn apply_os_source(&mut self, source: &InputSource) -> bool {
        let before = self.method;
        let kind = classify_input_source(source);
        if kind != InputMethodKind::Unknown {
            self.method = kind;
        }
        self.method != before
    }
}
