//! Native pure-Rust Typst `.typ` writer directly from the Pandoc JSON AST.
//!
//! Strictly offline: refuses any `RawBlock`/`RawInline` with format `typst`,
//! never emits `@preview` or `#import`, and embeds Pica's bundled
//! `template.typst` when `standalone` is set (including Stage-1 of PDF export).

use std::fmt::Write as _;

use serde_json::Value;

use crate::ast::node::tag_of;
use crate::error::ExportError;
use crate::pandoc::{ExportRequest, refuse_raw_typst};
use crate::runtime::ReadyRuntime;

use super::{lookup_meta, meta_string_list, parse_attr, validate_metadata};

/// Pica's offline Typst page and editorial typography template.
const EMBEDDED_TEMPLATE: &str =
    include_str!("../../../../export-runtime/templates/pandoc-data/templates/template.typst");

struct TypstWriter {
    out: String,
}

pub(crate) fn render(
    runtime: &ReadyRuntime,
    request: &ExportRequest<'_>,
    standalone: bool,
) -> Result<String, ExportError> {
    validate_metadata(request)?;
    refuse_raw_typst(request.document.as_value())?;

    let doc = request.document.as_value();
    let blocks = doc
        .get("blocks")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let mut writer = TypstWriter {
        out: String::with_capacity(if standalone { 16 * 1024 } else { 4096 }),
    };

    if standalone {
        let runtime_template = runtime.root().join("pandoc-data/templates/template.typst");
        let template_src = std::fs::read_to_string(&runtime_template).ok();
        let template = template_src.as_deref().unwrap_or(EMBEDDED_TEMPLATE);
        writer.out.push_str(template);
        if !template.ends_with('\n') {
            writer.out.push('\n');
        }
        writer.out.push('\n');
        writer.write_conf_show(request);
    }

    writer.write_blocks(blocks);
    if !writer.out.is_empty() && !writer.out.ends_with('\n') {
        writer.out.push('\n');
    }
    Ok(writer.out)
}

impl TypstWriter {
    fn write_conf_show(&mut self, request: &ExportRequest<'_>) {
        self.out.push_str("#show: doc => conf(\n");
        if let Some(title) = lookup_meta(request, "title")
            && !title.is_empty()
        {
            self.out.push_str("  title: [");
            push_typst_escaped(&mut self.out, &title);
            self.out.push_str("],\n");
        }
        if let Some(subtitle) = lookup_meta(request, "subtitle")
            && !subtitle.is_empty()
        {
            self.out.push_str("  subtitle: [");
            push_typst_escaped(&mut self.out, &subtitle);
            self.out.push_str("],\n");
        }
        if let Some(authors) = request
            .document
            .as_value()
            .pointer("/meta/author")
            .or_else(|| request.document.as_value().pointer("/meta/authors"))
        {
            let list = meta_string_list(authors);
            if !list.is_empty() {
                self.out.push_str("  authors: (\n");
                for name in list {
                    self.out.push_str("    (name: [");
                    push_typst_escaped(&mut self.out, &name);
                    self.out.push_str("]),\n");
                }
                self.out.push_str("  ),\n");
            }
        }
        if let Some(date) = lookup_meta(request, "date")
            && !date.is_empty()
        {
            self.out.push_str("  date: [");
            push_typst_escaped(&mut self.out, &date);
            self.out.push_str("],\n");
        }
        if let Some(abstract_text) = lookup_meta(request, "abstract")
            && !abstract_text.is_empty()
        {
            self.out.push_str("  abstract: [");
            push_typst_escaped(&mut self.out, &abstract_text);
            self.out.push_str("],\n");
        }
        if let Some(lang) = lookup_meta(request, "lang")
            && !lang.is_empty()
        {
            let _ = writeln!(&mut self.out, "  lang: {},", typst_string(&lang));
        }
        self.out.push_str("  doc,\n)\n\n");
    }

    fn write_blocks(&mut self, blocks: &[Value]) {
        for (idx, block) in blocks.iter().enumerate() {
            if idx > 0 && !self.out.ends_with("\n\n") {
                if !self.out.ends_with('\n') {
                    self.out.push('\n');
                }
                self.out.push('\n');
            }
            self.write_block(block);
        }
    }

    fn write_block(&mut self, block: &Value) {
        match tag_of(block) {
            Some("Para" | "Plain") => {
                let Some(inlines) = block.get("c").and_then(Value::as_array) else {
                    return;
                };
                if let [only] = inlines.as_slice()
                    && tag_of(only) == Some("Image")
                {
                    self.write_figure_image(only);
                    self.out.push('\n');
                    return;
                }
                self.write_inlines(inlines);
                self.out.push('\n');
            }
            Some("Header") => {
                let Some(c) = block.get("c").and_then(Value::as_array) else {
                    return;
                };
                let level = c.first().and_then(Value::as_u64).unwrap_or(1).clamp(1, 6) as usize;
                let attr = c.get(1).map(parse_attr);
                for _ in 0..level {
                    self.out.push('=');
                }
                self.out.push(' ');
                if let Some(inlines) = c.get(2).and_then(Value::as_array) {
                    self.write_inlines(inlines);
                }
                if let Some(attr) = attr
                    && is_valid_typst_label(attr.id)
                {
                    let _ = write!(&mut self.out, " <{}>", attr.id);
                }
                self.out.push('\n');
            }
            Some("BlockQuote") => {
                self.out.push_str("#quote(block: true)[\n");
                if let Some(inner) = block.get("c").and_then(Value::as_array) {
                    self.write_blocks(inner);
                }
                self.out.push_str("]\n");
            }
            Some("BulletList") => {
                if let Some(items) = block.get("c").and_then(Value::as_array) {
                    self.out.push_str("#list(\n");
                    for item in items {
                        self.out.push_str("  [\n");
                        if let Some(blocks) = item.as_array() {
                            self.write_blocks(blocks);
                        }
                        self.out.push_str("  ],\n");
                    }
                    self.out.push_str(")\n");
                }
            }
            Some("OrderedList") => {
                let Some(c) = block.get("c").and_then(Value::as_array) else {
                    return;
                };
                let start = c
                    .first()
                    .and_then(Value::as_array)
                    .and_then(|a| a.first())
                    .and_then(Value::as_u64)
                    .unwrap_or(1);
                let _ = writeln!(&mut self.out, "#enum(start: {start},");
                if let Some(items) = c.get(1).and_then(Value::as_array) {
                    for item in items {
                        self.out.push_str("  [\n");
                        if let Some(blocks) = item.as_array() {
                            self.write_blocks(blocks);
                        }
                        self.out.push_str("  ],\n");
                    }
                }
                self.out.push_str(")\n");
            }
            Some("CodeBlock") => {
                let Some(c) = block.get("c").and_then(Value::as_array) else {
                    return;
                };
                let attr = c.first().map(parse_attr);
                let lang = attr
                    .as_ref()
                    .and_then(|a| a.classes.first().copied())
                    .unwrap_or("");
                let code = c.get(1).and_then(Value::as_str).unwrap_or("");
                if lang.is_empty() {
                    let _ = writeln!(&mut self.out, "#raw({}, block: true)", typst_string(code));
                } else {
                    let _ = writeln!(
                        &mut self.out,
                        "#raw({}, block: true, lang: {})",
                        typst_string(code),
                        typst_string(lang)
                    );
                }
            }
            Some("HorizontalRule") => {
                self.out.push_str("#line(length: 100%)\n");
            }
            Some("Div") => {
                if let Some(inner) = block.pointer("/c/1").and_then(Value::as_array) {
                    self.write_blocks(inner);
                }
            }
            Some("Table") => {
                self.write_table(block);
            }
            // RawBlock("typst") is rejected upfront; RawBlock("html") is ignored in Typst.
            _ => {}
        }
    }

    fn write_table(&mut self, table: &Value) {
        let Some(c) = table.get("c").and_then(Value::as_array) else {
            return;
        };
        let colspecs = c.get(2).and_then(Value::as_array);
        let aligns: Vec<&str> = colspecs
            .map(|specs| {
                specs
                    .iter()
                    .map(|spec| {
                        match spec
                            .as_array()
                            .and_then(|pair| pair.first())
                            .and_then(tag_of)
                        {
                            Some("AlignLeft") => "left",
                            Some("AlignRight") => "right",
                            Some("AlignCenter") => "center",
                            _ => "auto",
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        let cols = aligns.len().max(1);
        let _ = writeln!(&mut self.out, "#table(");
        let _ = writeln!(&mut self.out, "  columns: {cols},");
        if !aligns.is_empty() {
            let _ = writeln!(&mut self.out, "  align: ({},),", aligns.join(", "));
        }

        if let Some(head_rows) = c
            .get(3)
            .and_then(Value::as_array)
            .and_then(|h| h.get(1))
            .and_then(Value::as_array)
            && !head_rows.is_empty()
        {
            self.out.push_str("  table.header(\n");
            for row in head_rows {
                self.write_table_cells(row);
            }
            self.out.push_str("  ),\n");
        }

        if let Some(bodies) = c.get(4).and_then(Value::as_array) {
            for body in bodies {
                if let Some(rows) = body
                    .as_array()
                    .and_then(|b| b.get(3))
                    .and_then(Value::as_array)
                {
                    for row in rows {
                        self.write_table_cells(row);
                    }
                }
            }
        }
        self.out.push_str(")\n");
    }

    fn write_table_cells(&mut self, row: &Value) {
        let Some(cells) = row
            .as_array()
            .and_then(|r| r.get(1))
            .and_then(Value::as_array)
        else {
            return;
        };
        for cell in cells {
            self.out.push_str("    [");
            if let Some(blocks) = cell
                .as_array()
                .and_then(|c| c.get(4))
                .and_then(Value::as_array)
            {
                self.write_blocks(blocks);
            }
            self.out.push_str("],\n");
        }
    }

    fn write_figure_image(&mut self, image: &Value) {
        let Some(c) = image.get("c").and_then(Value::as_array) else {
            return;
        };
        let url = c
            .get(2)
            .and_then(|t| t.get(0))
            .and_then(Value::as_str)
            .unwrap_or("");
        if url.is_empty() {
            return;
        }
        let attr = c.first().map(parse_attr);
        let width = attr.as_ref().and_then(extract_typst_width);
        self.out.push_str("#figure(image(");
        self.out.push_str(&typst_string(url));
        if let Some(w) = width {
            let _ = write!(&mut self.out, ", width: {w}");
        }
        self.out.push_str("))");
    }

    fn write_inlines(&mut self, inlines: &[Value]) {
        for inline in inlines {
            match tag_of(inline) {
                Some("Str") => {
                    if let Some(s) = inline.get("c").and_then(Value::as_str) {
                        push_typst_escaped(&mut self.out, s);
                    }
                }
                Some("Space") => self.out.push(' '),
                Some("SoftBreak") => self.out.push('\n'),
                Some("LineBreak") => self.out.push_str(" \\\n"),
                Some("Emph") => self.wrap_func("emph", inline),
                Some("Strong") => self.wrap_func("strong", inline),
                Some("Strikeout") => self.wrap_func("strike", inline),
                Some("Superscript") => self.wrap_func("super", inline),
                Some("Subscript") => self.wrap_func("sub", inline),
                Some("Code") => {
                    let code = inline.pointer("/c/1").and_then(Value::as_str).unwrap_or("");
                    let _ = write!(&mut self.out, "#raw({})", typst_string(code));
                }
                Some("Math") => {
                    let display = inline.pointer("/c/0").and_then(tag_of) == Some("DisplayMath");
                    let tex = inline.pointer("/c/1").and_then(Value::as_str).unwrap_or("");
                    let converted = tex_to_typst_math(tex);
                    if display {
                        let _ = write!(&mut self.out, "$ {converted} $");
                    } else {
                        let _ = write!(&mut self.out, "${converted}$");
                    }
                }
                Some("Link") => {
                    let url = inline
                        .pointer("/c/2/0")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if let Some(anchor) = url.strip_prefix('#')
                        && is_valid_typst_label(anchor)
                    {
                        let _ = write!(&mut self.out, "#link(<{anchor}>)[");
                    } else if !url.is_empty() {
                        let _ = write!(&mut self.out, "#link({})[", typst_string(url));
                    } else {
                        self.out.push('[');
                    }
                    if let Some(children) = inline.pointer("/c/1").and_then(Value::as_array) {
                        self.write_inlines(children);
                    }
                    self.out.push(']');
                }
                Some("Image") => {
                    let url = inline
                        .pointer("/c/2/0")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if !url.is_empty() {
                        let attr = inline.pointer("/c/0").map(parse_attr);
                        let width = attr.as_ref().and_then(extract_typst_width);
                        self.out.push_str("#box(image(");
                        self.out.push_str(&typst_string(url));
                        if let Some(w) = width {
                            let _ = write!(&mut self.out, ", width: {w}");
                        }
                        self.out.push_str("))");
                    }
                }
                Some("Span") => {
                    let attr = inline.pointer("/c/0").map(parse_attr);
                    let is_mark = attr.as_ref().is_some_and(|a| a.classes.contains(&"mark"));
                    if is_mark {
                        self.out.push_str("#highlight[");
                        if let Some(children) = inline.pointer("/c/1").and_then(Value::as_array) {
                            self.write_inlines(children);
                        }
                        self.out.push(']');
                    } else if let Some(children) = inline.pointer("/c/1").and_then(Value::as_array)
                    {
                        self.write_inlines(children);
                    }
                }
                Some("Note") => {
                    self.out.push_str("#footnote[");
                    if let Some(blocks) = inline.get("c").and_then(Value::as_array) {
                        self.write_blocks(blocks);
                    }
                    self.out.push(']');
                }
                _ => {}
            }
        }
    }

    fn wrap_func(&mut self, func: &str, inline: &Value) {
        let _ = write!(&mut self.out, "#{func}[");
        if let Some(children) = inline.get("c").and_then(Value::as_array) {
            self.write_inlines(children);
        }
        self.out.push(']');
    }
}

fn push_typst_escaped(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '\\' | '#' | '*' | '_' | '`' | '$' | '<' | '>' | '@' | '[' | ']' | '~' | '/' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
}

fn typst_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

fn is_valid_typst_label(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
}

fn extract_typst_width(attr: &super::AttrRef<'_>) -> Option<String> {
    let raw = attr
        .pairs
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("width"))?
        .1
        .trim();
    if raw.is_empty() {
        return None;
    }
    // Accept plain percentages or lengths like `50%`, `120pt`, `10cm`, `4in`, `300px` -> `pt`.
    if let Some(num) = raw.strip_suffix("px")
        && num.parse::<f64>().is_ok()
    {
        return Some(format!("{num}pt"));
    }
    if (raw.ends_with('%')
        || raw.ends_with("pt")
        || raw.ends_with("cm")
        || raw.ends_with("mm")
        || raw.ends_with("in")
        || raw.ends_with("em"))
        && raw
            .trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%')
            .parse::<f64>()
            .is_ok()
    {
        return Some(raw.to_owned());
    }
    None
}

/// Converts common LaTeX math syntax into safe Typst math syntax.
fn tex_to_typst_math(tex: &str) -> String {
    let mut out = String::with_capacity(tex.len() + 16);
    let chars: Vec<char> = tex.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '\\' => {
                convert_tex_command(&chars, &mut i, &mut out);
            }
            '{' => {
                let inner = read_tex_group(&chars, &mut i);
                let _ = write!(&mut out, "({})", tex_to_typst_math(&inner).trim());
            }
            '^' | '_' => {
                out.push(chars[i]);
                i += 1;
                while i < chars.len() && chars[i].is_whitespace() {
                    i += 1;
                }
                if i < chars.len() {
                    match chars[i] {
                        '{' => {
                            let inner = read_tex_group(&chars, &mut i);
                            let _ = write!(&mut out, "({})", tex_to_typst_math(&inner).trim());
                        }
                        '\\' => {
                            let mut cmd_out = String::new();
                            convert_tex_command(&chars, &mut i, &mut cmd_out);
                            let trimmed = cmd_out.trim();
                            if !trimmed.is_empty() {
                                let _ = write!(&mut out, "({trimmed})");
                            }
                        }
                        ch if ch.is_ascii_alphanumeric() => {
                            out.push(ch);
                            i += 1;
                            if chars.get(i).is_some_and(char::is_ascii_alphabetic) {
                                out.push(' ');
                            }
                        }
                        '$' => {
                            out.push_str("(\\$)");
                            i += 1;
                        }
                        '#' => {
                            out.push_str("(\\#)");
                            i += 1;
                        }
                        '"' => {
                            out.push_str("(\\\")");
                            i += 1;
                        }
                        ch => {
                            let _ = write!(&mut out, "({ch})");
                            i += 1;
                        }
                    }
                }
            }
            '$' => {
                out.push_str("\\$");
                i += 1;
            }
            '#' => {
                out.push_str("\\#");
                i += 1;
            }
            '"' => {
                out.push_str("\\\"");
                i += 1;
            }
            ch if ch.is_ascii_alphabetic() => {
                if out.ends_with(|c: char| c.is_ascii_alphabetic()) {
                    out.push(' ');
                }
                let start = i;
                while i < chars.len() && chars[i].is_ascii_alphabetic() {
                    if i > start {
                        out.push(' ');
                    }
                    out.push(chars[i]);
                    i += 1;
                }
            }
            ch => {
                out.push(ch);
                i += 1;
            }
        }
    }
    out
}

fn push_math_symbol(out: &mut String, sym: &str, next: Option<char>) {
    if !out.is_empty()
        && !out.ends_with(|c: char| c.is_whitespace() || matches!(c, '(' | '[' | '^' | '_' | '/'))
    {
        out.push(' ');
    }
    out.push_str(sym);
    if let Some(ch) = next
        && !ch.is_whitespace()
        && !matches!(ch, '^' | '_' | ')' | ']' | '}' | '\'' | ',' | '.' | ';')
    {
        out.push(' ');
    }
}

fn convert_tex_command(chars: &[char], i: &mut usize, out: &mut String) {
    debug_assert_eq!(chars[*i], '\\');
    *i += 1;
    let start = *i;
    while *i < chars.len() && chars[*i].is_ascii_alphabetic() {
        *i += 1;
    }
    if *i == start {
        if *i < chars.len() {
            match chars[*i] {
                '{' | '}' | '$' | '_' | '#' => {
                    out.push('\\');
                    out.push(chars[*i]);
                }
                '%' => out.push('%'),
                '|' => push_math_symbol(out, "||", chars.get(*i + 1).copied()),
                '\\' => out.push_str(" \\ "),
                ',' | ';' | ':' | '!' | ' ' => {
                    if !out.ends_with(' ') {
                        out.push(' ');
                    }
                }
                other => {
                    out.push_str(&typst_string(&other.to_string()));
                }
            }
            *i += 1;
        }
        return;
    }
    let cmd: String = chars[start..*i].iter().collect();
    match cmd.as_str() {
        "frac" | "dfrac" | "tfrac" => {
            let num = read_tex_group(chars, i);
            let den = read_tex_group(chars, i);
            let _ = write!(
                out,
                "({})/({})",
                tex_to_typst_math(&num).trim(),
                tex_to_typst_math(&den).trim()
            );
        }
        "sqrt" => {
            let index = read_tex_bracket_opt(chars, i);
            let inner = read_tex_group(chars, i);
            if let Some(n) = index {
                let _ = write!(
                    out,
                    "root({}, {})",
                    tex_to_typst_math(&n).trim(),
                    tex_to_typst_math(&inner).trim()
                );
            } else {
                let _ = write!(out, "sqrt({})", tex_to_typst_math(&inner).trim());
            }
        }
        "text" | "mathrm" | "operatorname" => {
            let inner = read_tex_group(chars, i);
            out.push_str(&typst_string(&inner));
        }
        "mathbb" => {
            let inner = read_tex_group(chars, i);
            let _ = write!(out, "bb({})", tex_to_typst_math(&inner).trim());
        }
        "mathcal" => {
            let inner = read_tex_group(chars, i);
            let _ = write!(out, "cal({})", tex_to_typst_math(&inner).trim());
        }
        "mathbf" | "boldsymbol" | "bm" => {
            let inner = read_tex_group(chars, i);
            let _ = write!(out, "bold({})", tex_to_typst_math(&inner).trim());
        }
        "mathit" => {
            let inner = read_tex_group(chars, i);
            let _ = write!(out, "italic({})", tex_to_typst_math(&inner).trim());
        }
        "mathsf" => {
            let inner = read_tex_group(chars, i);
            let _ = write!(out, "sans({})", tex_to_typst_math(&inner).trim());
        }
        "mathtt" => {
            let inner = read_tex_group(chars, i);
            let _ = write!(out, "mono({})", tex_to_typst_math(&inner).trim());
        }
        "mathfrak" => {
            let inner = read_tex_group(chars, i);
            let _ = write!(out, "frak({})", tex_to_typst_math(&inner).trim());
        }
        "vec" => {
            let inner = read_tex_group(chars, i);
            let _ = write!(out, "arrow({})", tex_to_typst_math(&inner).trim());
        }
        "hat" | "widehat" => {
            let inner = read_tex_group(chars, i);
            let _ = write!(out, "hat({})", tex_to_typst_math(&inner).trim());
        }
        "bar" => {
            let inner = read_tex_group(chars, i);
            let _ = write!(out, "macron({})", tex_to_typst_math(&inner).trim());
        }
        "overline" => {
            let inner = read_tex_group(chars, i);
            let _ = write!(out, "overline({})", tex_to_typst_math(&inner).trim());
        }
        "underline" => {
            let inner = read_tex_group(chars, i);
            let _ = write!(out, "underline({})", tex_to_typst_math(&inner).trim());
        }
        "tilde" | "widetilde" => {
            let inner = read_tex_group(chars, i);
            let _ = write!(out, "tilde({})", tex_to_typst_math(&inner).trim());
        }
        "dot" => {
            let inner = read_tex_group(chars, i);
            let _ = write!(out, "dot({})", tex_to_typst_math(&inner).trim());
        }
        "ddot" => {
            let inner = read_tex_group(chars, i);
            let _ = write!(out, "dot.double({})", tex_to_typst_math(&inner).trim());
        }
        "left" | "right" => {
            let saved = *i;
            while *i < chars.len() && chars[*i].is_whitespace() {
                *i += 1;
            }
            if *i < chars.len() && chars[*i] == '.' {
                *i += 1;
            } else {
                *i = saved;
            }
        }
        other => {
            let next = chars.get(*i).copied();
            if let Some(mapped) = map_tex_symbol(other) {
                push_math_symbol(out, mapped, next);
            } else {
                out.push_str(&typst_string(other));
            }
        }
    }
}

fn map_tex_symbol(cmd: &str) -> Option<&'static str> {
    match cmd {
        "quad" => Some("quad"),
        "qquad" => Some("wide"),
        "dots" | "ldots" => Some("dots.h"),
        "cdots" => Some("dots.c"),
        "vdots" => Some("dots.v"),
        "ddots" => Some("dots.down"),
        "times" => Some("times"),
        "div" => Some("div"),
        "cdot" => Some("dot"),
        "circ" => Some("compose"),
        "bullet" => Some("bullet"),
        "star" => Some("star"),
        "ast" => Some("ast"),
        "pm" => Some("plus.minus"),
        "mp" => Some("minus.plus"),
        "le" | "leq" => Some("<="),
        "ge" | "geq" => Some(">="),
        "ne" | "neq" => Some("!="),
        "approx" => Some("approx"),
        "equiv" => Some("equiv"),
        "propto" => Some("prop"),
        "sim" => Some("tilde.op"),
        "simeq" => Some("tilde.eq"),
        "cong" => Some("tilde.equiv"),
        "perp" => Some("perp"),
        "parallel" => Some("parallel"),
        "infty" => Some("infinity"),
        "sum" => Some("sum"),
        "prod" => Some("product"),
        "int" => Some("integral"),
        "partial" => Some("diff"),
        "nabla" => Some("nabla"),
        "to" | "rightarrow" => Some("->"),
        "leftarrow" => Some("<-"),
        "mapsto" => Some("|->"),
        "Rightarrow" | "implies" => Some("=>"),
        "Leftarrow" | "impliedby" => Some("<="),
        "iff" | "Leftrightarrow" => Some("<=>"),
        "in" => Some("in"),
        "notin" => Some("in.not"),
        "subset" => Some("subset"),
        "subseteq" => Some("subset.eq"),
        "supset" => Some("supset"),
        "supseteq" => Some("supset.eq"),
        "cup" => Some("union"),
        "cap" => Some("sect"),
        "setminus" => Some("without"),
        "emptyset" | "varnothing" => Some("emptyset"),
        "forall" => Some("forall"),
        "exists" => Some("exists"),
        "land" | "wedge" => Some("and"),
        "lor" | "vee" => Some("or"),
        "neg" | "lnot" => Some("not"),
        "langle" => Some("chevron.l"),
        "rangle" => Some("chevron.r"),
        "lfloor" => Some("floor.l"),
        "rfloor" => Some("floor.r"),
        "lceil" => Some("ceil.l"),
        "rceil" => Some("ceil.r"),
        "Vert" => Some("||"),
        "varepsilon" => Some("epsilon"),
        "varphi" => Some("phi.alt"),
        "vartheta" => Some("theta.alt"),
        "varrho" => Some("rho.alt"),
        "varsigma" => Some("sigma.alt"),
        "ell" => Some("ell"),
        "hbar" => Some("planck.reduce"),
        "Re" => Some("Re"),
        "Im" => Some("Im"),
        "alpha" => Some("alpha"),
        "beta" => Some("beta"),
        "gamma" => Some("gamma"),
        "delta" => Some("delta"),
        "epsilon" => Some("epsilon"),
        "zeta" => Some("zeta"),
        "eta" => Some("eta"),
        "theta" => Some("theta"),
        "iota" => Some("iota"),
        "kappa" => Some("kappa"),
        "lambda" => Some("lambda"),
        "mu" => Some("mu"),
        "nu" => Some("nu"),
        "xi" => Some("xi"),
        "pi" => Some("pi"),
        "rho" => Some("rho"),
        "sigma" => Some("sigma"),
        "tau" => Some("tau"),
        "upsilon" => Some("upsilon"),
        "phi" => Some("phi"),
        "chi" => Some("chi"),
        "psi" => Some("psi"),
        "omega" => Some("omega"),
        "Gamma" => Some("Gamma"),
        "Delta" => Some("Delta"),
        "Theta" => Some("Theta"),
        "Lambda" => Some("Lambda"),
        "Xi" => Some("Xi"),
        "Pi" => Some("Pi"),
        "Sigma" => Some("Sigma"),
        "Phi" => Some("Phi"),
        "Psi" => Some("Psi"),
        "Omega" => Some("Omega"),
        "sin" => Some("sin"),
        "cos" => Some("cos"),
        "tan" => Some("tan"),
        "sec" => Some("sec"),
        "csc" => Some("csc"),
        "cot" => Some("cot"),
        "arcsin" => Some("arcsin"),
        "arccos" => Some("arccos"),
        "arctan" => Some("arctan"),
        "sinh" => Some("sinh"),
        "cosh" => Some("cosh"),
        "tanh" => Some("tanh"),
        "log" => Some("log"),
        "ln" => Some("ln"),
        "lg" => Some("lg"),
        "exp" => Some("exp"),
        "lim" => Some("lim"),
        "liminf" => Some("liminf"),
        "limsup" => Some("limsup"),
        "max" => Some("max"),
        "min" => Some("min"),
        "sup" => Some("sup"),
        "inf" => Some("inf"),
        "arg" => Some("arg"),
        "deg" => Some("deg"),
        "det" => Some("det"),
        "dim" => Some("dim"),
        "gcd" => Some("gcd"),
        "hom" => Some("hom"),
        "ker" => Some("ker"),
        "mod" => Some("mod"),
        "Pr" => Some("Pr"),
        _ => None,
    }
}

fn read_tex_bracket_opt(chars: &[char], i: &mut usize) -> Option<String> {
    let saved = *i;
    while *i < chars.len() && chars[*i].is_whitespace() {
        *i += 1;
    }
    if *i >= chars.len() || chars[*i] != '[' {
        *i = saved;
        return None;
    }
    *i += 1;
    let start = *i;
    let mut depth = 1_usize;
    while *i < chars.len() && depth > 0 {
        if chars[*i] == '[' {
            depth += 1;
        } else if chars[*i] == ']' {
            depth -= 1;
            if depth == 0 {
                break;
            }
        }
        *i += 1;
    }
    let out: String = chars[start..*i].iter().collect();
    if *i < chars.len() && chars[*i] == ']' {
        *i += 1;
    }
    Some(out)
}

fn read_tex_group(chars: &[char], i: &mut usize) -> String {
    while *i < chars.len() && chars[*i].is_whitespace() {
        *i += 1;
    }
    if *i >= chars.len() {
        return String::new();
    }
    if chars[*i] == '\\' {
        let start = *i;
        *i += 1;
        if *i < chars.len() && chars[*i].is_ascii_alphabetic() {
            while *i < chars.len() && chars[*i].is_ascii_alphabetic() {
                *i += 1;
            }
        } else if *i < chars.len() {
            *i += 1;
        }
        return chars[start..*i].iter().collect();
    }
    if chars[*i] != '{' {
        let ch = chars[*i];
        *i += 1;
        return ch.to_string();
    }
    *i += 1;
    let start = *i;
    let mut depth = 1_usize;
    while *i < chars.len() && depth > 0 {
        if chars[*i] == '\\' && *i + 1 < chars.len() {
            *i += 2;
            continue;
        }
        if chars[*i] == '{' {
            depth += 1;
        } else if chars[*i] == '}' {
            depth -= 1;
            if depth == 0 {
                break;
            }
        }
        *i += 1;
    }
    let out: String = chars[start..*i].iter().collect();
    if *i < chars.len() && chars[*i] == '}' {
        *i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::tex_to_typst_math;

    #[test]
    fn splits_consecutive_ascii_letter_runs() {
        assert_eq!(tex_to_typst_math("E = mc^2"), "E = m c^2");
        assert_eq!(
            tex_to_typst_math(r"\int_0^1 x^2\,dx = \frac{1}{3}"),
            "integral_0^1 x^2 d x = (1)/(3)"
        );
        assert_eq!(tex_to_typst_math("xy + abc"), "x y + a b c");
        assert_eq!(tex_to_typst_math("x_ij"), "x_i j");
    }

    #[test]
    fn handles_scripts_followed_by_commands_and_groups() {
        assert_eq!(tex_to_typst_math(r"x^\infty"), "x^(infinity)");
        assert_eq!(tex_to_typst_math(r"x_\alpha"), "x_(alpha)");
        assert_eq!(tex_to_typst_math(r"e^{-x^2}"), "e^(-x^2)");
        assert_eq!(
            tex_to_typst_math(r"\int_0^\infty e^{-x^2}\,dx"),
            "integral_0^(infinity) e^(-x^2) d x"
        );
    }

    #[test]
    fn translates_common_styles_accents_and_spacing() {
        assert_eq!(tex_to_typst_math(r"\mathbb{R}"), "bb(R)");
        assert_eq!(tex_to_typst_math(r"\mathcal{L}"), "cal(L)");
        assert_eq!(tex_to_typst_math(r"\mathbf{Ax}"), "bold(A x)");
        assert_eq!(tex_to_typst_math(r"\vec{v}"), "arrow(v)");
        assert_eq!(tex_to_typst_math(r"\hat{x}"), "hat(x)");
        assert_eq!(tex_to_typst_math(r"\bar{x}"), "macron(x)");
        assert_eq!(tex_to_typst_math(r"\tilde{x}"), "tilde(x)");
        assert_eq!(tex_to_typst_math(r"\dot{x}"), "dot(x)");
        assert_eq!(tex_to_typst_math(r"\ddot{x}"), "dot.double(x)");
        assert_eq!(tex_to_typst_math(r"a \quad b \qquad c"), "a quad b wide c");
        assert_eq!(
            tex_to_typst_math(r"1, \dots, n \cdots m \ldots"),
            "1, dots.h, n dots.c m dots.h"
        );
        assert_eq!(tex_to_typst_math(r"\sqrt[3]{x}"), "root(3, x)");
    }
}
