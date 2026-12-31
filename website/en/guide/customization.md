# Typography, Syntax Studio & Plugins

Pica works cleanly out of the box for serious writing. When you want to fine-tune typographic rhythm, customize container blocks, or extend workflows, every layer stays declarative, versionable, and free of cold-start overhead.

---

## 1. Instant-Save Full-Stage Settings (3 Groups, 9 Sections, Grouped Cards)

Press <kbd>⌘,</kbd> (Windows/Linux <kbd>Ctrl+,</kbd>) to open full-stage Settings with a clean, flash-free cut (<kbd>⌘W</kbd> or <kbd>Esc</kbd> closes only Settings without touching your background tabs). Related preferences sit inside crisp rounded cards with hairline row dividers and **save atomically on the spot** with instant search across all sections:

| Group | Section | What Lives Here |
| --- | --- | --- |
| **Writing** | **General** | Light/Dark/System theme, accent, language, startup mode, and system tray toggle (`Appearance` merged here) |
| | **Typography** | Font families, scale, line height, measure, live sample sheet, custom rule summary, and one-click Syntax Studio launch |
| | **Editor** | Default view mode, customizable IME indicator labels & placement, line-number rail, heading badges, spellcheck, and pairing |
| | **Keybindings** | Interactive shortcut recorder with automatic conflict detection and one-click reset |
| **Workspace** | **Files & Storage** | Autosave policy, active usage vs. writing time, Human vs. Agent contribution, Pica-managed storage scope (Markdown / `.pica-assets` / reference PDFs, excluding `.git`), full directory breakdown, and cleanup tools |
| | **Backup** | Shown when `backup_sync` is enabled: Local / S3 / R2 / OSS / MinIO / WebDAV schedules, encryption, and snapshot restore |
| **App** | **Plugins** | Hot-toggle the **4 official built-in plugins** (marked with a green verified badge), install/uninstall local `plugin.toml` third-party plugins, and run Plugin Doctor |
| | **Permissions** | Choose the default mode for connected agents. Turn on **Limit CLI writes to this mode** to enforce Propose or Inline. Read-only always applies to connected commands. [See examples](/en/agents/) |
| | **About** | Version info, `pica` CLI path status, bundled export runtime check, session runtime error log, and verified release updates |

---

## 2. Full-Stage Syntax Studio & `.pica-syntax.toml`

One `DocumentStyleSheet` drives Live editing, Reading view, document exports, and static site CSS. Open full-stage **Syntax Studio** from **Settings → Typography** or **View → Syntax Studio**:

- **Global vs. Workspace scope**: Switch between personal defaults and workspace-local `.pica-syntax.toml` files you can commit to Git;
- **Built-in containers made explicit**: Built-in `:::fold` and `:::proof` rules appear right alongside custom blocks—override colors, borders, or labels and reset to defaults in one click;
- **Custom rules & controlled `override_core`**: Define custom block or inline rules, inspect conflicts, and configure clean fallback behavior when exporting to portable Markdown or static sites;
- **CLI hot-reload**: Agents and scripts can inspect TOML, switch presets, or adjust tokens via `pica style` with live desktop reload.

<PicaShot
  light="/images/studio-light.png"
  dark="/images/studio-dark.png"
  alt="Pica full-stage Syntax Studio (light theme)"
  alt-dark="Pica full-stage Syntax Studio (dark theme)"
  caption="Full-stage Syntax Studio: Typography and Container Blocks navigation, Global/Workspace scope switcher, explicit built-in :::fold and :::proof rules, and one-click reset."
/>

---

## 3. 12 Always-On Core Capabilities vs. 4 Official Built-In Plugins

Pica does not make you assemble 30 community plugins just to write. **12 core capabilities are built in and always on**: lossless formatting, 80+ language `rune-highlights`, native GPU Mermaid, RaTeX math, 2D tables, 24-rule structural/aesthetic/custom diagnostics, pure-Rust PDF reader, media preview, `.pica-assets` vault, workspace search & outline, single-doc export, and unified inline review.

Under **Settings → Plugins**, Pica keeps **4 official built-in plugins** (each marked with a subtle green verified checkmark) with runtime hot-toggle—disabling any of them never degrades editing, undo, or saving:

| Plugin ID | Default | Capabilities |
| --- | --- | --- |
| `backup_sync` | **Enabled** | Content-addressed deduplicated backup & sync (Local folder, S3 / R2 / OSS / MinIO, WebDAV, optional end-to-end encryption) |
| `github` | Off | GitHub Device-Flow auth, keychain credentials, docs-site publishing, and Pull / Push workflows (absorbs legacy `github_manager` seamlessly) |
| `site_publishing` | Off | Static docs site generation, `.pica-site.toml` / frontmatter visibility rules, and the unified Publish Center wizard |
| `feishu` | Off | Bidirectional three-way sync for Feishu native `.md` and online Docx documents |

---

## 4. Installing Local Third-Party Sandboxed Plugins

To extend Pica beyond the 4 official plugins, click **Install Local Plugin…** under **Settings → Plugins** (pick any folder containing a valid `plugin.toml`), or run `pica plugins install <dir>` / `pica plugins uninstall <id>`. Newly installed extensions stay disabled and dormant (0 B VM memory) until explicitly enabled:

- **Zero cold-start VM tax**: No plugin VM boots on app startup; non-reactive events buffer into a `64 KiB` dormant queue and idle runtimes reclaim automatically;
- **Three-primitive transaction bridge (`__pica` / `__print` / `__guide`)**: Every document edit from a plugin executes inside one `Mod+Z`-undoable `Transaction` with automatic full rollback on exception;
- **Native `@rune/ui` panels**: Zero virtual DOM, `saveHotState` / `loadHotState` hot reload, indistinguishable from first-party chrome;
- **Explicit security gates**:
  - Sensitive capabilities (filesystem, network, external commands) require three-way approval via `DecisionCard` + `450 ms` `SettleGuard` (Deny / Allow Once / Always Allow), pinned to the script's SHA-256 hash;
  - Credentials inject through <code v-pre>{{secret:name}}</code> host placeholders so plugin scripts never see plaintext secrets;
  - Hard resource limits, a 3-Strike circuit breaker, and `pica plugins doctor --json` diagnostics.
- Two runnable example plugins ship in [`examples/plugins/`](https://github.com/isitlive/pica/tree/main/examples/plugins), validated against the single-source `plugin-contract.json` schema.
