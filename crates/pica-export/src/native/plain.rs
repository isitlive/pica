//! Native pure-Rust plain text writer directly from the Pandoc JSON AST.

use std::fmt::Write as _;

use serde_json::Value;

use crate::ast::node::tag_of;
use crate::pandoc::ExportRequest;

use super::inlines_plain_text;

struct PlainWriter {
    out: String,
    footnotes: Vec<Vec<Value>>,
}

pub(crate) fn render(request: &ExportRequest<'_>) -> String {
    let blocks = request
        .document
        .as_value()
        .get("blocks")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let mut writer = PlainWriter {
        out: String::with_capacity(2048),
        footnotes: Vec::new(),
    };
    writer.write_blocks(blocks, "");
    writer.write_footnotes();
    if !writer.out.is_empty() && !writer.out.ends_with('\n') {
        writer.out.push('\n');
    }
    writer.out
}

impl PlainWriter {
    fn write_blocks(&mut self, blocks: &[Value], indent: &str) {
        for (idx, block) in blocks.iter().enumerate() {
            if idx > 0 && !self.out.ends_with("\n\n") {
                if !self.out.ends_with('\n') {
                    self.out.push('\n');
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
                    for line in buf.lines() {
                        self.out.push_str(indent);
                        self.out.push_str(line);
                        self.out.push('\n');
                    }
                }
            }
            Some("Header") => {
                if let Some(inlines) = block.pointer("/c/2").and_then(Value::as_array) {
                    let mut buf = String::new();
                    self.render_inlines(inlines, &mut buf);
                    self.out.push_str(indent);
                    self.out.push_str(&buf);
                    self.out.push('\n');
                }
            }
            Some("BlockQuote") => {
                if let Some(inner) = block.get("c").and_then(Value::as_array) {
                    let next_indent = format!("{indent}  ");
                    self.write_blocks(inner, &next_indent);
                }
            }
            Some("BulletList") => {
                if let Some(items) = block.get("c").and_then(Value::as_array) {
                    self.write_list(items, indent, None);
                }
            }
            Some("OrderedList") => {
                let start = block.pointer("/c/0/0").and_then(Value::as_u64).unwrap_or(1);
                if let Some(items) = block.pointer("/c/1").and_then(Value::as_array) {
                    self.write_list(items, indent, Some(start));
                }
            }
            Some("CodeBlock") => {
                let code = block.pointer("/c/1").and_then(Value::as_str).unwrap_or("");
                for line in code.split('\n') {
                    self.out.push_str(indent);
                    self.out.push_str(line);
                    self.out.push('\n');
                }
            }
            Some("HorizontalRule") => {
                self.out.push_str(indent);
                self.out.push_str(
                    "------------------------------------------------------------------------\n",
                );
            }
            Some("Div") => {
                if let Some(inner) = block.pointer("/c/1").and_then(Value::as_array) {
                    self.write_blocks(inner, indent);
                }
            }
            Some("Table") => {
                if let Some(head_rows) = block.pointer("/c/3/1").and_then(Value::as_array) {
                    for row in head_rows {
                        self.write_table_row(row, indent);
                    }
                }
                if let Some(bodies) = block.pointer("/c/4").and_then(Value::as_array) {
                    for body in bodies {
                        if let Some(rows) = body.get(3).and_then(Value::as_array) {
                            for row in rows {
                                self.write_table_row(row, indent);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn write_list(&mut self, items: &[Value], indent: &str, ordered_start: Option<u64>) {
        for (idx, item) in items.iter().enumerate() {
            let marker = match ordered_start {
                Some(start) => format!("{}. ", start + idx as u64),
                None => "- ".to_owned(),
            };
            let cont = format!("{indent}{}", " ".repeat(marker.len()));
            let Some(blocks) = item.as_array() else {
                continue;
            };
            let mut sub = PlainWriter {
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
                        self.out.push_str(&cont);
                        self.out.push_str(rest);
                        self.out.push('\n');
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
        for (idx, cell) in cells.iter().enumerate() {
            if idx > 0 {
                self.out.push('\t');
            }
            if let Some(blocks) = cell
                .as_array()
                .and_then(|c| c.get(4))
                .and_then(Value::as_array)
            {
                let mut buf = String::new();
                for block in blocks {
                    if let Some(inlines) = block.get("c").and_then(Value::as_array) {
                        self.render_inlines(inlines, &mut buf);
                    }
                }
                self.out.push_str(&buf.replace('\n', " "));
            }
        }
        self.out.push('\n');
    }

    fn render_inlines(&mut self, inlines: &[Value], out: &mut String) {
        for inline in inlines {
            match tag_of(inline) {
                Some("Str") => {
                    if let Some(s) = inline.get("c").and_then(Value::as_str) {
                        out.push_str(s);
                    }
                }
                Some("Space") => out.push(' '),
                Some("SoftBreak" | "LineBreak") => out.push('\n'),
                Some("Code") => {
                    if let Some(code) = inline.pointer("/c/1").and_then(Value::as_str) {
                        out.push_str(code);
                    }
                }
                Some("Math") => {
                    if let Some(tex) = inline.pointer("/c/1").and_then(Value::as_str) {
                        out.push_str(tex);
                    }
                }
                Some("Emph" | "Strong" | "Strikeout" | "Superscript" | "Subscript") => {
                    if let Some(children) = inline.get("c").and_then(Value::as_array) {
                        self.render_inlines(children, out);
                    }
                }
                Some("Link" | "Span") => {
                    if let Some(children) = inline.pointer("/c/1").and_then(Value::as_array) {
                        self.render_inlines(children, out);
                    }
                }
                Some("Image") => {
                    if let Some(alt) = inline.pointer("/c/1").and_then(Value::as_array) {
                        out.push_str(&inlines_plain_text(alt));
                    }
                }
                Some("Note") => {
                    let blocks = inline
                        .get("c")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    self.footnotes.push(blocks);
                    let _ = write!(out, "[{}]", self.footnotes.len());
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
        self.out.push('\n');
        for (idx, blocks) in notes.into_iter().enumerate() {
            let mut sub = PlainWriter {
                out: String::new(),
                footnotes: Vec::new(),
            };
            sub.write_blocks(&blocks, "");
            let _ = write!(&mut self.out, "[{}] {}", idx + 1, sub.out.trim_end());
            self.out.push('\n');
        }
    }
}
