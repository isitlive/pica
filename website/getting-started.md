# 安装、更新与快速开始

每个官方安装包都完整包含：**Pica 桌面程序**、**`pica` 命令行工具**，以及**随包离线导出运行时**（Pandoc 3.14 + Typst 0.15.1 + Noto Sans SC）。无需联网补下任何依赖即可使用全部核心能力。

---

## 1. 安装 Pica

### macOS（Apple Silicon M 系列 / `arm64`）

::: info 关于 Intel Mac
自 `v1.4.0` 起，macOS 官方安装包聚焦 **Apple Silicon（`arm64`）**。Intel Mac 的最后一个官方预编译版本为 `v1.3.0`，可从 [GitHub Releases](https://github.com/isitlive/pica/releases/tag/v1.3.0) 获取或按文末步骤自行源码构建。
:::

**方式一：Homebrew Cask（推荐，免 Gatekeeper 弹窗，同步链接 `pica` CLI）**

```bash
brew install --cask isitlive/tap/pica

# 后续版本升级
brew upgrade --cask pica
```

**方式二：零依赖官方安装与原地升级脚本（安装与更新同一条命令）**

```bash
curl -fsSL https://isitlive.github.io/pica/install-macos.sh | bash
```

脚本直接从 GitHub Releases 拉取 Apple Silicon DMG，完整核验 `.sha256` 摘要与 `codesign` 后原子替换 `/Applications/Pica.app`，并自动将 `pica` CLI 链接进 `PATH`。由于不经浏览器下载，不会写入 `com.apple.quarantine` 标记，可直接打开。

也支持预览、指定版本与卸载：

```bash
# 仅预览操作，不修改磁盘
curl -fsSL https://isitlive.github.io/pica/install-macos.sh | bash -s -- --dry-run

# 安装指定版本
curl -fsSL https://isitlive.github.io/pica/install-macos.sh | bash -s -- --version v1.4.2

# 卸载 Pica.app 与 CLI 符号链接（绝不删除你的笔记与设置）
curl -fsSL https://isitlive.github.io/pica/install-macos.sh | bash -s -- --uninstall
```

**方式三：手动下载 DMG**

从 [GitHub Releases](https://github.com/isitlive/pica/releases/latest) 下载 `Pica-1.4.2-arm64.dmg` 与同名 `.sha256` 文件，核验摘要后将 `Pica.app` 拖入「应用程序」：

```bash
shasum -a 256 -c Pica-1.4.2-arm64.dmg.sha256
# 当前安装包使用 ad-hoc 签名；核验 SHA-256 无误后如遇系统拦截可执行：
xattr -dr com.apple.quarantine /Applications/Pica.app
```

---

### Windows（x64）

从 [GitHub Releases](https://github.com/isitlive/pica/releases/latest) 下载：

- **安装版（推荐）**：`Pica-1.4.2-windows-x86_64.msi` — 双击按当前用户安装，自动创建开始菜单入口与 `.md`「打开方式」，后续版本直接覆盖升级。
- **便携版**：`Pica-1.4.2-windows-x86_64.zip` — 解压即可运行 `pica-desktop.exe`，同目录附带 `pica.exe`。如需创建快捷方式与文件关联，可在目录中运行 `./Install-Pica.ps1`（加 `-SetDefault` 才设为默认程序），`./Uninstall-Pica.ps1` 仅移除入口不删笔记。

校验文件完整性（PowerShell）：

```powershell
Get-FileHash Pica-1.4.2-windows-x86_64.msi -Algorithm SHA256
Get-Content Pica-1.4.2-windows-x86_64.msi.sha256
```

---

### Linux（x86_64）

从 [GitHub Releases](https://github.com/isitlive/pica/releases/latest) 下载：

- **Debian / Ubuntu（DEB）**：

```bash
sha256sum -c Pica-1.4.2-linux-amd64.deb.sha256
sudo apt install ./Pica-1.4.2-linux-amd64.deb
```

- **通用发行版（便携 tar.gz，无需 root）**：

```bash
sha256sum -c Pica-1.4.2-linux-x86_64.tar.gz.sha256
tar -xzf Pica-1.4.2-linux-x86_64.tar.gz
cd Pica-1.4.2-linux-x86_64
./install.sh            # 默认安装到 ~/.local，失败自动回滚
# ./uninstall.sh        # 仅卸载程序，不删除笔记与设置
```

---

### 从源码构建

需要 Rust 工具链（`1.85+`），依赖全为开源纯 Rust 与系统图形接口：

```bash
git clone https://github.com/isitlive/pica.git
cd pica
cargo run --release --locked -p pica-desktop
# 同时构建 CLI
cargo build --release --locked -p pica-cli
```

---

## 2. 安全更新检查

- **桌面端**：打开 **设置 → 关于 → 检查更新**（可按需开启「启动时检查更新」，默认关闭且最多每 24 小时检查一次）。检查只匿名访问公开的 GitHub Releases API，下载过程边传边算 SHA-256，校验通过后由你点击打开安装包，绝不静默替换二进制。
- **命令行**：

```bash
pica update --json                       # 匿名查询是否有新版
pica update --download ~/Downloads --json # 下载并完成 SHA-256 校验
```

---

## 3. 四种打开方式，各司其职

| 启动方式 | 适用场景 | 窗口与文件边界 |
| --- | --- | --- |
| **键盘优先启动台**（`560×500`） | 无参数启动或切回启动台 | `↑/↓`、实时过滤、`⌘1–9` 直达；第 0 项新建随手记，第 1 项打开工作区，下方直列最近工作区与单文件 |
| **随手记（Quick Note）** | 临时想法、剪贴草稿、会议记录 | 独立 `900×640` 窗口 + 轻量左侧收件箱；支持通过三阶段安全迁移一键移入正式工作区，不覆盖工作台尺寸 |
| **单文件独立编辑** | 从 Finder / 终端直接打开一篇散落 `.md` | 独立窄框原路径读写，不扫描父目录、不在原地生成任何 `.pica-*` 元目录 |
| **完整工作区模式** | 长期知识库、论文/书稿、团队文档 | 完整文件树、画廊、多栏分屏、全文检索、批注、词库、媒体库与备份同步 |

---

## 4. 高频快捷键速查

所有快捷键均可在 **设置 → 快捷键** 中自定义录制（即时落盘、自动检测冲突）：

| 功能 | macOS | Windows / Linux |
| --- | --- | --- |
| **快速打开（文件 / 标题 / 全文）** | <kbd>⌘</kbd> <kbd>P</kbd> | <kbd>Ctrl</kbd> <kbd>P</kbd> |
| **命令面板** | <kbd>⌘</kbd> <kbd>K</kbd> 或 <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>P</kbd> | <kbd>Ctrl</kbd> <kbd>K</kbd> 或 <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>P</kbd> |
| **工作区全文与正则搜索** | <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>F</kbd> | <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>F</kbd> |
| **文内查找 / 替换（右上零位移悬浮）** | <kbd>⌘</kbd> <kbd>F</kbd> / <kbd>⌥</kbd> <kbd>⌘</kbd> <kbd>F</kbd> | <kbd>Ctrl</kbd> <kbd>F</kbd> / <kbd>Ctrl</kbd> <kbd>H</kbd> |
| **添加批注** | <kbd>⇧</kbd> <kbd>⌘</kbd> <kbd>M</kbd> | <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>M</kbd> |
| **无损格式化当前文档** | <kbd>⇧</kbd> <kbd>⌥</kbd> <kbd>F</kbd> | <kbd>Shift</kbd> <kbd>Alt</kbd> <kbd>F</kbd> |
| **打开/关闭全舞台设置** | <kbd>⌘</kbd> <kbd>,</kbd>（<kbd>⌘</kbd> <kbd>W</kbd> / <kbd>Esc</kbd> 关闭） | <kbd>Ctrl</kbd> <kbd>,</kbd>（<kbd>Ctrl</kbd> <kbd>W</kbd> / <kbd>Esc</kbd> 关闭） |
| **切换活动与通知中心** | <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>N</kbd> | <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>N</kbd> |
| **添加 / 跳转行书签** | <kbd>⌘</kbd> <kbd>F2</kbd> / <kbd>⌥</kbd> <kbd>F2</kbd> | <kbd>Ctrl</kbd> <kbd>F2</kbd> / <kbd>Alt</kbd> <kbd>F2</kbd> |
| **Agent 审阅导航 / 保留 / 撤销** | <kbd>⌥</kbd> <kbd>↑</kbd> <kbd>↓</kbd> / <kbd>⌥</kbd> <kbd>↵</kbd> / <kbd>⌥</kbd> <kbd>⌫</kbd> | <kbd>Alt</kbd> <kbd>↑</kbd> <kbd>↓</kbd> / <kbd>Alt</kbd> <kbd>Enter</kbd> / <kbd>Alt</kbd> <kbd>Backspace</kbd> |
