//! Platform CJK sans fallback stack and fullwidth punctuation run overrides.

/// Platform-native CJK sans fallback stack matching Rune's `TextSystem` Chinese
/// cascade (avoiding PingFang's `hvgl` table on Apple platforms while keeping
/// fullwidth CJK parentheses `（）` and punctuation identical across bold/Latin
/// run boundaries).
#[must_use]
const fn platform_cjk_sans_stack() -> &'static str {
    #[cfg(target_vendor = "apple")]
    {
        "Hiragino Sans GB, Heiti SC, Heiti TC, Hiragino Sans"
    }
    #[cfg(windows)]
    {
        "Microsoft YaHei, SimHei"
    }
    #[cfg(not(any(target_vendor = "apple", windows)))]
    {
        "Noto Sans CJK SC, Source Han Sans SC, WenQuanYi Micro Hei, WenQuanYi Zen Hei, Droid Sans Fallback"
    }
}

/// Returns `true` if `ch` is a CJK fullwidth punctuation or bracket codepoint whose
/// Unicode Script is `Common` (`Zyyy`) and would otherwise be hijacked by Latin/Symbol
/// fallback fonts (`.SF NS`, `DejaVu Sans`) when a preceding `**bold**` or `*italic*`
/// `Span` splits the shaping run right before `（English）`.
#[inline]
#[must_use]
const fn is_cjk_fullwidth_punctuation(ch: char) -> bool {
    matches!(
        ch,
        '\u{3000}'..='\u{303F}'
            | '\u{FE10}'..='\u{FE1F}'
            | '\u{FE30}'..='\u{FE6F}'
            | '\u{FF01}'..='\u{FF60}'
    )
}

#[inline]
const fn is_cjk_ideograph_or_kana(ch: char) -> bool {
    matches!(
        ch,
        '\u{3040}'..='\u{30FF}'
            | '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{F900}'..='\u{FAFF}'
    )
}

fn is_pure_latin_sans_preset(family: &str) -> bool {
    let head = family
        .split(',')
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches(['"', '\'']);
    matches!(
        head.to_ascii_lowercase().as_str(),
        "" | "inter"
            | "system-ui"
            | "sans-serif"
            | "sf pro"
            | "sf pro text"
            | ".sf ns"
            | "helvetica"
            | "helvetica neue"
            | "arial"
            | "georgia"
            | "times new roman"
            | "segoe ui"
    )
}

/// Builds [`rune::SpanStyle`] family overrides for CJK fullwidth punctuation runs
/// outside monospace [`rune::Span`]s so style-run splits (such as `**智能体**（Agent）`)
/// never cause UAX #24 `Latn` script propagation to render `（` / `）` with `.SF NS`
/// or `DejaVu Sans` instead of the CJK font.
#[must_use]
pub(crate) fn cjk_punctuation_span_styles(
    text: &str,
    spans: &[rune::Span],
    user_sans_family: Option<&str>,
) -> Vec<rune::SpanStyle> {
    if text.is_ascii() {
        return Vec::new();
    }

    // Single fast scan to detect whether any fullwidth CJK punctuation or
    // CJK-context ambiguous punctuation exists before allocating anything.
    let mut has_cjk_context = false;
    let mut has_fullwidth_punct = false;
    let mut has_ambiguous_punct = false;
    for ch in text.chars() {
        if is_cjk_fullwidth_punctuation(ch) {
            has_fullwidth_punct = true;
        } else if is_cjk_ideograph_or_kana(ch) {
            has_cjk_context = true;
        } else if matches!(ch, '\u{2014}' | '\u{2026}' | '\u{2018}'..='\u{201D}') {
            has_ambiguous_punct = true;
        }
    }
    if !has_fullwidth_punct && !(has_cjk_context && has_ambiguous_punct) {
        return Vec::new();
    }

    let family_stack: std::borrow::Cow<'static, str> =
        match user_sans_family.map(str::trim).filter(|s| !s.is_empty()) {
            Some(custom) if !is_pure_latin_sans_preset(custom) => {
                std::borrow::Cow::Owned(format!("{custom}, {}", platform_cjk_sans_stack()))
            }
            _ => std::borrow::Cow::Borrowed(platform_cjk_sans_stack()),
        };

    // Fast path: check whether `spans` contains any mono spans, and whether
    // those mono spans are sorted by `start` so we can use an O(chars + spans)
    // monotonic cursor instead of scanning all spans per character.
    let mut has_mono = false;
    let mut mono_sorted = true;
    let mut prev_mono_start = 0u32;
    for s in spans {
        if s.mono {
            if has_mono && s.start < prev_mono_start {
                mono_sorted = false;
            }
            prev_mono_start = s.start;
            has_mono = true;
        }
    }

    let mut mono_cursor = 0usize;
    let mut out = Vec::new();
    let mut run_start: Option<usize> = None;
    let mut run_end: usize = 0;

    for (idx, ch) in text.char_indices() {
        let is_ambiguous_cjk_punct =
            has_cjk_context && matches!(ch, '\u{2014}' | '\u{2026}' | '\u{2018}'..='\u{201D}');
        let is_target_punct = is_cjk_fullwidth_punctuation(ch) || is_ambiguous_cjk_punct;
        let in_mono = if !is_target_punct || !has_mono {
            false
        } else if mono_sorted {
            let pos = idx as u32;
            while mono_cursor < spans.len()
                && (!spans[mono_cursor].mono || spans[mono_cursor].end <= pos)
            {
                mono_cursor += 1;
            }
            // Check from cursor forward while `s.start <= pos` (handles nested/overlapping mono spans).
            let mut hit = false;
            let mut j = mono_cursor;
            while j < spans.len() {
                let s = &spans[j];
                if s.mono {
                    if s.start > pos {
                        break;
                    }
                    if pos < s.end {
                        hit = true;
                        break;
                    }
                }
                j += 1;
            }
            hit
        } else {
            let pos = idx as u32;
            spans
                .iter()
                .any(|s| s.mono && pos >= s.start && pos < s.end)
        };

        if is_target_punct && !in_mono {
            let end = idx + ch.len_utf8();
            if run_start.is_none() {
                run_start = Some(idx);
            }
            run_end = end;
        } else if let Some(start) = run_start.take() {
            out.push(rune::SpanStyle::new(start, run_end).family(family_stack.as_ref()));
        }
    }
    if let Some(start) = run_start {
        out.push(rune::SpanStyle::new(start, run_end).family(family_stack.as_ref()));
    }
    out
}
