//! Verifies native pure-Rust HTML, Static Site, Markdown, and Plain writers
//! (0 Pandoc spawns) and lazy per-format runtime verification.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::time::{Duration, Instant};

use pica_export::{
    AstOptions, BundledEnvironment, CancelToken, ExportEnvironment, ExportFormat, ExportRequest,
    ExportRuntime, ExportTheme, ReadyRuntime, SiteJob, collect_listed_files, collect_pages,
    collect_visibility, prepare_export, run_export, to_pandoc,
};
use pica_markdown::{CustomSyntaxRuleSet, DialectFlags, SyntaxTree};
use pica_workspace::{WorkspaceConfig, WorkspaceSession};
use tempfile::TempDir;

const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0xDA, 0x63, 0xF8, 0xFF, 0xFF, 0x3F,
    0x00, 0x05, 0xFE, 0x02, 0xFE, 0xA7, 0x35, 0x81, 0x84, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E,
    0x44, 0xAE, 0x42, 0x60, 0x82,
];

#[test]
fn native_html_renders_kitchen_sink_and_embeds_resources_with_zero_pandoc() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("图 🙂.png"), PNG).unwrap();
    let markdown = "\
---
title: Real 中文
---

# Heading

Some *emphasis*, **bold**, ~~strike~~, ==mark==, `code()`, and $x^2$.

| a | b |
|---|--:|
| 1 | 2 |

- [x] done
- [ ] todo

<script>alert(1)</script>

<div onclick=\"evil()\">safe html</div>

![local](%E5%9B%BE%20%F0%9F%99%82.png)

![remote](http://127.0.0.1:9/private.png)

```mermaid
graph TD; A-->B
```

Note[^1].

[^1]: Footnote body.
";
    let tree = SyntaxTree::parse(markdown, DialectFlags::pica());
    let prepared = prepare_export(
        &tree,
        markdown,
        dir.path(),
        ExportFormat::Html,
        ExportTheme::Dark,
    )
    .unwrap();

    // ReadyRuntime::native() has no Pandoc or Typst binary paths at all.
    let runtime = ReadyRuntime::native();
    let output = dir.path().join("out.html");
    run_export(
        &runtime,
        &ExportRequest {
            document: prepared.document(),
            format: ExportFormat::Html,
            output: &output,
            standalone: true,
            resource_paths: prepared.resource_paths(),
            stylesheets: prepared.stylesheets(),
            embed_resources: true,
            staging_root: None,
            metadata: &[],
            timeout: Duration::from_secs(30),
            cancel: None,
        },
    )
    .unwrap();

    let html = fs::read_to_string(&output).unwrap();
    assert!(html.contains("<title>Real 中文</title>"), "{html}");
    assert!(html.contains("<h1 id=\"heading\">Heading</h1>"), "{html}");
    assert!(html.contains("<em>emphasis</em>"), "{html}");
    assert!(html.contains("<strong>bold</strong>"), "{html}");
    assert!(html.contains("<del>strike</del>"), "{html}");
    assert!(html.contains("<span class=\"mark\">mark</span>"), "{html}");
    assert!(html.contains("<table"), "{html}");
    assert!(html.contains("text-align: right;"), "{html}");
    assert!(
        html.contains("<math display=\"inline\"")
            && html.contains("<msup><mi>x</mi><mn>2</mn></msup>"),
        "{html}"
    );
    assert!(html.contains("class=\"task-list\""), "{html}");
    assert!(html.contains("<div>safe html</div>"), "{html}");
    assert!(
        !html.contains("<script") && !html.contains("onclick"),
        "{html}"
    );
    assert!(
        !html.contains("127.0.0.1") && html.contains("remote"),
        "{html}"
    );
    assert!(html.contains("data:image/png;base64,"), "{html}");
    assert!(html.contains("data:image/svg+xml;base64,"), "{html}");
    assert!(html.contains("color-scheme:dark"), "{html}");
    assert!(!html.contains(".pica-generated/"), "{html}");
    assert!(html.contains("Footnote body."), "{html}");
}

#[test]
fn native_markdown_and_plain_render_with_zero_pandoc() {
    let dir = TempDir::new().unwrap();
    let markdown = "\
---
title: Doc
---

# 标题

段落包含 *斜体*、**粗体**、[链接](https://example.com) 与脚注[^1]。

- 第一项
- 第二项

```rust
fn main() {}
```

[^1]: 说明内容。
";
    let tree = SyntaxTree::parse(markdown, DialectFlags::pica());
    let doc = to_pandoc(&tree, markdown, &AstOptions::default());
    let runtime = ReadyRuntime::native();

    let md_out = dir.path().join("out.md");
    run_export(
        &runtime,
        &ExportRequest {
            document: &doc,
            format: ExportFormat::Markdown,
            output: &md_out,
            standalone: true,
            resource_paths: &[],
            stylesheets: &[],
            embed_resources: false,
            staging_root: None,
            metadata: &[],
            timeout: Duration::from_secs(30),
            cancel: None,
        },
    )
    .unwrap();
    let md = fs::read_to_string(&md_out).unwrap();
    assert!(md.contains("title: Doc"), "{md}");
    assert!(md.contains("# 标题"), "{md}");
    assert!(md.contains("*斜体*"), "{md}");
    assert!(md.contains("**粗体**"), "{md}");
    assert!(md.contains("[链接](https://example.com)"), "{md}");
    assert!(md.contains("[^1]: 说明内容。"), "{md}");

    let txt_out = dir.path().join("out.txt");
    run_export(
        &runtime,
        &ExportRequest {
            document: &doc,
            format: ExportFormat::Plain,
            output: &txt_out,
            standalone: true,
            resource_paths: &[],
            stylesheets: &[],
            embed_resources: false,
            staging_root: None,
            metadata: &[],
            timeout: Duration::from_secs(30),
            cancel: None,
        },
    )
    .unwrap();
    let txt = fs::read_to_string(&txt_out).unwrap();
    assert!(txt.contains("标题"), "{txt}");
    assert!(txt.contains("斜体"), "{txt}");
    assert!(txt.contains("fn main() {}"), "{txt}");
    assert!(txt.contains("[1] 说明内容。"), "{txt}");
}

#[test]
fn native_static_site_builds_pages_folder_cards_and_404_with_zero_runtime() {
    let ws = TempDir::new().unwrap();
    fs::create_dir_all(ws.path().join("指南")).unwrap();
    fs::write(
        ws.path().join("首页.md"),
        "# 首页\n\n前往 [入门](指南/入门%20文档.md#安装) 与脚注[^1]。\n\n[^1]: 首页脚注。\n",
    )
    .unwrap();
    fs::write(
        ws.path().join("指南/入门 文档.md"),
        "---\ntitle: 入门文档\n---\n\n## 安装\n\n[回首页](../首页.md)\n",
    )
    .unwrap();

    let session = WorkspaceSession::open_unwatched(ws.path(), WorkspaceConfig::default()).unwrap();
    let out_dir = TempDir::new().unwrap();
    let site_dir = out_dir.path().join("site");

    // Even with a nonexistent export-runtime directory, native HTML succeeds!
    let env = BundledEnvironment::at(out_dir.path().join("no-such-runtime"));
    let status = env.status_for_format(ExportFormat::Html);
    let runtime = status
        .ready()
        .expect("native HTML needs zero external tools");

    let report = SiteJob {
        root: session.root().to_path_buf(),
        pages: collect_pages(&session).unwrap(),
        visibility: collect_visibility(&session).unwrap(),
        listed_files: collect_listed_files(&session).unwrap(),
        output: site_dir.clone(),
        title: "文档站".to_owned(),
        theme: ExportTheme::Light,
        base_url: Some("https://example.org/docs/".to_owned()),
        nojekyll: true,
        strict: true,
        timeout: Duration::from_secs(30),
        note_css: String::new(),
        custom_syntax: CustomSyntaxRuleSet::default(),
    }
    .run(&env, runtime, &CancelToken::new(), &mut |_| {})
    .unwrap();

    assert_eq!(report.pages, 2);
    assert!(report.issues.is_empty(), "{:?}", report.issues);

    let index_html = fs::read_to_string(site_dir.join("index.html")).unwrap();
    assert!(index_html.contains("<!DOCTYPE html>"), "{index_html}");
    assert!(index_html.contains("pica-card-folder"), "{index_html}");
    assert!(index_html.contains("pica-card-note"), "{index_html}");
    assert!(
        index_html.contains("<link rel=\"stylesheet\""),
        "{index_html}"
    );

    let home_html = fs::read_to_string(site_dir.join("首页.html")).unwrap();
    assert!(home_html.contains("pica-article"), "{home_html}");
    assert!(home_html.contains("首页脚注。"), "{home_html}");
    assert!(
        home_html.contains(
            "href=\"%E6%8C%87%E5%8D%97/%E5%85%A5%E9%97%A8%20%E6%96%87%E6%A1%A3.html#安装\""
        ),
        "{home_html}"
    );

    let not_found = fs::read_to_string(site_dir.join("404.html")).unwrap();
    assert!(not_found.contains("Page not found"), "{not_found}");
    assert!(not_found.contains("/docs/index.html"), "{not_found}");
}

#[cfg(unix)]
#[test]
fn native_mode_keeps_html_md_plain_zero_pandoc_and_routes_pdf_typst_docx_through_bundled_tools() {
    use pica_export::testing::{FakeRuntime, RECORDER, TYPST_RECORDER};

    let fake = FakeRuntime::new_native_mode(RECORDER, TYPST_RECORDER).unwrap();
    let tools = fake.bin();
    let rt = fake.runtime();
    let out = TempDir::new().unwrap();
    let md = "# Native vs Bundled\n\nBody with *emphasis* and $E = mc^2$.\n";
    let tree = SyntaxTree::parse(md, DialectFlags::pica());
    let doc = to_pandoc(&tree, md, &AstOptions::default());

    // 1. HTML, Markdown, and Plain run natively in Rust with 0 Pandoc spawns.
    for (fmt, ext) in [
        (ExportFormat::Html, "html"),
        (ExportFormat::Markdown, "md"),
        (ExportFormat::Plain, "txt"),
    ] {
        let ready = rt.status_for_format(fmt).ready().cloned().unwrap();
        let target = out.path().join(format!("doc.{ext}"));
        run_export(
            &ready,
            &ExportRequest {
                document: &doc,
                format: fmt,
                output: &target,
                standalone: true,
                resource_paths: &[],
                stylesheets: &[],
                embed_resources: false,
                staging_root: None,
                metadata: &[],
                timeout: Duration::from_secs(30),
                cancel: None,
            },
        )
        .unwrap();
    }
    assert!(
        !tools.join("args.txt").exists(),
        "HTML/Markdown/Plain must NOT spawn Pandoc"
    );
    assert!(
        !tools.join("typst-args.txt").exists(),
        "HTML/Markdown/Plain must NOT spawn Typst"
    );

    // 2. Typst uses bundled Pandoc (`--to=typst`) and never spawns Typst.
    let typst_ready = rt
        .status_for_format(ExportFormat::Typst)
        .ready()
        .cloned()
        .unwrap();
    let typ_out = out.path().join("doc.typ");
    run_export(
        &typst_ready,
        &ExportRequest {
            document: &doc,
            format: ExportFormat::Typst,
            output: &typ_out,
            standalone: true,
            resource_paths: &[],
            stylesheets: &[],
            embed_resources: false,
            staging_root: None,
            metadata: &[],
            timeout: Duration::from_secs(30),
            cancel: None,
        },
    )
    .unwrap();
    let typst_pandoc_args = fs::read_to_string(tools.join("args.txt")).unwrap();
    assert!(
        typst_pandoc_args.contains("--to=typst"),
        "Typst export must route through bundled Pandoc: {typst_pandoc_args}"
    );
    assert!(
        !tools.join("typst-args.txt").exists(),
        "Typst export must NOT spawn Typst compiler"
    );
    fs::remove_file(tools.join("args.txt")).unwrap();

    // 3. PDF uses bundled Pandoc (Stage 1 `--to=typst`) -> bundled Typst (Stage 2).
    let pdf_fake = FakeRuntime::new_native_mode(RECORDER, TYPST_RECORDER).unwrap();
    let pdf_tools = pdf_fake.bin();
    let pdf_ready = pdf_fake
        .runtime()
        .status_for_format(ExportFormat::Pdf)
        .ready()
        .cloned()
        .unwrap();
    let staging = TempDir::new().unwrap();
    let pdf_out = out.path().join("doc.pdf");
    run_export(
        &pdf_ready,
        &ExportRequest {
            document: &doc,
            format: ExportFormat::Pdf,
            output: &pdf_out,
            standalone: true,
            resource_paths: &[],
            stylesheets: &[],
            embed_resources: false,
            staging_root: Some(staging.path()),
            metadata: &[],
            timeout: Duration::from_secs(30),
            cancel: None,
        },
    )
    .unwrap();
    let pdf_pandoc_args = fs::read_to_string(pdf_tools.join("args.txt")).unwrap();
    assert!(
        pdf_pandoc_args.contains("--to=typst"),
        "PDF stage 1 must route through bundled Pandoc: {pdf_pandoc_args}"
    );
    assert!(
        pdf_tools.join("typst-args.txt").exists(),
        "PDF stage 2 must spawn bundled Typst"
    );
    assert_eq!(fs::read(&pdf_out).unwrap(), b"%PDF-fake");

    // 4. DOCX uses offline Pandoc.
    let docx_ready = rt
        .status_for_format(ExportFormat::Docx)
        .ready()
        .cloned()
        .unwrap();
    let docx_out = out.path().join("doc.docx");
    run_export(
        &docx_ready,
        &ExportRequest {
            document: &doc,
            format: ExportFormat::Docx,
            output: &docx_out,
            standalone: true,
            resource_paths: &[],
            stylesheets: &[],
            embed_resources: false,
            staging_root: None,
            metadata: &[],
            timeout: Duration::from_secs(30),
            cancel: None,
        },
    )
    .unwrap();
    assert!(
        tools.join("args.txt").exists(),
        "DOCX must use offline Pandoc"
    );
}

#[cfg(unix)]
#[test]
fn lazy_per_format_verification_hashes_and_runs_only_the_needed_tools() {
    use pica_export::testing::{FakeRuntime, RECORDER, TYPST_RECORDER};

    // 1. Native formats require zero runtime presence; PDF/Typst/DOCX fail closed.
    let missing_dir = TempDir::new().unwrap();
    let missing_rt = ExportRuntime::at(missing_dir.path().join("absent"));
    for fmt in [
        ExportFormat::Html,
        ExportFormat::Markdown,
        ExportFormat::Plain,
    ] {
        assert!(
            missing_rt.status_for_format(fmt).ready().is_some(),
            "{fmt:?} must be ready without external binaries"
        );
    }
    for fmt in [
        ExportFormat::Pdf,
        ExportFormat::Typst,
        ExportFormat::Docx,
        ExportFormat::Epub,
        ExportFormat::Odt,
        ExportFormat::Rtf,
        ExportFormat::Latex,
        ExportFormat::Pptx,
    ] {
        assert!(
            missing_rt.status_for_format(fmt).ready().is_none(),
            "{fmt:?} must require the bundled runtime"
        );
    }

    // 2. Corrupting bin/typst and fonts does NOT break verify_pandoc() or
    //    Typst/DOCX status_for_format(), while full PDF status fails closed.
    let fake_pandoc = FakeRuntime::new_native_mode(RECORDER, TYPST_RECORDER).unwrap();
    fs::write(fake_pandoc.root.join("bin/typst"), b"corrupt-typst").unwrap();
    fs::write(
        fake_pandoc.root.join("fonts/Test-Regular.otf"),
        b"corrupt-font",
    )
    .unwrap();
    let rt_pandoc = fake_pandoc.runtime();
    assert!(
        rt_pandoc.verify_pandoc().ready().is_some(),
        "verify_pandoc must skip hashing/spawning Typst and fonts"
    );
    assert!(
        rt_pandoc
            .status_for_format(ExportFormat::Typst)
            .ready()
            .is_some(),
        "Typst status_for_format must use Pandoc-only verification"
    );
    assert!(
        rt_pandoc
            .status_for_format(ExportFormat::Docx)
            .ready()
            .is_some(),
        "DOCX status_for_format must use Pandoc-only verification"
    );
    assert!(
        rt_pandoc
            .status_for_format(ExportFormat::Pdf)
            .ready()
            .is_none(),
        "PDF status_for_format must run full verification and detect corrupt Typst/fonts"
    );

    // 3. Corrupting bin/pandoc fails closed for Pandoc-only AND PDF verification.
    let fake_corrupt_pandoc = FakeRuntime::new_native_mode(RECORDER, TYPST_RECORDER).unwrap();
    fs::write(
        fake_corrupt_pandoc.root.join("bin/pandoc"),
        b"corrupt-pandoc",
    )
    .unwrap();
    let rt_corrupt_pandoc = fake_corrupt_pandoc.runtime();
    assert!(
        rt_corrupt_pandoc.verify_pandoc().ready().is_none(),
        "verify_pandoc must detect corrupt Pandoc"
    );
    assert!(
        rt_corrupt_pandoc
            .status_for_format(ExportFormat::Typst)
            .ready()
            .is_none(),
        "Typst must fail closed when Pandoc is corrupt"
    );
    assert!(
        rt_corrupt_pandoc
            .status_for_format(ExportFormat::Pdf)
            .ready()
            .is_none(),
        "PDF must fail closed when Pandoc is corrupt"
    );

    // 4. Corrupting template.typst fails closed for verify_pandoc() as well.
    let fake_corrupt_tpl = FakeRuntime::new_native_mode(RECORDER, TYPST_RECORDER).unwrap();
    fs::write(
        fake_corrupt_tpl
            .root
            .join("pandoc-data/templates/template.typst"),
        b"corrupt-template",
    )
    .unwrap();
    assert!(
        fake_corrupt_tpl.runtime().verify_pandoc().ready().is_none(),
        "verify_pandoc must detect corrupt template.typst"
    );
}

#[test]
fn native_50_page_static_site_is_fast() {
    let ws = TempDir::new().unwrap();
    for folder in 0..5 {
        let dir = ws.path().join(format!("section-{folder}"));
        fs::create_dir_all(&dir).unwrap();
        for idx in 0..10 {
            let content = format!(
                "---\ntitle: Page {folder}-{idx}\n---\n\n# Heading {folder}.{idx}\n\n\
                 Paragraph with **bold**, *italic*, `code`, and $x^2 + y^2 = z^2$.\n\n\
                 | Col A | Col B |\n|---|---:|\n| {folder} | {idx} |\n\n\
                 - Item 1\n- Item 2\n"
            );
            fs::write(dir.join(format!("page-{idx}.md")), content).unwrap();
        }
    }
    let session = WorkspaceSession::open_unwatched(ws.path(), WorkspaceConfig::default()).unwrap();
    let out_dir = TempDir::new().unwrap();
    let site_dir = out_dir.path().join("site");
    let env = BundledEnvironment::at(out_dir.path().join("no-runtime"));
    let runtime = env
        .status_for_format(ExportFormat::Html)
        .ready()
        .cloned()
        .unwrap();

    let started = Instant::now();
    let report = SiteJob {
        root: session.root().to_path_buf(),
        pages: collect_pages(&session).unwrap(),
        visibility: collect_visibility(&session).unwrap(),
        listed_files: collect_listed_files(&session).unwrap(),
        output: site_dir.clone(),
        title: "Bench Site".to_owned(),
        theme: ExportTheme::Light,
        base_url: Some("https://example.org/".to_owned()),
        nojekyll: true,
        strict: true,
        timeout: Duration::from_secs(30),
        note_css: String::new(),
        custom_syntax: CustomSyntaxRuleSet::default(),
    }
    .run(&env, &runtime, &CancelToken::new(), &mut |_| {})
    .unwrap();
    let elapsed = started.elapsed();
    assert_eq!(report.pages, 50);
    // 50 pages + 6 folder pages + 404.html = 57 HTML files rendered natively.
    eprintln!(
        "native 50-page static site (57 HTML pages): {:.2} ms",
        elapsed.as_secs_f64() * 1000.0
    );
    assert!(
        elapsed < Duration::from_secs(5),
        "50-page native site should finish well under 5s, took {elapsed:?}"
    );
}
