//! Native pure-Rust HTML5 writer for single documents, portable folders, and
//! static sites.

use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

use crate::ast::node::tag_of;
use crate::error::ExportError;
use crate::pandoc::ExportRequest;

use super::{
    AttrRef, encode_base64, inlines_plain_text, lookup_meta, meta_string_list, parse_attr,
    percent_decode_path, push_html_escaped, push_usize, validate_metadata,
};

/// Maximum local resource size embedded as a `data:` URI (64 MiB, matching
/// `materialize`).
const MAX_EMBED_BYTES: u64 = 64 * 1024 * 1024;

struct HtmlWriter<'a> {
    out: String,
    request: &'a ExportRequest<'a>,
    footnotes: Vec<Vec<Value>>,
}

pub(crate) fn render(request: &ExportRequest<'_>) -> Result<String, ExportError> {
    validate_metadata(request)?;
    let doc = request.document.as_value();
    let blocks = doc
        .get("blocks")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let mut writer = HtmlWriter {
        out: String::with_capacity(4096),
        request,
        footnotes: Vec::new(),
    };

    if request.standalone {
        writer.write_head()?;
        writer.out.push_str("<body>\n");
        writer.write_title_block();
    }

    writer.write_blocks(blocks);
    writer.write_footnotes();

    if request.standalone {
        writer.out.push_str("</body>\n</html>\n");
    }

    Ok(writer.out)
}

impl HtmlWriter<'_> {
    fn write_head(&mut self) -> Result<(), ExportError> {
        let lang = lookup_meta(self.request, "lang").unwrap_or_default();
        let pagetitle = lookup_meta(self.request, "pagetitle")
            .or_else(|| lookup_meta(self.request, "title"))
            .unwrap_or_default();

        self.out
            .push_str("<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\"");
        if !lang.is_empty() {
            self.out.push_str(" lang=\"");
            push_html_escaped(&mut self.out, &lang);
            self.out.push('"');
        }
        self.out.push_str(">\n<head>\n");
        self.out.push_str("  <meta charset=\"utf-8\" />\n");
        self.out
            .push_str("  <meta name=\"generator\" content=\"pica\" />\n");
        self.out.push_str(
            "  <meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0, user-scalable=yes\" />\n",
        );

        if let Some(authors) = self
            .request
            .document
            .as_value()
            .pointer("/meta/author")
            .or_else(|| self.request.document.as_value().pointer("/meta/authors"))
        {
            for author in meta_string_list(authors) {
                if !author.is_empty() {
                    self.out.push_str("  <meta name=\"author\" content=\"");
                    push_html_escaped(&mut self.out, &author);
                    self.out.push_str("\" />\n");
                }
            }
        }
        if let Some(date) = lookup_meta(self.request, "date")
            && !date.is_empty()
        {
            self.out
                .push_str("  <meta name=\"dcterms.date\" content=\"");
            push_html_escaped(&mut self.out, &date);
            self.out.push_str("\" />\n");
        }
        if let Some(description) = lookup_meta(self.request, "description")
            && !description.is_empty()
        {
            self.out.push_str("  <meta name=\"description\" content=\"");
            push_html_escaped(&mut self.out, &description);
            self.out.push_str("\" />\n");
        }

        self.out.push_str("  <title>");
        push_html_escaped(&mut self.out, &pagetitle);
        self.out.push_str("</title>\n");

        for sheet in self.request.stylesheets {
            if self.request.embed_resources {
                if let Some(css) = read_stylesheet(sheet, self.request.resource_paths) {
                    self.out.push_str("  <style>\n");
                    // Prevent premature closing of <style> tag.
                    self.out.push_str(&css.replace("</style", "<\\/style"));
                    if !css.ends_with('\n') {
                        self.out.push('\n');
                    }
                    self.out.push_str("  </style>\n");
                }
            } else {
                self.out.push_str("  <link rel=\"stylesheet\" href=\"");
                push_html_escaped(&mut self.out, &sheet.to_string_lossy());
                self.out.push_str("\" />\n");
            }
        }
        self.out.push_str("</head>\n");
        Ok(())
    }

    fn write_title_block(&mut self) {
        let title = lookup_meta(self.request, "title");
        let subtitle = lookup_meta(self.request, "subtitle");
        let date = lookup_meta(self.request, "date");
        let authors = self
            .request
            .document
            .as_value()
            .pointer("/meta/author")
            .or_else(|| self.request.document.as_value().pointer("/meta/authors"))
            .map(meta_string_list)
            .unwrap_or_default();

        if title.is_none() && subtitle.is_none() && authors.is_empty() && date.is_none() {
            return;
        }
        self.out.push_str("<header id=\"title-block-header\">\n");
        if let Some(title) = title {
            self.out.push_str("<h1 class=\"title\">");
            push_html_escaped(&mut self.out, &title);
            self.out.push_str("</h1>\n");
        }
        if let Some(subtitle) = subtitle {
            self.out.push_str("<p class=\"subtitle\">");
            push_html_escaped(&mut self.out, &subtitle);
            self.out.push_str("</p>\n");
        }
        for author in authors {
            if !author.is_empty() {
                self.out.push_str("<p class=\"author\">");
                push_html_escaped(&mut self.out, &author);
                self.out.push_str("</p>\n");
            }
        }
        if let Some(date) = date {
            self.out.push_str("<p class=\"date\">");
            push_html_escaped(&mut self.out, &date);
            self.out.push_str("</p>\n");
        }
        self.out.push_str("</header>\n");
    }

    fn write_blocks(&mut self, blocks: &[Value]) {
        for block in blocks {
            self.write_block(block);
        }
    }

    fn write_block(&mut self, block: &Value) {
        match tag_of(block) {
            Some("Para") => {
                let inlines = block.get("c").and_then(Value::as_array);
                self.out.push_str("<p>");
                if let Some(inlines) = inlines {
                    self.write_inlines(inlines);
                }
                self.out.push_str("</p>\n");
            }
            Some("Plain") => {
                if let Some(inlines) = block.get("c").and_then(Value::as_array) {
                    self.write_inlines(inlines);
                    self.out.push('\n');
                }
            }
            Some("Header") => {
                let Some(c) = block.get("c").and_then(Value::as_array) else {
                    return;
                };
                let level = c.first().and_then(Value::as_u64).unwrap_or(1).clamp(1, 6);
                let attr = c.get(1).map(parse_attr);
                let inlines = c.get(2).and_then(Value::as_array);
                let _ = write!(&mut self.out, "<h{level}");
                if let Some(attr) = attr {
                    write_attr(&mut self.out, &attr, &[]);
                }
                self.out.push('>');
                if let Some(inlines) = inlines {
                    self.write_inlines(inlines);
                }
                let _ = writeln!(&mut self.out, "</h{level}>");
            }
            Some("BlockQuote") => {
                self.out.push_str("<blockquote>\n");
                if let Some(inner) = block.get("c").and_then(Value::as_array) {
                    self.write_blocks(inner);
                }
                self.out.push_str("</blockquote>\n");
            }
            Some("BulletList") => {
                let Some(items) = block.get("c").and_then(Value::as_array) else {
                    return;
                };
                let is_task_list = items.iter().any(item_has_task_marker);
                if is_task_list {
                    self.out.push_str("<ul class=\"task-list\">\n");
                } else {
                    self.out.push_str("<ul>\n");
                }
                for item in items {
                    self.out.push_str("<li>");
                    if let Some(blocks) = item.as_array() {
                        self.write_list_item_blocks(blocks, is_task_list);
                    }
                    self.out.push_str("</li>\n");
                }
                self.out.push_str("</ul>\n");
            }
            Some("OrderedList") => {
                let Some(c) = block.get("c").and_then(Value::as_array) else {
                    return;
                };
                let start = c
                    .first()
                    .and_then(Value::as_array)
                    .and_then(|attrs| attrs.first())
                    .and_then(Value::as_u64)
                    .unwrap_or(1);
                if start != 1 {
                    let _ = writeln!(&mut self.out, "<ol start=\"{start}\">");
                } else {
                    self.out.push_str("<ol>\n");
                }
                if let Some(items) = c.get(1).and_then(Value::as_array) {
                    for item in items {
                        self.out.push_str("<li>");
                        if let Some(blocks) = item.as_array() {
                            self.write_list_item_blocks(blocks, false);
                        }
                        self.out.push_str("</li>\n");
                    }
                }
                self.out.push_str("</ol>\n");
            }
            Some("CodeBlock") => {
                let Some(c) = block.get("c").and_then(Value::as_array) else {
                    return;
                };
                let attr = c.first().map(parse_attr);
                let text = c.get(1).and_then(Value::as_str).unwrap_or("");
                self.out.push_str("<pre");
                if let Some(attr) = &attr {
                    write_attr(&mut self.out, attr, &[]);
                }
                self.out.push_str("><code");
                if let Some(attr) = &attr
                    && !attr.classes.is_empty()
                {
                    self.out.push_str(" class=\"language-");
                    push_html_escaped(&mut self.out, attr.classes[0]);
                    for extra in &attr.classes[1..] {
                        self.out.push(' ');
                        push_html_escaped(&mut self.out, extra);
                    }
                    self.out.push('"');
                }
                self.out.push('>');
                push_html_escaped(&mut self.out, text);
                self.out.push_str("</code></pre>\n");
            }
            Some("RawBlock") => {
                let Some(c) = block.get("c").and_then(Value::as_array) else {
                    return;
                };
                let fmt = c.first().and_then(Value::as_str).unwrap_or("");
                let raw = c.get(1).and_then(Value::as_str).unwrap_or("");
                if fmt.eq_ignore_ascii_case("html") {
                    self.out.push_str(raw);
                    if !raw.ends_with('\n') {
                        self.out.push('\n');
                    }
                }
            }
            Some("HorizontalRule") => {
                self.out.push_str("<hr />\n");
            }
            Some("Div") => {
                let Some(c) = block.get("c").and_then(Value::as_array) else {
                    return;
                };
                let attr = c.first().map(parse_attr);
                self.out.push_str("<div");
                if let Some(attr) = attr {
                    write_attr(&mut self.out, &attr, &[]);
                }
                self.out.push_str(">\n");
                if let Some(inner) = c.get(1).and_then(Value::as_array) {
                    self.write_blocks(inner);
                }
                self.out.push_str("</div>\n");
            }
            Some("Table") => {
                self.write_table(block);
            }
            _ => {}
        }
    }

    fn write_list_item_blocks(&mut self, blocks: &[Value], task_list: bool) {
        for (idx, block) in blocks.iter().enumerate() {
            if idx == 0
                && task_list
                && let Some(kind) = tag_of(block)
                && matches!(kind, "Plain" | "Para")
                && let Some(inlines) = block.get("c").and_then(Value::as_array)
                && let Some((checked, rest)) = strip_task_prefix(inlines)
            {
                if kind == "Para" {
                    self.out.push_str("<p>");
                }
                self.out
                    .push_str("<label><input type=\"checkbox\" disabled=\"\"");
                if checked {
                    self.out.push_str(" checked=\"\"");
                }
                self.out.push_str(" />");
                self.write_inlines(rest);
                self.out.push_str("</label>");
                if kind == "Para" {
                    self.out.push_str("</p>\n");
                }
                continue;
            }
            if blocks.len() == 1 && tag_of(block) == Some("Plain") {
                if let Some(inlines) = block.get("c").and_then(Value::as_array) {
                    self.write_inlines(inlines);
                }
            } else {
                self.write_block(block);
            }
        }
    }

    fn write_table(&mut self, table: &Value) {
        let Some(c) = table.get("c").and_then(Value::as_array) else {
            return;
        };
        let attr = c.first().map(parse_attr);
        let colspecs = c.get(2).and_then(Value::as_array);
        let aligns: Vec<Option<&'static str>> = colspecs
            .map(|specs| {
                specs
                    .iter()
                    .map(|spec| {
                        spec.as_array()
                            .and_then(|pair| pair.first())
                            .and_then(tag_of)
                            .and_then(align_style)
                    })
                    .collect()
            })
            .unwrap_or_default();

        self.out.push_str("<table");
        if let Some(attr) = attr {
            write_attr(&mut self.out, &attr, &[]);
        }
        self.out.push_str(">\n");

        if let Some(head_rows) = c
            .get(3)
            .and_then(Value::as_array)
            .and_then(|h| h.get(1))
            .and_then(Value::as_array)
            && !head_rows.is_empty()
        {
            self.out.push_str("<thead>\n");
            for row in head_rows {
                self.write_table_row(row, &aligns, "th");
            }
            self.out.push_str("</thead>\n");
        }

        if let Some(bodies) = c.get(4).and_then(Value::as_array) {
            for body in bodies {
                let Some(body_arr) = body.as_array() else {
                    continue;
                };
                let head_rows = body_arr.get(2).and_then(Value::as_array);
                let body_rows = body_arr.get(3).and_then(Value::as_array);
                let has_rows = head_rows.is_some_and(|r| !r.is_empty())
                    || body_rows.is_some_and(|r| !r.is_empty());
                if !has_rows {
                    continue;
                }
                self.out.push_str("<tbody>\n");
                if let Some(rows) = head_rows {
                    for row in rows {
                        self.write_table_row(row, &aligns, "th");
                    }
                }
                if let Some(rows) = body_rows {
                    for row in rows {
                        self.write_table_row(row, &aligns, "td");
                    }
                }
                self.out.push_str("</tbody>\n");
            }
        }

        if let Some(foot_rows) = c
            .get(5)
            .and_then(Value::as_array)
            .and_then(|f| f.get(1))
            .and_then(Value::as_array)
            && !foot_rows.is_empty()
        {
            self.out.push_str("<tfoot>\n");
            for row in foot_rows {
                self.write_table_row(row, &aligns, "td");
            }
            self.out.push_str("</tfoot>\n");
        }

        self.out.push_str("</table>\n");
    }

    fn write_table_row(
        &mut self,
        row: &Value,
        col_aligns: &[Option<&'static str>],
        cell_tag: &str,
    ) {
        let Some(cells) = row
            .as_array()
            .and_then(|r| r.get(1))
            .and_then(Value::as_array)
        else {
            return;
        };
        self.out.push_str("<tr>\n");
        for (idx, cell) in cells.iter().enumerate() {
            let Some(cell_arr) = cell.as_array() else {
                continue;
            };
            let cell_align = cell_arr
                .get(1)
                .and_then(tag_of)
                .and_then(align_style)
                .or_else(|| col_aligns.get(idx).copied().flatten());
            let rowspan = cell_arr.get(2).and_then(Value::as_u64).unwrap_or(1);
            let colspan = cell_arr.get(3).and_then(Value::as_u64).unwrap_or(1);
            let _ = write!(&mut self.out, "<{cell_tag}");
            if let Some(style) = cell_align {
                let _ = write!(&mut self.out, " style=\"text-align: {style};\"");
            }
            if rowspan > 1 {
                let _ = write!(&mut self.out, " rowspan=\"{rowspan}\"");
            }
            if colspan > 1 {
                let _ = write!(&mut self.out, " colspan=\"{colspan}\"");
            }
            self.out.push('>');
            if let Some(blocks) = cell_arr.get(4).and_then(Value::as_array) {
                if blocks.len() == 1 && tag_of(&blocks[0]) == Some("Plain") {
                    if let Some(inlines) = blocks[0].get("c").and_then(Value::as_array) {
                        self.write_inlines(inlines);
                    }
                } else {
                    self.write_blocks(blocks);
                }
            }
            let _ = writeln!(&mut self.out, "</{cell_tag}>");
        }
        self.out.push_str("</tr>\n");
    }

    fn write_inlines(&mut self, inlines: &[Value]) {
        for inline in inlines {
            self.write_inline(inline);
        }
    }

    fn write_inline(&mut self, inline: &Value) {
        match tag_of(inline) {
            Some("Str") => {
                if let Some(text) = inline.get("c").and_then(Value::as_str) {
                    push_html_escaped(&mut self.out, text);
                }
            }
            Some("Space") => self.out.push(' '),
            Some("SoftBreak") => self.out.push('\n'),
            Some("LineBreak") => self.out.push_str("<br />\n"),
            Some("Emph") => self.wrap_inlines("em", inline),
            Some("Strong") => self.wrap_inlines("strong", inline),
            Some("Strikeout") => self.wrap_inlines("del", inline),
            Some("Superscript") => self.wrap_inlines("sup", inline),
            Some("Subscript") => self.wrap_inlines("sub", inline),
            Some("Code") => {
                let Some(c) = inline.get("c").and_then(Value::as_array) else {
                    return;
                };
                let attr = c.first().map(parse_attr);
                let text = c.get(1).and_then(Value::as_str).unwrap_or("");
                self.out.push_str("<code");
                if let Some(attr) = attr {
                    write_attr(&mut self.out, &attr, &[]);
                }
                self.out.push('>');
                push_html_escaped(&mut self.out, text);
                self.out.push_str("</code>");
            }
            Some("Math") => {
                let Some(c) = inline.get("c").and_then(Value::as_array) else {
                    return;
                };
                let display = c.first().and_then(tag_of) == Some("DisplayMath");
                let tex = c.get(1).and_then(Value::as_str).unwrap_or("");
                write_math_html(&mut self.out, tex, display);
            }
            Some("Link") => {
                let Some(c) = inline.get("c").and_then(Value::as_array) else {
                    return;
                };
                let attr = c.first().map(parse_attr);
                let text = c.get(1).and_then(Value::as_array);
                let target = c.get(2).and_then(Value::as_array);
                let url = target
                    .and_then(|t| t.first())
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let title = target
                    .and_then(|t| t.get(1))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                self.out.push_str("<a href=\"");
                push_html_escaped(&mut self.out, url);
                self.out.push('"');
                if !title.is_empty() {
                    self.out.push_str(" title=\"");
                    push_html_escaped(&mut self.out, title);
                    self.out.push('"');
                }
                if let Some(attr) = attr {
                    write_attr(&mut self.out, &attr, &[]);
                }
                self.out.push('>');
                if let Some(text) = text {
                    self.write_inlines(text);
                }
                self.out.push_str("</a>");
            }
            Some("Image") => {
                let Some(c) = inline.get("c").and_then(Value::as_array) else {
                    return;
                };
                let attr = c.first().map(parse_attr);
                let alt_inlines = c.get(1).and_then(Value::as_array);
                let alt = alt_inlines.map_or_else(String::new, |a| inlines_plain_text(a));
                let target = c.get(2).and_then(Value::as_array);
                let url = target
                    .and_then(|t| t.first())
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let title = target
                    .and_then(|t| t.get(1))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let resolved_src = if self.request.embed_resources {
                    try_embed_data_uri(url, self.request.resource_paths)
                        .unwrap_or_else(|| url.to_owned())
                } else {
                    url.to_owned()
                };
                self.out.push_str("<img src=\"");
                push_html_escaped(&mut self.out, &resolved_src);
                self.out.push_str("\" alt=\"");
                push_html_escaped(&mut self.out, &alt);
                self.out.push('"');
                if !title.is_empty() {
                    self.out.push_str(" title=\"");
                    push_html_escaped(&mut self.out, title);
                    self.out.push('"');
                }
                if let Some(attr) = attr {
                    write_attr(&mut self.out, &attr, &[]);
                }
                self.out.push_str(" />");
            }
            Some("Span") => {
                let Some(c) = inline.get("c").and_then(Value::as_array) else {
                    return;
                };
                let attr = c.first().map(parse_attr);
                let inner = c.get(1).and_then(Value::as_array);
                self.out.push_str("<span");
                if let Some(attr) = attr {
                    write_attr(&mut self.out, &attr, &[]);
                }
                self.out.push('>');
                if let Some(inner) = inner {
                    self.write_inlines(inner);
                }
                self.out.push_str("</span>");
            }
            Some("Note") => {
                let blocks = inline
                    .get("c")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                self.footnotes.push(blocks);
                let n = self.footnotes.len();
                self.out.push_str("<a href=\"#fn");
                push_usize(&mut self.out, n);
                self.out.push_str("\" class=\"footnote-ref\" id=\"fnref");
                push_usize(&mut self.out, n);
                self.out.push_str("\" role=\"doc-noteref\"><sup>");
                push_usize(&mut self.out, n);
                self.out.push_str("</sup></a>");
            }
            Some("RawInline") => {
                let Some(c) = inline.get("c").and_then(Value::as_array) else {
                    return;
                };
                let fmt = c.first().and_then(Value::as_str).unwrap_or("");
                let raw = c.get(1).and_then(Value::as_str).unwrap_or("");
                if fmt.eq_ignore_ascii_case("html") {
                    if self.request.embed_resources {
                        self.out
                            .push_str(&embed_raw_media_src(raw, self.request.resource_paths));
                    } else {
                        self.out.push_str(raw);
                    }
                }
            }
            _ => {}
        }
    }

    fn wrap_inlines(&mut self, tag: &str, inline: &Value) {
        let _ = write!(&mut self.out, "<{tag}>");
        if let Some(children) = inline.get("c").and_then(Value::as_array) {
            self.write_inlines(children);
        }
        let _ = write!(&mut self.out, "</{tag}>");
    }

    fn write_footnotes(&mut self) {
        if self.footnotes.is_empty() {
            return;
        }
        let notes = std::mem::take(&mut self.footnotes);
        self.out.push_str(
            "<section id=\"footnotes\" class=\"footnotes footnotes-end-of-document\" role=\"doc-endnotes\">\n<hr />\n<ol>\n",
        );
        for (idx, blocks) in notes.into_iter().enumerate() {
            let n = idx + 1;
            let _ = write!(&mut self.out, "<li id=\"fn{n}\">");
            self.write_blocks(&blocks);
            let _ = writeln!(
                &mut self.out,
                "<a href=\"#fnref{n}\" class=\"footnote-back\" role=\"doc-backlink\">\u{21a9}\u{fe0e}</a></li>"
            );
        }
        self.out.push_str("</ol>\n</section>\n");
    }
}

fn align_style(tag: &str) -> Option<&'static str> {
    match tag {
        "AlignLeft" => Some("left"),
        "AlignRight" => Some("right"),
        "AlignCenter" => Some("center"),
        _ => None,
    }
}

fn write_attr(out: &mut String, attr: &AttrRef<'_>, extra_classes: &[&str]) {
    if !attr.id.is_empty() {
        out.push_str(" id=\"");
        push_html_escaped(out, attr.id);
        out.push('"');
    }
    if !attr.classes.is_empty() || !extra_classes.is_empty() {
        out.push_str(" class=\"");
        let mut first = true;
        for class in extra_classes.iter().chain(attr.classes.iter()) {
            if class.is_empty() {
                continue;
            }
            if !first {
                out.push(' ');
            }
            push_html_escaped(out, class);
            first = false;
        }
        out.push('"');
    }
    for (k, v) in &attr.pairs {
        if k.is_empty()
            || !k
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            continue;
        }
        if k.eq_ignore_ascii_case("width") {
            out.push_str(" style=\"width:");
            push_html_escaped(out, v);
            out.push('"');
        } else {
            out.push(' ');
            out.push_str(k);
            out.push_str("=\"");
            push_html_escaped(out, v);
            out.push('"');
        }
    }
}

fn item_has_task_marker(item: &Value) -> bool {
    let Some(first_block) = item.as_array().and_then(|blocks| blocks.first()) else {
        return false;
    };
    if !matches!(tag_of(first_block), Some("Plain" | "Para")) {
        return false;
    }
    first_block
        .get("c")
        .and_then(Value::as_array)
        .is_some_and(|inlines| strip_task_prefix(inlines).is_some())
}

fn strip_task_prefix(inlines: &[Value]) -> Option<(bool, &[Value])> {
    let first = inlines.first()?;
    if tag_of(first) != Some("Str") {
        return None;
    }
    let checked = match first.get("c").and_then(Value::as_str)? {
        "\u{2612}" => true,
        "\u{2610}" => false,
        _ => return None,
    };
    let rest = if inlines.get(1).and_then(tag_of) == Some("Space") {
        &inlines[2..]
    } else {
        &inlines[1..]
    };
    Some((checked, rest))
}

/// Renders TeX math as lightweight semantic MathML (with zero JS dependency).
fn write_math_html(out: &mut String, tex: &str, display: bool) {
    let mode = if display { "block" } else { "inline" };
    let _ = write!(
        out,
        "<math display=\"{mode}\" xmlns=\"http://www.w3.org/1998/Math/MathML\"><semantics><mrow>"
    );
    write_mathml_tokens(out, tex.trim());
    out.push_str("</mrow><annotation encoding=\"application/x-tex\">");
    push_html_escaped(out, tex);
    out.push_str("</annotation></semantics></math>");
}

fn write_mathml_tokens(out: &mut String, tex: &str) {
    let chars: Vec<char> = tex.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let base_start = i;
        let base = read_mathml_atom(&chars, &mut i);
        if i < chars.len() && (chars[i] == '^' || chars[i] == '_') {
            let mut sup: Option<String> = None;
            let mut sub: Option<String> = None;
            while i < chars.len() && (chars[i] == '^' || chars[i] == '_') {
                let kind = chars[i];
                i += 1;
                let arg = read_mathml_atom(&chars, &mut i);
                if kind == '^' {
                    sup = Some(arg);
                } else {
                    sub = Some(arg);
                }
            }
            match (sub, sup) {
                (Some(sub), Some(sup)) => {
                    let _ = write!(out, "<msubsup>{base}{sub}{sup}</msubsup>");
                }
                (Some(sub), None) => {
                    let _ = write!(out, "<msub>{base}{sub}</msub>");
                }
                (None, Some(sup)) => {
                    let _ = write!(out, "<msup>{base}{sup}</msup>");
                }
                (None, None) => out.push_str(&base),
            }
        } else {
            if i == base_start {
                i += 1;
            }
            out.push_str(&base);
        }
    }
}

fn read_mathml_atom(chars: &[char], i: &mut usize) -> String {
    while *i < chars.len() && chars[*i].is_whitespace() {
        *i += 1;
    }
    if *i >= chars.len() {
        return String::new();
    }
    let ch = chars[*i];
    if ch == '{' {
        *i += 1;
        let mut depth = 1_usize;
        let start = *i;
        while *i < chars.len() && depth > 0 {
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
        let inner: String = chars[start..*i].iter().collect();
        if *i < chars.len() && chars[*i] == '}' {
            *i += 1;
        }
        let mut buf = String::from("<mrow>");
        write_mathml_tokens(&mut buf, &inner);
        buf.push_str("</mrow>");
        return buf;
    }
    if ch == '\\' {
        *i += 1;
        let start = *i;
        while *i < chars.len() && chars[*i].is_ascii_alphabetic() {
            *i += 1;
        }
        if *i == start && *i < chars.len() {
            let sym = chars[*i];
            *i += 1;
            let mut buf = String::from("<mo>");
            push_html_escaped(&mut buf, &sym.to_string());
            buf.push_str("</mo>");
            return buf;
        }
        let cmd: String = chars[start..*i].iter().collect();
        if cmd == "frac" {
            let num = read_mathml_atom(chars, i);
            let den = read_mathml_atom(chars, i);
            return format!("<mfrac>{num}{den}</mfrac>");
        }
        if cmd == "sqrt" {
            let inner = read_mathml_atom(chars, i);
            return format!("<msqrt>{inner}</msqrt>");
        }
        let mut buf = String::from("<mi>");
        push_html_escaped(&mut buf, &cmd);
        buf.push_str("</mi>");
        return buf;
    }
    if ch.is_ascii_digit() {
        let start = *i;
        while *i < chars.len() && (chars[*i].is_ascii_digit() || chars[*i] == '.') {
            *i += 1;
        }
        let num: String = chars[start..*i].iter().collect();
        return format!("<mn>{num}</mn>");
    }
    if ch.is_alphabetic() {
        *i += 1;
        let mut buf = String::from("<mi>");
        push_html_escaped(&mut buf, &ch.to_string());
        buf.push_str("</mi>");
        return buf;
    }
    *i += 1;
    let mut buf = String::from("<mo>");
    push_html_escaped(&mut buf, &ch.to_string());
    buf.push_str("</mo>");
    buf
}

fn read_stylesheet(sheet: &Path, resource_paths: &[PathBuf]) -> Option<String> {
    if sheet.is_file() {
        return std::fs::read_to_string(sheet).ok();
    }
    for base in resource_paths {
        let candidate = base.join(sheet);
        if candidate.is_file() {
            return std::fs::read_to_string(candidate).ok();
        }
    }
    None
}

fn resolve_local_resource(url: &str, resource_paths: &[PathBuf]) -> Option<PathBuf> {
    if url.is_empty()
        || url.starts_with("data:")
        || url.starts_with("http://")
        || url.starts_with("https://")
        || url.starts_with('#')
    {
        return None;
    }
    let clean = url.split(['?', '#']).next().unwrap_or(url);
    let decoded = percent_decode_path(clean);
    let rel = Path::new(&decoded);
    if rel.is_absolute()
        || rel.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return None;
    }
    for base in resource_paths {
        let candidate = base.join(rel);
        if let Ok(meta) = std::fs::metadata(&candidate)
            && meta.is_file()
            && meta.len() <= MAX_EMBED_BYTES
        {
            return Some(candidate);
        }
    }
    None
}

fn try_embed_data_uri(url: &str, resource_paths: &[PathBuf]) -> Option<String> {
    let path = resolve_local_resource(url, resource_paths)?;
    let bytes = std::fs::read(&path).ok()?;
    let mime = mime_for_path(&path);
    Some(format!("data:{mime};base64,{}", encode_base64(&bytes)))
}

fn embed_raw_media_src(raw: &str, resource_paths: &[PathBuf]) -> String {
    let Some(idx) = raw.find("src=\"") else {
        return raw.to_owned();
    };
    let start = idx + 5;
    let Some(rel_end) = raw[start..].find('"') else {
        return raw.to_owned();
    };
    let src = &raw[start..start + rel_end];
    if let Some(data_uri) = try_embed_data_uri(src, resource_paths) {
        let mut out = String::with_capacity(raw.len() + data_uri.len());
        out.push_str(&raw[..start]);
        out.push_str(&data_uri);
        out.push_str(&raw[start + rel_end..]);
        out
    } else {
        raw.to_owned()
    }
}

fn mime_for_path(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("bmp") => "image/bmp",
        Some("svg") => "image/svg+xml",
        Some("ico") => "image/x-icon",
        Some("avif") => "image/avif",
        Some("mp3") => "audio/mpeg",
        Some("wav") => "audio/wav",
        Some("ogg") => "audio/ogg",
        Some("m4a") => "audio/mp4",
        Some("flac") => "audio/flac",
        Some("mp4") => "video/mp4",
        Some("webm") => "video/webm",
        Some("mov") => "video/quicktime",
        _ => "application/octet-stream",
    }
}
