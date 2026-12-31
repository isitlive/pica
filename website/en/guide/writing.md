# Writing, Rich Blocks & Live Layout

Pica's editor canvas is not a wrapped web rich-text control. Every paragraph, formula, table cell, and diagram is rendered directly on the GPU from an immutable copy-on-write `Rope` and one lossless incremental Green/Red CST, anchored directly to exact UTF-8 byte offsets.

<PicaShot
  light="/images/workbench-light.png"
  dark="/images/workbench-dark.png"
  alt="Pica live Markdown editing and rich content (light theme)"
  alt-dark="Pica live Markdown editing and rich content (dark theme)"
  caption="One note combining a local SVG diagram, a 2D GFM table with inline RaTeX math, structured prose, a quiet right outline, and the unified zero-shift status bar."
/>

---

## 1. Three Projection Modes: Live, Source & Reading

Switch modes instantly from the **bottom-left status bar** in single-pane view (or per split pane header in multi-pane splits), stored independently per pane:

- **Live Preview**: Editorial typography by default; Markdown delimiters reveal cleanly when your caret enters a line or inline span and collapse seamlessly when you move on.
- **Source**: Exact raw Markdown with a monospace line-number rail for inspecting complex syntax or fine-grained edits.
- **Reading**: Distraction-free reading mode that **shares the exact blank-line and paragraph-spacing formula with Live**, delivering 1:1 vertical layout with zero jump when toggling. Full folding support for headings, `:::fold`, `:::proof`, and callouts stays active, and workspace Reading mode keeps search and source copy available.

---

## 2. Contextual Assistance That Stays Out of Your Way

### Uniform-Height Selection, Raw Markdown Copy & Floating Selection Bar

Selecting across mixed CJK, Latin, bold, inline code, and math renders as a **single uniform-height continuous highlight** (zero stepped heights or overlapping seams) and summons a compact floating toolbar centered at the bottom of the active document pane:

- **Default copy emits pure Markdown source**: Pressing <kbd>⌘C</kbd> / <kbd>Ctrl+C</kbd> or clicking the leftmost **Copy** button on the selection bar writes exact raw Markdown source directly to the clipboard with no unwanted rich HTML wrapper;
- **Automatically hidden** during mouse dragging and IME composition so it never covers words you are actively selecting;
- **Adaptive narrow layout**: Inline code, strikethrough, and heading controls fold neatly into an overflow `•••` menu in narrow splits;
- Workspace Reading mode trims the toolbar to Copy and Search; single-file Reading hides it completely.

### Smart Pairing & IME Safety

- Typing `*`, `~`, `=`, `$`, `` ` ``, or paired Latin/CJK brackets and quotes wraps the active selection cleanly;
- Auto-pairing and fence/math completion automatically freeze during CJK IME preedit so candidate selection is never interrupted.

### Borderless Caret Pill & Configurable Compact Status-Bar IME Mapping

Powered by Rune's native input-source and conversion-mode hooks:

- **Borderless above-caret micro badge**: Briefly pulses a clean, borderless `中` or `A` above your caret on language switches and tucks away as soon as you type (honors OS Reduce Motion). Configure visibility (`Off` / `On Switch` / `Always`) and placement (`Follow Caret` / `Editor Corner`) in **Settings → Editor**.
- **Configurable compact status-bar readout with 0px shift**: Displays compact tokens (`EN`, `中`, `日`, `한`, `EN ⇧`, `EN ⇪`) by default with the full localized name in the hover tooltip, customizable with presets, language/modifier tokens, and per-engine short badges (e.g., `wetype`, `rime`) under **Settings → Editor → Status bar IME display mapping**. Anchored flush against the flexible spacer, holding `Shift` or switching input modes expands exclusively leftward—guaranteeing **0px horizontal shift** for word count, cursor coordinates, Agent status, and the notification bell.

### Zero-Jitter Margin Line Rail & Heading Badges

Rendered in the page margin via `ResolvedPageRail` without shrinking your reading column:

- **Source line rail**: `Off` / `Quiet Follow` (default) / `Subtle Always`, auto-yielding below `420pt` pane width; click any line number to copy `file:line`;
- **Heading badges**: Show inline right of headings, fold into the left margin, or hide completely.

---

## 3. Native Rich Blocks

### RaTeX Mathematics

- Inline `$...$`, display `$$...$$`, and `\[...\]` math rendered directly in native Rust;
- Standalone display equations receive automatic right-aligned numbering `(1)`, `(2)` and honor `\tag{...}`;
- Live editing previews dock smartly around the active expression without covering the source line under your caret.

### Native GPU Vector Mermaid

- Pure-Rust `rune-mermaid` renders flowcharts, sequence diagrams, state machines, class diagrams, and Gantt charts directly on the GPU—no headless browser or JS runtime;
- Interactive zoom and pan with automatic light/dark theme alignment.

### Continuous-Flow 2D GFM Tables

- Edit cells in place with inline RaTeX math, inline code, and footnotes;
- Row/column menus add, delete, or re-align columns in one click;
- Press <kbd>Tab</kbd> or <kbd>Enter</kbd> in the final cell to append a new row seamlessly.

### 80+ Language Pure-Rust Highlighting & Extended Blocks

- Asynchronous pure-Rust `rune-highlights` across 80+ languages with line numbers and one-click copy;
- YAML/TOML frontmatter, `==highlight==`, super/subscripts, callouts, `[^id]` footnotes, and customizable `:::fold` / `:::proof` containers;
- Inline width syntax `![alt|480](...)` and `<img width>`, plus click-to-adjust `ImagePropsPopover`.

---

## 4. Lossless Formatting & 22 Parallel Diagnostics

### Single-Transaction Undoable Formatting

Press <kbd>⇧⌥F</kbd> (Windows/Linux <kbd>Shift+Alt+F</kbd>) or run `pica format`. Powered by the same `pica-markdown` CST and fully undoable with one `Mod+Z`:

- **Level 1 (strictly semantic-preserving)**: CJK/Emoji/math-aware table alignment, clean block spacing, normalized blockquotes/lists, and optional CJK-Latin spacing;
- **Level 2 (safe structural cleanup)**: Pad ragged table rows, normalize list markers/numbering, fix CJK emphasis boundaries, and auto-promote nested code fences;
- Supports scoped `--block-ref '#3~k7f2'` formatting so untouched sections keep clean Git diffs.

### 22 Diagnostics & Smooth Bottom Problems Drawer

Multi-core sharded scanning with `(mtime, size)` caching and a reverse local-asset dependency map (deleting or renaming a referenced image invalidates cleanly and flags `VMD203`):

- **22 built-in rules**, including un-promoted nested fences (`VMD007`), mismatched fold markers (`VMD008`), inline math spacing/full-width punctuation (`VMD009`), skipped heading levels & duplicate anchors (`VMD105`), and leaked machine-absolute paths (`VMD106`);
- Click inline underlines for undoable QuickFixes; the status-bar badge stays silent at zero issues and smoothly slides open the bottom **Problems drawer** when issues exist.

---

## 5. Long-Document Virtualization & Zero-Shift Find/Replace

- **Viewport virtualization**: Documents over 64 top-level blocks switch automatically to `El::virtual_rows`; beyond 2,048 blocks, off-screen heights are sampled; single blocks above 64 KiB use an 8 KiB preview window.
- **Find and replace.** Press <kbd>⌘F</kbd> / <kbd>Ctrl+F</kbd> to find or <kbd>⌥⌘F</kbd> / <kbd>Ctrl+H</kbd> to replace. A short selection fills the query field. The close button stays in place as the count changes or the replacement field opens. Long notes and regular expressions are searched in the background.
- **Resume writing.** After previewing a match, press <kbd>Esc</kbd> or click Close to restore your original selection and scroll position. Choosing Previous or Next, or clicking in the document, keeps your chosen position. Closing after a single replacement leaves the caret after the new text. Reading mode stays at the passage you found.
