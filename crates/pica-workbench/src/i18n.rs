//! Shared interface localization over the single language pack
//! (`crates/pica-workbench/locales/ui.yml`, see `docs/architecture.zh-CN.md` §6).
//!
//! `build.rs` compiles `locales/ui.yml` into a static `match` table, and an
//! atomic process-global locale keeps every UI host in sync with zero lock
//! contention. Core crates emit [`DiagnosticCode`] and structured arguments;
//! this module formats them for display.

use std::sync::atomic::{AtomicU8, Ordering};

use pica_markdown::{CodeAction, Diagnostic, DiagnosticCode};
use pica_settings::Language;

mod generated {
    include!(concat!(env!("OUT_DIR"), "/i18n_generated.rs"));
}

/// English, the fallback for every missing key.
pub const ENGLISH: &str = "en";
/// Simplified Chinese.
pub const SIMPLIFIED_CHINESE: &str = "zh-CN";
/// Every locale the interface ships.
pub const LOCALES: [&str; 2] = [ENGLISH, SIMPLIFIED_CHINESE];

const LOCALE_EN: u8 = 0;
const LOCALE_ZH_CN: u8 = 1;
static ACTIVE_LOCALE: AtomicU8 = AtomicU8::new(LOCALE_EN);

/// Platform primary modifier name used to expand `%{mod}` placeholders.
pub const PRIMARY_MODIFIER_LABEL: &str = if cfg!(target_os = "macos") {
    "Cmd"
} else {
    "Ctrl"
};

/// Resolves `language` against the operating system's preferred languages.
#[must_use]
pub fn resolve(language: Language, preferred: &[String]) -> &'static str {
    match language {
        Language::English => ENGLISH,
        Language::SimplifiedChinese => SIMPLIFIED_CHINESE,
        Language::System => preferred
            .iter()
            .find_map(|tag| {
                let tag = tag.replace('_', "-").to_ascii_lowercase();
                if tag == "zh" || tag.starts_with("zh-") {
                    Some(SIMPLIFIED_CHINESE)
                } else if tag == "en" || tag.starts_with("en-") {
                    Some(ENGLISH)
                } else {
                    None
                }
            })
            .unwrap_or(ENGLISH),
    }
}

/// Reads the operating system's preferred languages.
#[must_use]
pub fn system_locales() -> Vec<String> {
    sys_locale::get_locales().collect()
}

/// Applies `language` using the operating system's preferred languages and
/// returns the active locale tag.
pub fn install(language: Language) -> &'static str {
    let preferred = system_locales();
    install_with(language, &preferred)
}

/// Applies `language` using explicit preferred languages (for deterministic tests).
pub fn install_with(language: Language, preferred: &[String]) -> &'static str {
    set_locale(resolve(language, preferred))
}

/// Switches the process-global active locale to `tag`.
pub fn set_locale(tag: &'static str) -> &'static str {
    let code = if tag == SIMPLIFIED_CHINESE {
        LOCALE_ZH_CN
    } else {
        LOCALE_EN
    };
    ACTIVE_LOCALE.store(code, Ordering::Release);
    tag
}

/// Returns the currently active process-global locale tag.
#[must_use]
pub fn current_locale() -> &'static str {
    match ACTIVE_LOCALE.load(Ordering::Acquire) {
        LOCALE_ZH_CN => SIMPLIFIED_CHINESE,
        _ => ENGLISH,
    }
}

fn lookup_active(key: &str) -> Option<&'static str> {
    let active = current_locale();
    generated::lookup(active, key).or_else(|| {
        if active == ENGLISH {
            None
        } else {
            generated::lookup(ENGLISH, key)
        }
    })
}

/// The label of a [`Language`] option, written in its own language.
#[must_use]
pub fn language_label(language: Language) -> String {
    match language {
        Language::System => tr("settings.language_system"),
        Language::English => tr("settings.language_english"),
        Language::SimplifiedChinese => tr("settings.language_chinese"),
    }
}

/// The stored value of a [`Language`] option, as written in settings.
#[must_use]
pub fn language_value(language: Language) -> &'static str {
    match language {
        Language::System => "system",
        Language::English => "en",
        Language::SimplifiedChinese => "zh-CN",
    }
}

/// Parses a stored language value; `None` for anything unknown.
#[must_use]
pub fn language_from_value(value: &str) -> Option<Language> {
    match value {
        "system" => Some(Language::System),
        "en" => Some(Language::English),
        "zh-CN" => Some(Language::SimplifiedChinese),
        _ => None,
    }
}

/// Localized text for `key` with `%{name}` substitution and `%{mod}` expansion.
#[must_use]
pub fn text(key: &str, args: &[(String, String)], fallback: &str) -> String {
    let Some(template) = lookup_active(key) else {
        return fallback.to_owned();
    };
    fill(template, args)
}

/// Localized text for a fixed key with `%{mod}` expansion.
#[must_use]
pub fn tr(key: &str) -> String {
    let template = lookup_active(key).unwrap_or(key);
    if template.contains("%{mod}") {
        template.replace("%{mod}", PRIMARY_MODIFIER_LABEL)
    } else {
        template.to_owned()
    }
}

/// Substitutes `%{name}` arguments and `%{mod}` into `template`.
#[must_use]
pub fn fill(template: &str, args: &[(String, String)]) -> String {
    if !template.contains("%{") {
        return template.to_owned();
    }
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find("%{") {
        out.push_str(&rest[..open]);
        let after_open = &rest[open + 2..];
        let Some(close) = after_open.find('}') else {
            out.push_str(&rest[open..]);
            return out;
        };
        let name = &after_open[..close];
        if let Some(value) = arg(args, name) {
            if value.contains("%{mod}") {
                out.push_str(&value.replace("%{mod}", PRIMARY_MODIFIER_LABEL));
            } else {
                out.push_str(value);
            }
        } else if name == "mod" {
            out.push_str(PRIMARY_MODIFIER_LABEL);
        } else {
            out.push_str(&rest[open..open + 2 + close + 1]);
        }
        rest = &after_open[close + 1..];
    }
    out.push_str(rest);
    out
}

fn arg<'a>(args: &'a [(String, String)], name: &str) -> Option<&'a str> {
    args.iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

/// Localized diagnostic message built from a core [`Diagnostic`].
#[must_use]
pub fn diagnostic_message(diagnostic: &Diagnostic) -> String {
    let code = diagnostic.code.as_str();
    let key = match diagnostic.code {
        DiagnosticCode::Vmd008
        | DiagnosticCode::Vmd009
        | DiagnosticCode::Vmd102
        | DiagnosticCode::Vmd103
        | DiagnosticCode::Vmd105
        | DiagnosticCode::Vmd106
        | DiagnosticCode::Vmd203
        | DiagnosticCode::Vmd204 => {
            let variant = arg(&diagnostic.args, "kind")
                .or_else(|| arg(&diagnostic.args, "issue"))
                .unwrap_or_default();
            format!("diagnostics.{code}.{variant}")
        }
        _ => format!("diagnostics.{code}"),
    };
    text(&key, &diagnostic.args, &diagnostic.fallback_message)
}

/// Localized title of a suggested [`CodeAction`].
#[must_use]
pub fn fix_title(diagnostic: &Diagnostic, action: &CodeAction) -> String {
    let key = format!("fixes.{}", action.kind.as_str());
    text(&key, &diagnostic.args, &action.fallback_title)
}

/// Looks up a translation for `locale` and `key` directly from the embedded pack.
#[must_use]
pub fn try_translate(locale: &str, key: &str) -> Option<String> {
    generated::lookup(locale, key).map(str::to_owned)
}

/// Lists every translation key available for `locale`.
#[must_use]
pub fn keys_for_locale(locale: &str) -> Vec<String> {
    generated::locale_keys(locale)
        .iter()
        .map(|key| (*key).to_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn system(tags: &[&str]) -> Vec<String> {
        tags.iter().map(|tag| (*tag).to_owned()).collect()
    }

    #[test]
    fn resolves_explicit_and_system_locales() {
        assert_eq!(resolve(Language::English, &system(&["zh-CN"])), ENGLISH);
        assert_eq!(
            resolve(Language::SimplifiedChinese, &system(&["en-US"])),
            SIMPLIFIED_CHINESE
        );
        assert_eq!(
            resolve(Language::System, &system(&["zh_TW"])),
            SIMPLIFIED_CHINESE
        );
        assert_eq!(
            resolve(Language::System, &system(&["ja-JP", "zh-CN"])),
            SIMPLIFIED_CHINESE
        );
        assert_eq!(resolve(Language::System, &system(&["de-DE"])), ENGLISH);
    }

    #[test]
    fn language_values_round_trip() {
        for language in [
            Language::System,
            Language::English,
            Language::SimplifiedChinese,
        ] {
            assert_eq!(
                language_from_value(language_value(language)),
                Some(language)
            );
        }
        assert_eq!(language_from_value("fr"), None);
    }

    #[test]
    fn shared_pack_has_matching_keys_and_cjk_substitution() {
        let en = keys_for_locale(ENGLISH);
        let zh = keys_for_locale(SIMPLIFIED_CHINESE);
        assert!(en.len() > 100);
        assert_eq!(en.len(), zh.len());
        assert_eq!(
            fill(
                "%{name} — %{folder}",
                &[
                    ("name".to_owned(), "周记 🙂.md".to_owned()),
                    ("folder".to_owned(), "笔记".to_owned()),
                ]
            ),
            "周记 🙂.md — 笔记"
        );
        assert_eq!(
            fill("Press %{mod}+S", &[]),
            format!("Press {PRIMARY_MODIFIER_LABEL}+S")
        );
        assert_eq!(fill("Keep %{unknown}", &[]), "Keep %{unknown}");
        assert_eq!(text("no.such.key", &[], "fallback text"), "fallback text");
    }
}
