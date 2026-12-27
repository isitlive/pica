//! Scroll within the settings body while the query field keeps keyboard focus.
use super::{SETTINGS_BODY_KEY, SettingsPanel, TypographyField};
use crate::settings_sections::{SettingsSection, first_shortcut_key};

impl SettingsPanel {
    pub(crate) fn reveal_search_target(&self, tx: &mut rune::Tx) {
        let query = self.search_query().trim();
        let target = match self.effective_section() {
            Some(SettingsSection::Typography) => typography_target(query).map(|key| {
                if key.ends_with("-input") {
                    key.to_owned()
                } else {
                    format!("{key}-item")
                }
            }),
            Some(SettingsSection::Keybindings) if !query.is_empty() => first_shortcut_key(self),
            _ => None,
        };
        if let Some(key) = target {
            tx.scroll_center_in(SETTINGS_BODY_KEY, key);
        } else {
            tx.scroll_to_instant(SETTINGS_BODY_KEY, 0., 0.);
        }
    }
}

pub(crate) fn typography_target(query: &str) -> Option<&'static str> {
    let query = query.trim().to_ascii_lowercase();
    if query.is_empty() {
        return None;
    }
    let matches = |terms: &str| query.split_whitespace().all(|word| terms.contains(word));
    if matches("code font family monospace mono 代码字体 等宽字体")
        && ["mono", "code", "代码", "等宽"]
            .iter()
            .any(|term| query.contains(term))
    {
        return Some("settings-mono-font-family-input");
    }
    if matches("body font family families typeface 字体族 正文字体") {
        return Some("settings-font-family-input");
    }
    TypographyField::ALL
        .into_iter()
        .find(|field| {
            let aliases = match field {
                TypographyField::FontSize => "body font size 正文字号 字体大小",
                TypographyField::LineHeight => "line height 行高",
                TypographyField::ParagraphSpacing => "paragraph spacing 段落间距",
                TypographyField::LeafSpacing => "wrapped-line leaf spacing 块内换行间距",
                TypographyField::LetterSpacing => "letter spacing 字间距 字距",
                TypographyField::PageMargin => "page side margin 页面左右边距 页边距",
                TypographyField::MaxLineWidth => "max reading line width 正文最大宽度 行宽",
            };
            matches(aliases)
        })
        .map(TypographyField::key)
}
