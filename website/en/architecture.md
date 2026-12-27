# Architecture, Guardrails & Privacy

Pica is engineered around **strict one-way layering, pure Sans-IO cores, isolated FFI boundaries, and lean high-signal guardrails** so adding features never turns the app into a fragile monolith.

---

## 1. One-Way Layering Across 20 Workspace Crates

| Layer | Core Crates | Responsibilities & Boundaries |
|---|---|---|
| **Text & Syntax Foundation** | `pica-buffer`, `pica-markdown` | Immutable CoW `Rope` (line/column/UTF-8 offsets) and lossless incremental Green/Red CST (CommonMark 652/652) |
| **Editing & State Machines** | `pica-editor`, `pica-workspace`, `pica-workbench` | Selections, transactional undo stack, three-mode projection, workspace index, state-graph write guards (pure Sans-IO, zero UI dependency) |
| **Domain Capabilities** | `pica-export`, `pica-sync`, `pica-publish`, `pica-media`, `pica-input-source`, `pica-pdf`, `pica-git`, `pica-github`, `pica-lark` | Offline export, deduplicated backup/sync, static site publishing, media probing, low-latency input-source sensing, pure-Rust PDF, Git/GitHub/Feishu protocols |
| **Protocols & Settings** | `pica-settings`, `pica-ipc`, `pica-mcp` | Settings persistence, local Unix IPC, agent protocol & revision-conflict guards |
| **Interactive Hosts** | `pica-ui`, `pica-desktop`, `pica-cli` | Rune native GPU workbench, desktop host, and CLI control plane |

The root `Cargo.toml` enforces `unsafe_code = "forbid"` globally (with only one isolated zero-dependency platform leaf crate, `pica-input-source`, wrapping minimal public macOS/Windows OS APIs), and CI governance scripts enforce dependency boundaries (zero GPUI, zero viral MPL-2.0 licenses, and zero core-to-UI back-edges).

---

## 2. Four Lean Automated Guardrail Layers

Instead of maintaining brittle geometric heuristics or bloated monkey harnesses, Pica keeps four fast, high-signal guardrail layers:

1. **Static Architecture & Redline Ratchets** (milliseconds, pre-compile):
   - `scripts/check-architecture-purity.py`: enforces 4 pure Sans-IO cores and single-writer persistence boundaries.
   - `scripts/check-file-budget.py`: 700-line production file budgets and dead-code ratchets.
   - `scripts/check-ui-invariants.py`: enforces bans on bare `"document-scroll"`, incomplete `on_drag`, dropped `spawn` handles, `.backdrop_blur(`, `SystemMaterial::Popover`, `glyphs::SPARKLE`, and related redlines.
   - `scripts/check_skill_version.py` & `scripts/check_docs_parity.py`: verify version, plugin count, crate count, and relative doc link integrity.
2. **Runtime Health Floor & Canonical UI Mirror** (`crates/pica-ui/src/layout_audit/`):
   - Verifies live visible elements have finite non-negative geometry, zero `paint_keep` mismatches, and zero `live_only`, panic, duplicate-key, portal, or sibling-shift warnings.
   - **T0–T4 transient frame checks**: verifies zero exiting ghosts, zero jumping blocks, zero lingering `agent_decorations`, and strictly disjoint `agent_ranges` at 16.6ms intermediate frames.
   - Paired with the auto-generated zero-drift control matrix from `pica-workbench::ui_mirror` (`docs/ui-action-matrix.zh-CN.md`).
3. **12-Scenario Headless GPU Visual & Performance Check** (`scripts/pica-visual-check.py`):
   - Opt-in `--features tooling` (zero release-binary bloat) renders 12 real workbench PNG snapshots through Rune's real layout/render engine and checks theme polarity, zero macOS traffic-light overlap, zero idle redraw spin, bounded layout nodes, and CPU p50.
4. **Core Invariant Fuzzing & Upstream Rune Canary**:
   - Nightly property fuzzing over the data-integrity cores (`pica-buffer`, `pica-markdown`, `pica-editor`, `pica-workspace`), coverage ratchet, and export visual acceptance.
   - Scheduled upstream `anomalyco/rune` canary that auto-syncs only when Linux, macOS, and Windows all pass.

---

## 3. Privacy & Offline-First Commitment

- **Local-first and offline-ready**: Core editing, search, outline, math, Mermaid, comments, glossary, local history, offline PDF/HTML export, and local deduplicated backups work completely offline.
- **Zero telemetry**: Pica sends no usage analytics, crash reports, or note statistics to any remote server. Everything in **Settings → Statistics** lives strictly in your local data directory.
- **Explicit, opt-in networking only**: Network requests occur only when you explicitly click *Check for Updates*, configure cloud sync (S3/WebDAV), publish a static site, or enable Feishu/Lark sync. Release update checks fetch public GitHub release metadata anonymously without cookies, login state, or workspace paths.
