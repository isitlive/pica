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
    let family_stack = match user_sans_family.map(str::trim).filter(|s| !s.is_empty()) {
        Some(custom) if !is_pure_latin_sans_preset(custom) => {
            format!("{custom}, {}", platform_cjk_sans_stack())
        }
        _ => platform_cjk_sans_stack().to_owned(),
    };
    let in_mono = |byte_idx: usize| -> bool {
        let idx = byte_idx as u32;
        spans
            .iter()
            .any(|s| s.mono && idx >= s.start && idx < s.end)
    };

    let has_cjk_context = text.chars().any(is_cjk_ideograph_or_kana);
    let mut out = Vec::new();
    let mut run_start: Option<usize> = None;
    let mut run_end: usize = 0;

    for (idx, ch) in text.char_indices() {
        let is_ambiguous_cjk_punct =
            has_cjk_context && matches!(ch, '\u{2014}' | '\u{2026}' | '\u{2018}'..='\u{201D}');
        if (is_cjk_fullwidth_punctuation(ch) || is_ambiguous_cjk_punct) && !in_mono(idx) {
            let end = idx + ch.len_utf8();
            if run_start.is_none() {
                run_start = Some(idx);
            }
            run_end = end;
        } else if let Some(start) = run_start.take() {
            out.push(rune::SpanStyle::new(start, run_end).family(family_stack.as_str()));
        }
    }
    if let Some(start) = run_start {
        out.push(rune::SpanStyle::new(start, run_end).family(family_stack.as_str()));
    }
    out
}
