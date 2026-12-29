# FAQ & Troubleshooting

---

## macOS says "Developer cannot be verified" or "App is damaged" — what should I do?

Official Pica builds currently use ad-hoc signing rather than paid Apple Developer notarization, so DMGs downloaded through a web browser receive macOS's `com.apple.quarantine` attribute.

The cleanest way to install or upgrade—bypassing browser quarantine automatically while linking the `pica` CLI—is either official command-line channel:

```bash
# Recommended: Homebrew Cask
brew install --cask isitlive/tap/pica

# Or: Zero-dependency official installer & upgrader (verifies SHA-256 and codesign)
curl -fsSL https://isitlive.github.io/pica/install-macos.sh | bash
```

If you downloaded the DMG manually from GitHub Releases, verify its `.sha256` digest first and then clear the quarantine attribute:

```bash
shasum -a 256 -c Pica-1.4.2-arm64.dmg.sha256
xattr -dr com.apple.quarantine /Applications/Pica.app
```

---

## Can I run Pica on an Intel Mac?

Starting with `v1.4.0`, prebuilt macOS DMGs target **Apple Silicon (`arm64`)** only. The final prebuilt release for Intel Macs is **`v1.3.0`** on [GitHub Releases](https://github.com/isitlive/pica/releases/tag/v1.3.0), or you can compile the latest version locally with Cargo—see [Build from Source](/en/getting-started#build-from-source).

---

## Which `.pica-*` directories in my workspace should be committed to Git?

Pica never injects proprietary metadata into your `.md` prose; workspace sidecars live in clearly named hidden folders (Single-File mode never creates any `.pica-*` directory):

| Directory / File | Purpose | Git Recommendation |
| --- | --- | --- |
| `.pica-assets/` | Deduplicated images, audio, video & `ledger.json` | **Commit** (keeps media portable with your notes) |
| `.pica-comments/` | Per-device W3C comment threads | **Commit** (merge-friendly across devices & teammates) |
| `.pica-glossary/` | Workspace glossary vault | **Commit** |
| `.pica-syntax.toml` / `.pica-site.toml` | Custom syntax styles & site publishing rules | **Commit** (shares consistent styling & publishing config) |
| `.pica-cache/` | Static site HTML build cache | **Add to `.gitignore`** (regenerated automatically) |
| `.pica-publish/` | Local publish state | Ignore as needed |

Local history snapshots and usage statistics live in your OS user-data directory and never clutter your workspace folder.

---

## After upgrading to v1.4.2, where did "Settings → Statistics" and the Save/Discard buttons go?

Both were simplified in recent convergence waves:

1. **Instant-save Settings**: Every preference saves atomically the moment you change it—no bottom Save/Discard footer. `Appearance` was merged into **Settings → General**, and <kbd>⌘W</kbd> / <kbd>Esc</kbd> closes Settings without closing your open tabs.
2. **Read-only stats vs. storage maintenance**:
   - Quick word counts, reading time, and 7-day activity → click the **word count in the bottom status bar** to open the compact Statistics popover;
   - Directory line-count chart, `.pica-assets` orphan GC, scattered media collection, and empty-folder cleanup → click **`Manage Storage…`** in the popover or open **Settings → Files & Storage**.

---

## My terminal reports `pica: command not found`

- **macOS**: Installing via Homebrew Cask or `install-macos.sh` links `pica` into your `PATH` automatically. If you dragged the DMG manually, create a symlink:
  ```bash
  sudo ln -sf /Applications/Pica.app/Contents/MacOS/pica /usr/local/bin/pica
  ```
- **Windows**: Both the MSI and portable ZIP include `pica.exe` next to `pica-desktop.exe`; add that folder to your user `PATH`.
- **Linux**: The DEB installs onto the system `PATH`; `./install.sh` from the tarball installs to `~/.local/bin/pica` (ensure `~/.local/bin` is on your `PATH`).

---

## Linux X11 IBus Pinyin occasionally leaves an underlined candidate after pressing Esc

Some X11 IBus bridges omit a preedit-cancel notification on `Esc`. Pica guards against this by discarding uncommitted preedit text whenever you click back into prose or switch windows, and **saving always writes only committed text**. If an underlined candidate lingers after `Esc`, click once in the editor before continuing or saving (tracked in [#690](https://github.com/isitlive/pica/issues/690)).

---

## Where can I check exact feature maturity or report an issue?

- Every capability's exact status (Shipped vs. Partial with transparent boundaries) is maintained in [`docs/feature-status.zh-CN.md`](https://github.com/isitlive/pica/blob/main/docs/feature-status.zh-CN.md) (also linked from **Settings → About**).
- To report bugs or request features, include your OS version and `pica --version` output on [GitHub Issues](https://github.com/isitlive/pica/issues).
