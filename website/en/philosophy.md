# Design Philosophy, Restraint & Motion

From its first commit, Pica refused to be a browser window wrapped in a desktop shell or a dashboard packed with competing toolbars. Across eleven waves of architectural and UX convergence from `v1.0` through `v1.4.2`, every product decision obeys five first-principles commitments.

---

## 1. File Sovereignty Outlives Software

Apps change and operating systems evolve, but your research notes, technical specifications, and books should remain readable decades from now.

- **No proprietary database**: Your workspace is an ordinary local directory. Uninstall Pica tomorrow and every byte of your knowledge stays intact.
- **Byte-for-byte lossless saving**: A single incremental lossless Green/Red CST (passing 652/652 CommonMark tests) powers editing, search, formatting, and export. Editing one paragraph never disturbs untouched CRLF/LF line endings, UTF-8 BOMs, indentation, or spacing—keeping Git diffs clean.
- **Sidecars instead of syntax pollution**: Line bookmarks and section folds live in `.pica-meta/`, media in `.pica-assets/`, and local snapshots in your OS user-data directory. Your `.md` files remain pure Markdown.

---

## 2. Editorial Restraint: Five UI Prohibitions (#583)

Most knowledge tools feel exhausting not because they are powerful, but because their chrome constantly competes for attention. Pica enforces five UI prohibitions across code review and static CI guards:

1. **No decorative gradients or glows**: Calm cool-slate neutrals and disciplined ink hierarchy separate primary prose from secondary chrome, anchored by one restrained slate-indigo accent.
2. **No glassmorphism (`backdrop_blur`)**: `scripts/check-repo-guards.py` statically rejects any `.backdrop_blur` call. Crisp hairlines age better and cost less GPU bandwidth.
3. **No nested card stacks**: Use whitespace, 1px hairlines, and one unified typographic scale rather than wrapping boxes inside shadowed boxes.
4. **Strict two-typeface discipline**: System sans for prose/UI and monospace for code/coordinates—no decorative font proliferation.
5. **One intent, one primary entry**: Competing rails and low-frequency chrome were systematically retired. The Activity Bar streamlines to 4 icons (`Files`, `Search`, `Quick Note`, `Focus`); the right inspector holds only `Outline` and `Bookmarks`; the bottom dock holds only `Problems` and `Agent Review`; all transient feedback routes through a single Top-Center Toast stack (recording real warnings/errors in **Settings → About**); read-only stats live in a compact status-bar popover while maintenance lives cleanly in **Settings → Files & Storage**.

---

## 3. Five-Tier Layered Motion: Physical Continuity Without Noise

Good motion clarifies spatial cause and effect. Bad motion either flashes full screens with dizzying crossfades or brutally strips every transition until the interface feels frozen. `v1.4.2` establishes a strict **five-tier layered motion model**, verified automatically at 120Hz:

| Tier | Scope | Behavior & Contract |
| --- | --- | --- |
| **L1 Micro-interactions** | Buttons, tabs, switches, list/nav hover & active states | Preserve Rune OKLab color and control springs; freezing a single container's layout never kills descendant hover springs |
| **L2 Overlays & Floating Bars** | Dialogs, status-bar popovers, find bar, selection bar, review dock, toasts | Restrained enter/exit transitions; transparent backdrops cut cleanly without full-screen dim flicker |
| **L3 Rail & Drawer Disclosure** | Left Files/Search/Quick Note card, right Outline/Bookmarks card, bottom 2-tab dock | Critically-damped spring slide in strict phase lockstep with the reading column; OS window drags settle immediately with zero lag tail |
| **L4 Full-Stage & Tab Cuts** | Full-stage Settings, Syntax Studio, Settings sections, main tab switches | Instant flash-free cuts with zero semi-transparent overlap or crossfade ghosting |
| **L5 Zero-Latency Editor Body** | Prose blocks, virtualized rows, caret, above-caret IME badge | Zero-latency typing, selection, and scrolling under strict `T0–T4` invariants; only the above-caret `中`/`A` badge pulses briefly on IME switch |

Even the status-bar **IME / Caps Lock indicator** obeys this physical discipline: anchored at the leftmost slot of the right cluster (flush against flexible whitespace), holding `Shift` or toggling input mode expands strictly leftward—producing **0px horizontal shift** on word count, cursor position, Agent status, and the notification bell.

---

## 4. Rich Content Without Squeezing Prose

- **One vertical metric across views**: `Live` and `Reading` share the exact same blank-line and paragraph spacing formula, so switching modes causes zero vertical jump.
- **On-demand floating chrome**: `⌘F` floats in the top-right corner with zero document shift; selection tools and the Agent review dock float centered at the bottom and auto-yield to one another; math and Mermaid previews dock intelligently next to source without blocking the caret.
- **Low-frequency tools stay out of sight**: Syntax Studio, site publishing, backup setup, and plugin management open on demand, leaving the default canvas open for reading, writing, and finding.

---

## 5. Keep decisions in your hands

A short summary is usually enough for typo corrections. When a note gives two different deadlines, you need to see the original, the suggestion and the reason for the question.

- **CLI-First**: Any agent that can run shell commands and read a Skill (Claude Code, Codex, OpenClaw, and custom scripts) speaks the same `pica` CLI—no vendor lock-in.
- Pica Desktop owns a simple 3-tier write policy (`Read-only / Review / Auto`): in the default `Review` mode, text edits land in the live draft with hold-to-peek original, while file create, rename, and export wait for explicit approval in the bottom **Agent Review** drawer. See [Permissions & Review](/en/agents/).
- **First-principles convergence in the open**: Every intent domain and all eleven convergence waves are tracked transparently in [`docs/user-intent-ux.zh-CN.md`](https://github.com/isitlive/pica/blob/main/docs/user-intent-ux.zh-CN.md).
