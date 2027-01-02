//! Native pure-Rust Markdown writer directly from the Pandoc JSON AST.

use std::fmt::Write as _;

use serde_json::Value;

use crate::ast::node::tag_of;
use crate::pandoc::ExportRequest;

use super::{inlines_plain_text, meta_plain_string, meta_string_list, parse_attr};

struct MdWriter {
    out: String,
    footnotes: Vec<Vec<Value>>,
}

pub(crate) fn render(request: &ExportRequest<'_>) -> String {
    let doc = request.document.as_value();
    let blocks = doc
        .get("blocks")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let mut writer = MdWriter {
        out: String::with_capacity(2048),
        footnotes: Vec::new(),
    };

    if request.standalone
        && let Some(meta) = doc.get("meta").and_then(Value::as_object)
    {
        writer.write_frontmatter(meta);
    }

    writer.write_blocks(blocks, "");
    writer.write_footnotes();
    if !writer.out.is_empty() && !writer.out.ends_with('\n') {
        writer.out.push('\n');
    }
    writer.out
}

impl MdWriter {
    fn write_frontmatter(&mut self, meta: &serde_json::Map<String, Value>) {
        let entries: Vec<(&String, &Value)> = meta
            .iter()
            .filter(|(k, _)| k.as_str() != "pagetitle")
            .collect();
        if entries.is_empty() {
            return;
        }
        self.out.push_str("---\n");
        for (key, value) in entries {
            let items = meta_string_list(value);
            if items.len() > 1 {
                let _ = writeln!(&mut self.out, "{key}:");
                for item in items {
                    let _ = writeln!(&mut self.out, "  - {}", yaml_scalar(&item));
                }
            } else if let Some(text) = meta_plain_string(value) {
                let _ = writeln!(&mut self.out, "{key}: {}", yaml_scalar(&text));
            }
        }
        self.out.push_str("---\n\n");
    }

    fn write_blocks(&mut self, blocks: &[Value], indent: &str) {
        for (idx, block) in blocks.iter().enumerate() {
            if idx > 0 && !self.out.ends_with("\n\n") {
                if !self.out.ends_with('\n') {
                    self.out.push('\n');
                }
                if !indent.is_empty() {
                    self.out.push_str(indent.trim_end());
                }
                self.out.push('\n');
            }
            self.write_block(block, indent);
        }
    }

    fn write_block(&mut self, block: &Value, indent: &str) {
        match tag_of(block) {
            Some("Para" | "Plain") => {
                if let Some(inlines) = block.get("c").and_then(Value::as_array) {
                    let mut buf = String::new();
                    self.render_inlines(inlines, &mut buf);
                    for (line_idx, line) in buf.lines().enumerate() {
                        if line_idx > 0 {
                            self.out.push('\n');
                        }
                        self.out.push_str(indent);
                        self.out.push_str(line);
                    }
                    self.out.push('\n');
                }
            }
            Some("Header") => {
                let Some(c) = block.get("c").and_then(Value::as_array) else {
                    return;
                };
                let level = c.first().and_then(Value::as_u64).unwrap_or(1).clamp(1, 6) as usize;
                self.out.push_str(indent);
                for _ in 0..level {
                    self.out.push('#');
                }
                self.out.push(' ');
                if let Some(inlines) = c.get(2).and_then(Value::as_array) {
                    let mut buf = String::new();
                    self.render_inlines(inlines, &mut buf);
                    self.out.push_str(&buf);
                }
                self.out.push('\n');
            }
            Some("BlockQuote") => {
                if let Some(inner) = block.get("c").and_then(Value::as_array) {
                    let mut sub = MdWriter {
                        out: String::new(),
                        footnotes: Vec::new(),
                    };
                    sub.write_blocks(inner, "");
                    self.footnotes.extend(sub.footnotes);
                    for line in sub.out.lines() {
                        self.out.push_str(indent);
                        if line.is_empty() {
                            self.out.push_str(">\n");
                        } else {
                            self.out.push_str("> ");
                            self.out.push_str(line);
                            self.out.push('\n');
                        }
                    }
                }
            }
            Some("BulletList") => {
                if let Some(items) = block.get("c").and_then(Value::as_array) {
                    self.write_list_items(items, indent, None);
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
                if let Some(items) = c.get(1).and_then(Value::as_array) {
                    self.write_list_items(items, indent, Some(start));
                }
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
                let fence_len = max_backtick_run(code).max(2) + 1;
                let fence: String = "`".repeat(fence_len);
                self.out.push_str(indent);
                self.out.push_str(&fence);
                self.out.push_str(lang);
                self.out.push('\n');
                for line in code.split('\n') {
                    self.out.push_str(indent);
                    self.out.push_str(line);
                    self.out.push('\n');
                }
                self.out.push_str(indent);
                self.out.push_str(&fence);
                self.out.push('\n');
            }
            Some("RawBlock") => {
                let Some(c) = block.get("c").and_then(Value::as_array) else {
                    return;
                };
                let fmt = c.first().and_then(Value::as_str).unwrap_or("");
                let raw = c.get(1).and_then(Value::as_str).unwrap_or("");
                if fmt.eq_ignore_ascii_case("html") || fmt.eq_ignore_ascii_case("markdown") {
                    for line in raw.lines() {
                        self.out.push_str(indent);
                        self.out.push_str(line);
                        self.out.push('\n');
                    }
                }
            }
            Some("HorizontalRule") => {
                self.out.push_str(indent);
                self.out.push_str("---\n");
            }
            Some("Div") => {
                if let Some(inner) = block.pointer("/c/1").and_then(Value::as_array) {
                    self.write_blocks(inner, indent);
                }
            }
            Some("Table") => {
                self.write_table(block, indent);
            }
            _ => {}
        }
    }

    fn write_list_items(&mut self, items: &[Value], indent: &str, ordered_start: Option<u64>) {
        let tight = items.iter().all(|item| {
            item.as_array()
                .is_some_and(|blocks| blocks.len() == 1 && tag_of(&blocks[0]) == Some("Plain"))
        });
        for (idx, item) in items.iter().enumerate() {
            if idx > 0 && !tight {
                self.out.push('\n');
            }
            let marker = match ordered_start {
                Some(start) => format!("{}. ", start + idx as u64),
                None => "- ".to_owned(),
            };
            let cont_indent = format!("{indent}{}", " ".repeat(marker.len()));
            let Some(blocks) = item.as_array() else {
                continue;
            };
            let mut sub = MdWriter {
                out: String::new(),
                footnotes: Vec::new(),
            };
            sub.write_blocks(blocks, "");
            self.footnotes.extend(sub.footnotes);
            let mut lines = sub.out.lines();
            if let Some(first) = lines.next() {
                self.out.push_str(indent);
                self.out.push_str(&marker);
                self.out.push_str(first);
                self.out.push('\n');
                for rest in lines {
                    if rest.is_empty() {
                        self.out.push('\n');
                    } else {
                        self.out.push_str(&cont_indent);
                        self.out.push_str(rest);
                        self.out.push('\n');
                    }
                }
            }
        }
    }

    fn write_table(&mut self, table: &Value, indent: &str) {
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
                            Some("AlignLeft") => ":---",
                            Some("AlignRight") => "---:",
                            Some("AlignCenter") => ":---:",
                            _ => "---",
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();

        if let Some(head_rows) = c
            .get(3)
            .and_then(Value::as_array)
            .and_then(|h| h.get(1))
            .and_then(Value::as_array)
            && let Some(first_row) = head_rows.first()
        {
            self.write_table_row(first_row, indent);
            self.out.push_str(indent);
            self.out.push('|');
            for align in &aligns {
                self.out.push(' ');
                self.out.push_str(align);
                self.out.push_str(" |");
            }
            self.out.push('\n');
        }
        if let Some(bodies) = c.get(4).and_then(Value::as_array) {
            for body in bodies {
                if let Some(rows) = body
                    .as_array()
                    .and_then(|b| b.get(3))
                    .and_then(Value::as_array)
                {
                    for row in rows {
                        self.write_table_row(row, indent);
                    }
                }
            }
        }
    }

    fn write_table_row(&mut self, row: &Value, indent: &str) {
        let Some(cells) = row
            .as_array()
            .and_then(|r| r.get(1))
            .and_then(Value::as_array)
        else {
            return;
        };
        self.out.push_str(indent);
        self.out.push('|');
        for cell in cells {
            self.out.push(' ');
            if let Some(blocks) = cell
                .as_array()
                .and_then(|c| c.get(4))
                .and_then(Value::as_array)
            {
                let mut cell_buf = String::new();
                for block in blocks {
                    if let Some(inlines) = block.get("c").and_then(Value::as_array) {
                        self.render_inlines(inlines, &mut cell_buf);
                    }
                }
                self.out
                    .push_str(&cell_buf.replace('|', "\\|").replace('\n', " "));
            }
            self.out.push_str(" |");
        }
        self.out.push('\n');
    }

    fn render_inlines(&mut self, inlines: &[Value], out: &mut String) {
        for inline in inlines {
            match tag_of(inline) {
                Some("Str") => {
                    if let Some(s) = inline.get("c").and_then(Value::as_str) {
                        if s == "\u{2612}" {
                            out.push_str("[x]");
                        } else if s == "\u{2610}" {
                            out.push_str("[ ]");
                        } else {
                            out.push_str(s);
                        }
                    }
                }
                Some("Space") => out.push(' '),
                Some("SoftBreak") => out.push('\n'),
                Some("LineBreak") => out.push_str("  \n"),
                Some("Emph") => {
                    out.push('*');
                    if let Some(children) = inline.get("c").and_then(Value::as_array) {
                        self.render_inlines(children, out);
                    }
                    out.push('*');
                }
                Some("Strong") => {
                    out.push_str("**");
                    if let Some(children) = inline.get("c").and_then(Value::as_array) {
                        self.render_inlines(children, out);
                    }
                    out.push_str("**");
                }
                Some("Strikeout") => {
                    out.push_str("~~");
                    if let Some(children) = inline.get("c").and_then(Value::as_array) {
                        self.render_inlines(children, out);
                    }
                    out.push_str("~~");
                }
                Some("Superscript") => {
                    out.push('^');
                    if let Some(children) = inline.get("c").and_then(Value::as_array) {
                        self.render_inlines(children, out);
                    }
                    out.push('^');
                }
                Some("Subscript") => {
                    out.push('~');
                    if let Some(children) = inline.get("c").and_then(Value::as_array) {
                        self.render_inlines(children, out);
                    }
                    out.push('~');
                }
                Some("Code") => {
                    let code = inline.pointer("/c/1").and_then(Value::as_str).unwrap_or("");
                    let ticks = max_backtick_run(code) + 1;
                    let delim = "`".repeat(ticks);
                    out.push_str(&delim);
                    if code.starts_with('`') || code.ends_with('`') {
                        out.push(' ');
                        out.push_str(code);
                        out.push(' ');
                    } else {
                        out.push_str(code);
                    }
                    out.push_str(&delim);
                }
                Some("Math") => {
                    let display = inline.pointer("/c/0").and_then(tag_of) == Some("DisplayMath");
                    let tex = inline.pointer("/c/1").and_then(Value::as_str).unwrap_or("");
                    if display {
                        let _ = write!(out, "$$\n{tex}\n$$");
                    } else {
                        let _ = write!(out, "${tex}$");
                    }
                }
                Some("Link") => {
                    out.push('[');
                    if let Some(children) = inline.pointer("/c/1").and_then(Value::as_array) {
                        self.render_inlines(children, out);
                    }
                    out.push_str("](");
                    let url = inline
                        .pointer("/c/2/0")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let title = inline
                        .pointer("/c/2/1")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    write_md_destination(out, url, title);
                    out.push(')');
                }
                Some("Image") => {
                    let alt = inline
                        .pointer("/c/1")
                        .and_then(Value::as_array)
                        .map_or_else(String::new, |a| inlines_plain_text(a));
                    let url = inline
                        .pointer("/c/2/0")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let title = inline
                        .pointer("/c/2/1")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    out.push_str("![");
                    out.push_str(&alt);
                    out.push_str("](");
                    write_md_destination(out, url, title);
                    out.push(')');
                }
                Some("Span") => {
                    let attr = inline.pointer("/c/0").map(parse_attr);
                    let is_mark = attr.as_ref().is_some_and(|a| a.classes.contains(&"mark"));
                    if is_mark {
                        out.push_str("==");
                    }
                    if let Some(children) = inline.pointer("/c/1").and_then(Value::as_array) {
                        self.render_inlines(children, out);
                    }
                    if is_mark {
                        out.push_str("==");
                    }
                }
                Some("Note") => {
                    let blocks = inline
                        .get("c")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    self.footnotes.push(blocks);
                    let _ = write!(out, "[^{}]", self.footnotes.len());
                }
                Some("RawInline") => {
                    let fmt = inline.pointer("/c/0").and_then(Value::as_str).unwrap_or("");
                    let raw = inline.pointer("/c/1").and_then(Value::as_str).unwrap_or("");
                    if fmt.eq_ignore_ascii_case("html") || fmt.eq_ignore_ascii_case("markdown") {
                        out.push_str(raw);
                    }
                }
                _ => {}
            }
        }
    }

    fn write_footnotes(&mut self) {
        if self.footnotes.is_empty() {
            return;
        }
        let notes = std::mem::take(&mut self.footnotes);
        for (idx, blocks) in notes.into_iter().enumerate() {
            self.out.push('\n');
            let mut sub = MdWriter {
                out: String::new(),
                footnotes: Vec::new(),
            };
            sub.write_blocks(&blocks, "");
            let mut lines = sub.out.lines();
            let _ = write!(&mut self.out, "[^{}]: ", idx + 1);
            if let Some(first) = lines.next() {
                self.out.push_str(first);
            }
            self.out.push('\n');
            for rest in lines {
                if rest.is_empty() {
                    self.out.push('\n');
                } else {
                    self.out.push_str("    ");
                    self.out.push_str(rest);
                    self.out.push('\n');
                }
            }
        }
    }
}

fn max_backtick_run(text: &str) -> usize {
    let mut max_run = 0;
    let mut cur = 0;
    for b in text.bytes() {
        if b == b'`' {
            cur += 1;
            max_run = max_run.max(cur);
        } else {
            cur = 0;
        }
    }
    max_run
}

fn write_md_destination(out: &mut String, url: &str, title: &str) {
    if url.contains(|c: char| c.is_whitespace() || c == '(' || c == ')') {
        out.push('<');
        out.push_str(url);
        out.push('>');
    } else {
        out.push_str(url);
    }
    if !title.is_empty() {
        out.push_str(" \"");
        out.push_str(&title.replace('"', "\\\""));
        out.push('"');
    }
}

fn yaml_scalar(text: &str) -> String {
    let needs_quote = text.is_empty()
        || text.contains([':', '#', '\n', '\r', '"', '\'', '{', '}', '[', ']'])
        || text.starts_with([' ', '-', '?', '!', '&', '*', '@', '`', '|', '>'])
        || matches!(text, "true" | "false" | "null" | "yes" | "no");
    if needs_quote {
        format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        text.to_owned()
    }
}
