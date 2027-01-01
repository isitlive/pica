# Workspaces, Quick Note & Status Bar

Pica turns any ordinary folder into a high-density research and writing environment with unified floating rounded cards, 4-pane split comparisons, instant Quick Note round-trips, rendered local history, and a calm symmetric status bar.

---

## 1. Unified Floating Cards, Floating Tab List & 4-Pane Splits

When zooming in or narrowing the window leaves less room, Settings moves the section list into a picker at the top. Use the search field beside it to filter sections.

- **Unified floating rounded-card shell**: Symmetrical `8pt` recessed canvas gutters frame matching `10pt` rounded paper cards (Files/Search/Quick Note sidebar, editor stage, right Outline/Bookmarks inspector, draggable bottom workbench dock, and Settings card), aligning all top headers on a `38pt` baseline while the left Activity Bar streamlines to 4 high-value icons (`Files`, `Search`, `Quick Note`, `Focus Mode`). Focus Mode hides chrome to turn the document card into a centered "paper on a desk" with uniform `8pt` margins.
- **Zero-shift floating Tab List**: With multiple open tabs, click the titlebar tab-overflow button to open a compact vertical tab list floating right beneath it—showing active highlight, parent folder disambiguation, unsaved dots, per-tab close, and `Close others` **without pushing any card below**.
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

## 3. Global Quick Note Inbox & One-Click Round-Trip

Click **Quick Note** in the left Activity Bar or press <kbd>⇧⌘N</kbd> (Windows/Linux <kbd>Ctrl+Shift+N</kbd>) from any workspace to jump straight into your cross-workspace global inbox (`Documents/Pica/Inbox`):

- **Matching floating card & instant return**: The inbox sidebar shares the same `10pt` rounded floating card design, and the titlebar shows a one-click **`← Return to <Workspace>`** button so you can capture thoughts and jump straight back;
- **Single-note promote + Agent batch triage**: Move any single note (with images/media) into a workspace from the UI, or let external AI Agents list, read, move, and merge inbox notes cleanly via `pica inbox {list, read, new, move, merge}` (`--dry-run --json`).

---

## 4. Standard Footnotes (`[^id]`)

Built for academic manuscripts, specs, and long-form notes:

- Supports standard Markdown footnotes `[^id]` and `[^id]:` definitions across both prose and 2D table cells;
- Renders quiet auto-numbered superscript chips whose anchored popover previews inline Markdown and RaTeX math and jumps directly to the definition.

---

## 5. Local History & External Conflict Protection

If devices share a backup repository, sync changes from other devices before making a backup. If Pica cannot list snapshots, check connectivity and directory permissions. Resolve pending text edits in Agent Review first. Backing up does not approve them.

Pica deduplicates local snapshots in your user-data directory on open and save:

- Switch between **`Snapshot | Changes | Current`** plus an explicit eye-icon **Hold for Original** button;
- Rendered Markdown diffs cover prose, formatting, links, lists, Callouts (including embedded tables), and tables; restoring any single section, group, or full document runs through `Transaction` so **`Mod+Z` always undoes it**;
- External disk changes never overwrite your edits silently—a non-blocking conflict bar lets you compare, save a copy, reload, or keep local changes.

---

## 6. Media Vault, Pure-Rust PDF & Resource Tabs

- **Hidden media vault (`.pica-assets/`)**: Pasted or dropped images (including SVG), audio, and video are magic-byte classified into `.pica-assets/{images,audio,video}/` and tracked by SHA-256 in `ledger.json`, hidden from the default file tree.
- **Pure-Rust PDF reader (`hayro`)**: Split-screen PDF reading with continuous scroll, zoom, page jump, text selection, and `[see page 3](paper.pdf#page=3)` Markdown deep links—no browser or external PDF plugin.
- **Native media & plain-text tabs**: Play audio/video inline or in dedicated tabs; edit non-Markdown UTF-8 text files directly on the same `Rope`.

---

## 7. Calm Symmetric Status Bar, Top-Center Toasts & 2-Tab Bottom Dock

Pica removes stressful `99+` counters, line/column readouts, and noisy activity logs—leaving a vertically symmetric, distraction-free bottom status bar paired with a unified **Top-Center Toast Stack** (recording real warnings/errors into **Settings → About** for easy copying):

| Position | Control | Purpose |
| --- | --- | --- |
| **Far left** | Save badge + View mode (`Live preview ▾`) + optional Feishu badge | Displays save status and pops view modes (`Live / Source / Reading`) cleanly upward in single-pane view |
| **Left of right cluster** | Compact configurable IME readout (`EN` / `中` / `EN ⇧`) | Sits flush against flexible whitespace, expanding leftward on `Shift`/switch with **0px neighbor shift**; customizable in **Settings → Editor** |
| **Right center** | Word count · reading time chip | Shows selection + total words when highlighting; click to open the compact **Statistics popover** (with `Manage Storage…`) |
| **Far right** | Calm Bottom Panel toggle icon | No red `99+` clutter; slides open the draggable 2-tab Bottom Workbench Dock |

**Unified draggable 2-tab Bottom Workbench Dock (`Problems | Agent Review`)**: Drag the top handle at 120fps to resize vertically, double-click to reset height, or click Expand/Restore—keeping workspace diagnostics and Agent write-lock & block-level review in one focused surface.
