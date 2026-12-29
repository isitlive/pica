# Workspaces, Comments & Status Bar

Pica turns any ordinary folder into a high-density research and writing environment with 4-pane split comparisons, clean sidecar annotations and glossaries, unified version history, and a single zero-jitter status bar.

---

## 1. Floating Card Shell, Multi-Row Tab Deck & 4-Pane Splits

- **Floating recessed-card aesthetic**: Symmetrical `8pt` recessed canvas gutters frame crisp `10pt` rounded paper cards (editor stage, right outline/comments inspector, draggable bottom workbench dock, and Tab Deck), while the left Activity Bar holds Files, Search, Command Palette (`>_`), and Focus Writing with zero harsh dividing borders.
- **Inline expanding multi-row Tab Deck**: With many open tabs, click the titlebar grid button to smoothly unfold a full-width multi-row deck of rounded tab chips directly beneath the titlebar—spotting the active tab, parent folder disambiguation, and unsaved dots at a glance, with per-chip close and `Close others`.
- **Left sidebar (`Files` & `Search`)**: Respects `.gitignore` and `.picaignore`, supports drag-and-drop moves, starring, and CST-powered renames that safely update relative links across your vault (unsaved drafts follow the new path, and any un-rewritten references are clearly reported). Selecting a folder opens a **Folder Gallery / List view** with excerpt previews.
- **Up to 4 split panes**: Opening the same note across panes or windows shares one `DocumentSession` and undo history through `DocumentRegistry`, while each pane keeps its own caret, scroll offset, and projection mode (e.g., Live on the left, Source or a reference paper on the right).

<PicaShot
  light="/images/knowledge-compare-light.png"
  dark="/images/knowledge-compare-dark.png"
  alt="Pica two-pane side-by-side knowledge comparison (light)"
  alt-dark="Pica two-pane side-by-side knowledge comparison (dark)"
  caption="Side-by-side split comparison: field notes on the left paired with harmonic tables, equation (1), and syntax-highlighted shell commands on the right."
/>

---

## 2. Quick Open, Parallel Reading & Restrained Outline

- **Unified Quick Open (<kbd>⌘P</kbd> / <kbd>Ctrl+P</kbd>)**: Combines `All / Files & Headings / Full Text` in one keyboard-first modal—showing filenames, heading breadcrumbs, and line-numbered snippets and jumping directly to the matching line without disturbing sidebar layout.
- **Workspace Full-Text & Regex Search (<kbd>⌘⇧F</kbd> / <kbd>Ctrl+Shift+F</kbd>)**: Memory-first search includes unsaved edits immediately and offers one-click **Open Beside** comparison with matching terms highlighted.
- **Right Outline inspector**: Tracks unsaved headings synchronously and follows the active section as you move; `v1.4.2` removed the distracting left blue accent bar in favor of a calm soft highlight. Pair with line bookmarks (<kbd>⌘F2</kbd> / <kbd>⌥F2</kbd>) to jump swiftly across long manuscripts.

---

## 3. W3C Sidecar Comments (`.pica-comments/`)

Select any passage and press <kbd>⇧⌘M</kbd> (Windows/Linux <kbd>Ctrl+Shift+M</kbd>) to open a comment thread in the right `Comments` inspector:

- **Zero Markdown pollution**: Threads are stored as standard W3C `TextQuoteSelector` anchors (exact quote + prefix/suffix context) under `.pica-comments/<device-id>/<doc-hash>.json`. Your `.md` files stay untouched.
- **Resilient re-anchoring**: When surrounding prose evolves, Pica re-locates quotes automatically and highlights them inline; even if a quoted sentence is deleted, the discussion stays preserved.
- **Git-friendly & CLI-accessible**: Per-device directories prevent merge conflicts across machines, and scripts or AI agents can participate via `pica comment list / add / reply / resolve`.

<PicaShot
  light="/images/comments-thread-light.png"
  dark="/images/comments-thread-dark.png"
  alt="Pica right comments inspector with inline quote highlights (light)"
  alt-dark="Pica right comments inspector with inline quote highlights (dark)"
  caption="Right Comments inspector filtering Unresolved / Resolved / All threads with amber inline quote highlights and jump-to-quote links—stored purely in .pica-comments/."
/>

---

## 4. Local Glossary Vault (`.pica-glossary/`) & Footnotes

Built for academic manuscripts, specs, and translations:

- Supports standard footnotes `[^id]`, inline definitions `*[Term]: Explanation`, and explicit `[[term:Term|Label]]` links;
- Workspace `.pica-glossary/` (plus optional global glossary) matches 2,000+ entries in milliseconds via Aho-Corasick;
- Hover cards let you capture new terms, mark entries mastered, or jump to full glossary notes; supports `pica glossary` CLI and three export modes (`plain`, `footnotes`, `appendix`).

---

## 5. Unified Local History & Published Artifacts (`All | Local | Published`)

Pica deduplicates local snapshots in your user-data directory on open and save, and merges versions published via `pica artifact publish` into one unified history view:

- Filter instantly across **`All | Local | Published`**;
- Switch between **`Snapshot | Changes | Current | Split`** plus **Hold for Original**;
- Rendered Markdown diffs cover prose, formatting, links, and tables; restoring any single section, group, or full document runs through `Transaction` so **`Mod+Z` always undoes it**;
- External disk changes never overwrite your edits silently—a non-blocking conflict bar lets you compare, save a copy, reload, or keep local changes.

---

## 6. Media Vault, Pure-Rust PDF & Resource Tabs

- **Hidden media vault (`.pica-assets/`)**: Pasted or dropped images (including SVG), audio, and video are magic-byte classified into `.pica-assets/{images,audio,video}/` and tracked by SHA-256 in `ledger.json`, hidden from the default file tree.
- **Pure-Rust PDF reader (`hayro`)**: Split-screen PDF reading with continuous scroll, zoom, page jump, text selection, and `[see page 3](paper.pdf#page=3)` Markdown deep links—no browser or external PDF plugin.
- **Native media & plain-text tabs**: Play audio/video inline or in dedicated tabs; edit non-Markdown UTF-8 text files directly on the same `Rope`.

---

## 7. Quiet Status Bar & Unified 3-Tab Bottom Workbench Dock

Pica brings view modes, bookmarks, configurable compact IME readouts, diagnostics, Agent review, and activity logs into one calm, zero-jitter status bar paired with a draggable bottom workbench dock:

| Position | Control | Purpose |
| --- | --- | --- |
| **Far left** | Save dot + View mode (`Live preview ▾`) + Bookmarks + optional Feishu badge | Displays save status and pops view modes (`Live / Source / Reading`) and line bookmarks cleanly upward in single-pane view; adjacent status-bar popovers switch in a single click |
| **Leftmost of right cluster** | Compact configurable IME readout (`EN` / `中` / `EN ⇧`) | Sits flush against flexible whitespace, expanding leftward on `Shift`/switch with **0px neighbor shift**; hover shows the full engine/language name, and **Settings → Editor** lets you customize language tokens, modifier symbols, and per-engine short badges |
| **Right center** | Word count · reading time | Shows selection + total words when highlighting; click to open the compact **Statistics popover** (with `Manage Storage…`) |
| **Right center** | `Line, Col` | Live cursor coordinates |
| **Conditional** | Problems badge (only when > 0) | Slides open the bottom dock's **Workspace Problems** tab |
| **Right** | Quiet `Agent` icon | Calm icon-only when idle and writable; highlights only when pending reviews (`Agent · N Pending`) or Read-Only Lock are active; opens the bottom dock's **Agent Review** tab |
| **Far right** | Quiet **Activity & Notices** bell (<kbd>⌘⇧N</kbd>) | Never clutters the bar with permanent "Done N" text when idle; lights up for active tasks (`150ms` spinner debounce) or alerts, inspectable in either the popover or the bottom dock's **Activity** tab |

**Unified draggable Bottom Workbench Dock (`Workspace Problems | Agent Review | Activity`)**: Drag the top handle at 120fps to resize vertically, double-click to reset height, or click Expand/Restore—keeping diagnostics, Agent write-lock & hunk diffs, and background activity in one roomy workspace surface.
