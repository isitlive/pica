# Backup, Sync, Export & Publishing

Finishing a manuscript is only half the workflow. Pica bundles everything from local writing statistics and disk cleanup to content-addressed deduplicated backup, offline multi-format publishing, and static site generation—with zero cloud account lock-in.

---

## 1. Status-Bar Statistics Popover × Files & Storage Maintenance

`v1.4.2` cleanly separates quick read-only writing metrics from occasional disk maintenance, keeping all usage data strictly on your machine:

- **Compact status-bar Statistics popover**: Click the word count / reading time readout in the bottom status bar to inspect current document counts (including unsaved edits), 7-day writing activity, and workspace totals without leaving your prose.
- **One-click jump to maintenance**: Click **`Manage Storage…`** at the bottom of the popover (or open **Settings → Files & Storage**) to view the directory line-count donut chart, inspect `.pica-assets` breakdown, and run:
  - **Scattered media collection**: Preview first, keep originals by default, preserve BOM/newlines/query params when rewriting links (`pica media collect --dry-run --keep-originals`);
  - **Orphan media GC**: Safely prune unreferenced files in `.pica-assets/` (`pica media gc --dry-run`);
  - **Empty folder cleanup**: Remove nested empty directories while strictly protecting `.git`, `.pica-*`, hidden folders, and symlinks (`pica clean --dry-run`).

<PicaShot
  light="/images/stats-popover-light.png"
  dark="/images/stats-popover-dark.png"
  alt="Pica status-bar Usage Statistics popover (light)"
  alt-dark="Pica status-bar Usage Statistics popover (dark)"
  caption="Clicking the status-bar word count opens a compact Usage Statistics popover without leaving the document; click Manage Storage… to open Files & Storage maintenance."
/>

---

## 2. Content-Addressed Deduplicated Backup & Sync (`pica-sync`)

Instead of exposing a noisy Git sidebar, Pica enables the official `backup_sync` plugin by default:

- **Fast local snapshots out of the box**: Deduplicated unencrypted snapshots to `Documents/Pica Backups/<workspace>` manually (`BackupNow` / `SyncNow`) or silently on schedule;
- **Zero resident snapshot bloat**: Snapshot metadata loads lazily on demand—even 10,000 files across 15 snapshots keep startup snapshot heap at `0 B`;
- **Open object storage & WebDAV**: Sync to AWS S3, Cloudflare R2, Aliyun OSS, MinIO, or WebDAV with optional **ChaCha20-Poly1305 client-side end-to-end encryption**;
- **Full history & CLI parity**: Browse and restore any historical snapshot, prune orphan chunks, or automate everything through `pica backup`.

---

## 3. Pandoc-Free Portable Markdown & Batch Export Engine

Share clean Markdown with collaborators or external repos without invoking any external toolchain:

```bash
# Pandoc-free portable Markdown: downgrade custom blocks, expand glossary, copy & rewrite media
pica export note.md \
  --to markdown --portable \
  --assets-dir ./dist/assets \
  --split-media-by-kind \
  --glossary-mode footnotes

# Concurrent workspace batch export with content-hashed shared assets & incremental skipping
pica export --workspace --all \
  --to markdown --portable \
  --shared-assets-dir ./dist/assets \
  --incremental --jobs 4 --dry-run --json
```

`pica-export::batch` supports directory mirroring or `--flat --collision suffix`, `.gitignore`/`.picaignore`/draft/tag filters, cross-note link policies (`rewrite` / `plain` / `strict`), and atomic staging directories.

---

## 4. Bundled Offline Multi-Format Publishing

All non-Markdown exports (HTML, PDF, DOCX, EPUB, Typst, LaTeX, PPTX, and more) run through a **two-stage offline pipeline**:

1. Pica emits standard Pandoc JSON AST directly from the internal `pica-markdown` CST (external tools never re-parse your Markdown);
2. The bundled, pinned **Pandoc 3.14**, **Typst 0.15.1**, and **Noto Sans SC (Regular + Bold)** render the output completely offline.

Security guarantees:
- Subprocesses launch with cleared environments and a dead proxy (`127.0.0.1:9`), while Typst `@preview` imports are statically rejected—**zero network access, zero `PATH` scanning**;
- The Export drawer header includes an always-ready **Recheck** button (full runtime audit lives in **Settings → About**), and completed exports trigger a top-center toast with **Reveal in File Manager**.

::: tip Color Emoji in PDF Exports
To honor our strict official-release-only supply chain, the bundled PDF fonts are Noto Sans SC (Regular + Bold) plus Typst's embedded DejaVu Sans Mono and New Computer Modern Math. Third-party color emoji fonts are not bundled; Pica surfaces a clear notice when exporting documents containing color emoji to PDF.
:::

---

## 5. Unified Publish Center, Static Sites & Feishu Sync

- **Static docs sites (`site_publishing` / `pica export-site`)**: Builds light/dark static sites with sidebar trees, folder cards, and breadcrumbs using a shared `.pica-cache/site-html/` cache. Respects `.pica-site.toml` and `draft: true` / `publish: false` frontmatter, and embeds your Syntax Studio typography and custom block rules directly into the generated stylesheet.
- **Modal Publish Center & GitHub Docs (`github` / `pica publish-site`)**: Drives local site builds and GitHub Pages deployments from one modal `PublishCenter` (with consistent `← Back` navigation), Device-Flow OAuth, keychain tokens, a restricted internal Git runner (`core.hooksPath=/dev/null`, argv arrays only), and top-level `Pull` / `Push` commands.
- **Feishu Cloud Sync (`feishu`)**: Bidirectional three-way merge for native `.md` and online Docx files via `pica-lark`, with inline CLI path configuration.
