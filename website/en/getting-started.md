# Install, Update & Quick Start

Every official release archive ships complete with the **Pica desktop app**, the **`pica` CLI**, and the **bundled offline export runtime** (Pandoc 3.14 + Typst 0.15.1 + Noto Sans SC). No post-install runtime downloads are required.

---

## 1. Install Pica

### macOS (Apple Silicon / `arm64`)

::: info Intel Mac Note
Starting with `v1.4.0`, official prebuilt macOS DMGs target **Apple Silicon (`arm64`)** exclusively. The final prebuilt Intel Mac release is `v1.3.0`, available on [GitHub Releases](https://github.com/isitlive/pica/releases/tag/v1.3.0), or you can compile the latest release from source below.
:::

**Option 1: Homebrew Cask (recommended — avoids Gatekeeper quarantine and links `pica` CLI)**

```bash
brew install --cask isitlive/tap/pica

# Upgrade later
brew upgrade --cask pica
```

**Option 2: Zero-dependency official installer & in-place upgrader**

```bash
curl -fsSL https://isitlive.github.io/pica/install-macos.sh | bash
```

The script fetches the official Apple Silicon DMG over HTTPS, verifies both the `.sha256` digest and `codesign` integrity, atomically replaces `/Applications/Pica.app`, and symlinks `pica` onto your `PATH`. Because it bypasses browser download quarantine, it launches cleanly without Gatekeeper prompts.

Preview, pin a version, or uninstall cleanly:

```bash
# Dry run without writing to disk
curl -fsSL https://isitlive.github.io/pica/install-macos.sh | bash -s -- --dry-run

# Install a specific release
curl -fsSL https://isitlive.github.io/pica/install-macos.sh | bash -s -- --version v1.4.4

# Remove Pica.app and CLI symlink (never touches your notes or settings)
curl -fsSL https://isitlive.github.io/pica/install-macos.sh | bash -s -- --uninstall
```

**Option 3: Manual DMG Download**

Download `Pica-1.4.4-arm64.dmg` and its `.sha256` file from [GitHub Releases](https://github.com/isitlive/pica/releases/latest), verify the checksum, and drag `Pica.app` into `/Applications`:

```bash
shasum -a 256 -c Pica-1.4.4-arm64.dmg.sha256
# Releases currently use ad-hoc signing; after verifying SHA-256, clear quarantine if prompted:
xattr -dr com.apple.quarantine /Applications/Pica.app
```

---

### Windows (x64)

Download from [GitHub Releases](https://github.com/isitlive/pica/releases/latest):

- **Installer (recommended)**: `Pica-1.4.4-windows-x86_64.msi` — per-user install with Start Menu shortcut and `.md` "Open with" registration; subsequent versions upgrade cleanly in place.
- **Portable ZIP**: `Pica-1.4.4-windows-x86_64.zip` — unzip and launch `pica-desktop.exe` (`pica.exe` sits alongside it). Optionally run `./Install-Pica.ps1` (pass `-SetDefault` only if you want Pica as default for `.md`); `./Uninstall-Pica.ps1` removes shortcuts without touching notes.

Verify integrity in PowerShell:

```powershell
Get-FileHash Pica-1.4.4-windows-x86_64.msi -Algorithm SHA256
Get-Content Pica-1.4.4-windows-x86_64.msi.sha256
```

---

### Linux (x86_64)

Download from [GitHub Releases](https://github.com/isitlive/pica/releases/latest):

- **Debian / Ubuntu (DEB)**:

```bash
sha256sum -c Pica-1.4.4-linux-amd64.deb.sha256
sudo apt install ./Pica-1.4.4-linux-amd64.deb
```

- **Universal Portable Tarball (no root required)**:

```bash
sha256sum -c Pica-1.4.4-linux-x86_64.tar.gz.sha256
tar -xzf Pica-1.4.4-linux-x86_64.tar.gz
cd Pica-1.4.4-linux-x86_64
./install.sh            # Installs into ~/.local with automatic rollback on failure
# ./uninstall.sh        # Removes installed binaries/desktop entry only; notes stay untouched
```

---

### Build from Source

Requires Rust (`1.85+`) and standard system graphics libraries:

```bash
git clone https://github.com/isitlive/pica.git
cd pica
cargo run --release --locked -p pica-desktop
# Build the CLI alongside it
cargo build --release --locked -p pica-cli
```

---

## 2. Verified Update Checks

- **Desktop**: Open **Settings → About → Check for Updates** (optional startup checks are off by default and rate-limited to once every 24 hours). Checks query only the public GitHub Releases API anonymously—no tokens, cookies, or file paths—verify the downloaded archive's SHA-256 while streaming, and always let you launch the installer yourself.
- **CLI**:

```bash
pica update --json                         # Anonymous check for latest stable release
pica update --download ~/Downloads --json  # Download and verify SHA-256
```

---

## 3. Four Launch Modes, Each With Clear Boundaries

| Mode | Best For | Window & File Behavior |
| --- | --- | --- |
| **Keyboard Launcher (`560×500`)** | Starting fresh or switching contexts | `↑/↓`, instant search, `⌘1–9` jump; item 0 creates a Quick Note, item 1 opens a workspace, followed by recent workspaces and single files |
| **Quick Note** | Scratchpads, meeting jottings, fast capture | Dedicated `900×640` window with a lightweight inbox sidebar; promotes cleanly into any workspace via a three-stage `Plan → Commit → Cleanup` pipeline without overwriting main workbench geometry |
| **Single-File Mode** | Opening a stray `.md` from Finder or terminal | Dedicated compact window editing in place—never scans the parent folder and never creates `.pica-*` metadata directories |
| **Full Workspace** | Research vaults, manuscripts, documentation repos | Full file tree, folder gallery, 4-pane splits, workspace search, comments, glossary, media vault, and deduplicated backup |

---

## 4. Essential Shortcuts

Every binding can be customized in **Settings → Keybindings** with instant saving and automatic conflict detection:

| Action | macOS | Windows / Linux |
| --- | --- | --- |
| **Quick Open (Files / Headings / Full-Text)** | <kbd>⌘</kbd> <kbd>P</kbd> | <kbd>Ctrl</kbd> <kbd>P</kbd> |
| **Command Palette** | <kbd>⌘</kbd> <kbd>K</kbd> or <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>P</kbd> | <kbd>Ctrl</kbd> <kbd>K</kbd> or <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>P</kbd> |
| **Workspace Full-Text & Regex Search** | <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>F</kbd> | <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>F</kbd> |
| **Find / Replace (Zero-Shift Top-Right Bar)** | <kbd>⌘</kbd> <kbd>F</kbd> / <kbd>⌥</kbd> <kbd>⌘</kbd> <kbd>F</kbd> | <kbd>Ctrl</kbd> <kbd>F</kbd> / <kbd>Ctrl</kbd> <kbd>H</kbd> |
| **Add Comment** | <kbd>⇧</kbd> <kbd>⌘</kbd> <kbd>M</kbd> | <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>M</kbd> |
| **Lossless Format Document** | <kbd>⇧</kbd> <kbd>⌥</kbd> <kbd>F</kbd> | <kbd>Shift</kbd> <kbd>Alt</kbd> <kbd>F</kbd> |
| **Open / Close Full-Stage Settings** | <kbd>⌘</kbd> <kbd>,</kbd> (<kbd>⌘</kbd> <kbd>W</kbd> / <kbd>Esc</kbd> closes) | <kbd>Ctrl</kbd> <kbd>,</kbd> (<kbd>Ctrl</kbd> <kbd>W</kbd> / <kbd>Esc</kbd> closes) |
| **Toggle Activity & Notices Center** | <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>N</kbd> | <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>N</kbd> |
| **Toggle / Jump Line Bookmarks** | <kbd>⌘</kbd> <kbd>F2</kbd> / <kbd>⌥</kbd> <kbd>F2</kbd> | <kbd>Ctrl</kbd> <kbd>F2</kbd> / <kbd>Alt</kbd> <kbd>F2</kbd> |
| **Agent Review Navigate / Keep / Revert** | <kbd>⌥</kbd> <kbd>↑</kbd> <kbd>↓</kbd> / <kbd>⌥</kbd> <kbd>↵</kbd> / <kbd>⌥</kbd> <kbd>⌫</kbd> | <kbd>Alt</kbd> <kbd>↑</kbd> <kbd>↓</kbd> / <kbd>Alt</kbd> <kbd>Enter</kbd> / <kbd>Alt</kbd> <kbd>Backspace</kbd> |
