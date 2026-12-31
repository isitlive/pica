# Architecture, 5-Layer Guardrails & Privacy

Pica enforces product restraint through engineering discipline: **19 workspace crates** arranged in a strict one-way dependency DAG, zero Electron, zero WebView, zero GPUI, zero MPL-2.0, and `unsafe_code = "forbid"` enforced across all 19 workspace crates.

---

## 1. 19 Workspace Crates in a Strict One-Way DAG

Only the top two crates (`pica-ui` and `apps/pica-desktop`) link the Rune GPU engine. Every text buffer, Markdown CST, editing command, workspace index, exporter, deduplicated sync store, and CLI control-plane crate is strictly **UI-free (Sans-IO first)**—powering both the native desktop workbench and headless CLI automation from one shared implementation.

```text
Keyboard / Mouse / IME / Trackpad           AI Agents & Scripts (34 pica CLI Commands)
              │                                               │
              ▼                                               ▼
   pica-editor pure commands                       pica-cli → pica-ipc (Unix IPC / headless)
    → atomic Transaction(User)                      → pica-mcp semantic core → Transaction(Agent)
              │                                               │
              └───────────────────────┬───────────────────────┘
                                      ▼
        pica-workspace (WorkspaceSession + single-instance DocumentRegistry)
          ├─ File tree / .gitignore / memory-first search / backlinks & references
          ├─ Hidden media vault .pica-assets/{images,audio,video}/ + ledger.json
          └─ DocumentSession (shared across splits, windows, and live CLI calls)
               ├─ pica-buffer: immutable CoW Rope + UTF-8/UTF-16/lines + UndoHistory
               ├─ pica-markdown: one lossless incremental Green/Red CST (CommonMark 652/652)
               └─ 22 parallel cached diagnostics + QuickFix (anchored to BufferOffset)
                                      │
          ┌───────────────────────────┼───────────────────────────┐
          ▼                           ▼                           ▼
  pica-workbench              pica-export / pica-publish    pica-sync / pica-lark
   (UI-free workbench core)    - CST → Pandoc JSON AST       - Content-addressed backup/sync
   - Tabs / History / Review     → bundled Pandoc / Typst      (Local / S3 / WebDAV)
   - 4 official plugins gate   - Pandoc-free portable MD     - Feishu .md / Docx 3-way sync
   - ActionRegistry & i18n     - Static sites & internal Git
          │
          ▼
  pica-ui + apps/pica-desktop (sole Rune GPU host, pinned at f2825b95)
```

| Layer | Crates | Responsibilities |
| --- | --- | --- |
| **Text & Syntax Core** | `pica-buffer`, `pica-markdown`, `pica-editor` | CoW `Rope`, lossless incremental CST, 3-mode projections, 2D tables, find/replace, Level 1/2 lossless formatter |
| **Workspace & Sync** | `pica-workspace`, `pica-sync` | Single-instance document registry, `.pica-assets` collection & GC, empty-folder cleanup, encrypted deduplicated sync |
| **Publishing & Integrations** | `pica-export`, `pica-publish`, `pica-git`, `pica-github`, `pica-lark` | Offline multi-format & portable Markdown batch export, static sites, restricted internal Git, GitHub & Feishu sync |
| **Foundation Leaves** | `pica-settings`, `pica-ipc`, `pica-pdf`, `pica-media` | Versioned settings (`SETTINGS_VERSION = 19`) & `ProfileGuard`, local IPC v2, pure-Rust `hayro` PDF, magic-byte media probe |
| **Control Plane & Workbench** | `pica-mcp`, `pica-cli`, `pica-workbench` | Embedded semantic editing & 3-mode review kernel, 28 semantic CLI commands, tabs/unified history/4 official built-in plugins gate & i18n |
| **Desktop Host** | `pica-ui`, `apps/pica-desktop` | Rune GPU workbench, 5-tier layered motion, opt-in `--features tooling` headless snapshots & 120Hz motion gate |

---

## 2. Eight Non-Negotiable Invariants

1. **Single text truth**: Every open path shares one `DocumentSession` and `Rope` across splits, windows, and CLI calls—no mirrored text buffers.
2. **Single syntax frontend**: Editing, outline, search, diagnostics, formatting, and export all consume `pica-markdown`'s lossless incremental CST—zero regex preprocessors.
3. **Strongly typed coordinates**: `BufferOffset` + lazy `ViewportProjection` everywhere; UTF-16 conversions stay confined to OS IME edges.
4. **Lossless & undoable**: CRLF/LF, BOM, and untouched whitespace survive intact; edits, formatting, local/published history restores, and open-note link rewrites run through `Transaction`.
5. **Five-tier layered motion**: No root `.motion(Spring::NONE)` or global transition wipeouts; rails and drawers glide in phase lockstep, full stages cut flash-free, and the editor body stays zero-latency.
6. **Zero main-thread spinning**: Background scans and async media decoders wake UI only on completion, preserving `the window draws none` at rest.
7. **Dependency & memory safety**: All 19 workspace crates enforce `unsafe_code = "forbid"`, zero `[patch.crates-io]`, Rune pinned to one rev (`f2825b95`).
8. **Core vs. plugin decoupling**: 12 core capabilities are always on; disabling any of the **4 official built-in plugins** never disrupts prose editing, undo, or saving.

---

## 3. Five-Layer Automated Quality Guardrails

Instead of brittle pixel-threshold heuristics or manual checklists, five complementary automated gates stop regressions before merge:

| Layer | Tool / Harness | What It Guards |
| --- | --- | --- |
| **1. Millisecond Static Guards** | `scripts/check-repo-guards.py`, `check-boundaries.sh`, `check-plugin-contract.py`, `check_docs_parity.py`, `check_skill_version.py` | One-way crate DAG, `≤ 1500L` file budget, zero `.backdrop_blur`, drag/spawn safety, Sans-IO & single-writer discipline, plugin contract & doc/version parity |
| **2. Runtime Health & `T0–T4`** | `layout_audit` + `layout_audit/transient.rs` | Finite geometry, zero duplicate sibling keys (`T0`), zero exiting ghosts or stray slides in prose (`T1–T2`), clean agent review teardown (`T3–T4`) |
| **3. 12-Scene Headless GPU Visuals** | `scripts/pica-visual-check.py` | Light/dark polarity, zero macOS traffic-light overlap, zero idle redraws, layout node caps, and 40k-word / 400-row table CPU budgets |
| **4. 5-Scene 120Hz Motion Gate** | `scripts/pica-motion-check.py` | Official Rune `RUNE_MOTION_GATE` & `--strip` verifying smooth rail/drawer slide disclosure, flash-free full-stage cuts, live `Dialog` transitions, and hover springs at 120Hz |
| **5. Nightly Fuzz & Rune Canary** | `fuzz/` + `rune-canary.yml` | Continuous fuzzing of `pica-buffer` / `pica-markdown` plus daily tracking of upstream `anomalyco/rune` |

---

## 4. Offline-First & Zero-Telemetry Privacy Commitment

- **Zero telemetry, zero analytics, zero cloud accounts**: Pica never collects usage metrics, device fingerprints, filenames, or document contents.
- **Usage stats stay local**: Data shown in the status-bar Statistics popover and Files & Storage lives exclusively in your local user-data folder.
- **Every network touchpoint is explicit and auditable**:
  - The bundled export runtime (Pandoc / Typst / Noto Sans SC) executes in a cleared environment behind a dead proxy (`127.0.0.1:9`)—guaranteed zero network access;
  - Update checks are off by default; manual checks query only the public GitHub Releases API anonymously without tokens, cookies, or file paths;
  - Remote sync (S3 / WebDAV / GitHub / Feishu) runs only after you explicitly enable the corresponding plugin and authorize your own destination;
  - External sandboxed plugins receive credentials exclusively through host-injected <code v-pre>{{secret:name}}</code> placeholders and require `DecisionCard` + `450 ms` `SettleGuard` approval for sensitive permissions.
