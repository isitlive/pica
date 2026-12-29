# 常见问题与排障（FAQ）

---

## macOS 提示“无法验证开发者”或应用已损坏怎么办？

Pica 当前使用开源项目常见的 ad-hoc 签名，尚未配置付费 Apple Developer 公证，因此**通过浏览器直接下载 DMG** 会被 macOS 自动打上 `com.apple.quarantine` 隔离属性。

最省心的做法是使用下面任一官方通道安装或升级（都不会触发隔离拦截，并自动安装 `pica` CLI）：

```bash
# 推荐：Homebrew Cask
brew install --cask isitlive/tap/pica

# 或：零依赖官方安装与原地升级脚本（内置 SHA-256 与 codesign 校验）
curl -fsSL https://isitlive.github.io/pica/install-macos.sh | bash
```

如果你已经从浏览器手动下载了 DMG，请先核验 `.sha256` 文件确认安装包来自官方 GitHub Releases，再移除隔离属性：

```bash
shasum -a 256 -c Pica-1.4.2-arm64.dmg.sha256
xattr -dr com.apple.quarantine /Applications/Pica.app
```

---

## 我的 Mac 是 Intel 芯片，还能运行 Pica 吗？

自 `v1.4.0` 起，官方预编译的 macOS DMG 聚焦 **Apple Silicon（M 系列 / `arm64`）**。Intel Mac 的最后一个官方预编译版本为 **`v1.3.0`**，可在 [GitHub Releases](https://github.com/isitlive/pica/releases/tag/v1.3.0) 直接下载；也可以按 [安装与快速开始](/getting-started#从源码构建) 中的说明在本地用 Cargo 从源码编译最新版本。

---

## 工作区里生成的 `.pica-*` 目录，哪些该提交进 Git，哪些该忽略？

Pica 绝不往你的 `.md` 文件正文塞专有字段，所有工作区辅助元数据都放在清晰的隐藏目录中（单文件模式不会生成任何 `.pica-*`）：

| 目录 / 文件 | 作用 | Git 建议 |
| --- | --- | --- |
| `.pica-assets/` | 统一收纳的图片、音频、视频及 `ledger.json` | **建议提交**（保证笔记图片与媒体完整随库迁移） |
| `.pica-comments/` | 按设备分目录存储的 W3C 批注线程 | **建议提交**（天然支持多人与多设备合并） |
| `.pica-glossary/` | 工作区独立术语词库 | **建议提交** |
| `.pica-syntax.toml` / `.pica-site.toml` | 工作区自定义语法样式与站点发布范围 | **建议提交**（团队共享统一排版与出版规则） |
| `.pica-cache/` | 静态站点 HTML 渲染缓存 | **加入 `.gitignore`**（可随时重建） |
| `.pica-publish/` | 本地发布状态记录 | 按需忽略 |

本地历史快照与使用统计保存在**系统用户数据目录**，不会出现在你的工作区文件夹内。

---

## 升级到 v1.4.2 后，原来的「设置 → 数据统计」和底部的「保存 / 放弃」按钮去哪了？

这两处都在近几轮架构收敛中做了更顺手的减法：

1. **设置改为即时落盘**：你在设置页改的任何一项都会立即原子保存，不再需要每次翻到底部点「保存」；外观选项也已合并入 **设置 → 通用**。按 <kbd>⌘W</kbd> 或 <kbd>Esc</kbd> 直接关闭设置覆层回到正文。
2. **只读统计与存储维护彻底分工**：
   - 想看字数、阅读时间与近 7 天写作活跃 → 直接点击**底部状态栏的字数区域**弹出紧凑统计浮层；
   - 想看目录行数分布环形图、清理 `.pica-assets` 孤立媒体、收纳散落媒体或清理空文件夹 → 点浮层里的 **「管理存储…」**，或直接打开 **设置 → 文件与存储**。

---

## 终端提示 `pica: command not found` 怎么办？

- **macOS**：使用 Homebrew Cask 或 `install-macos.sh` 安装会自动把 `pica` 链接进 `PATH`。若手动拖拽 DMG 安装，可自行建立符号链接：
  ```bash
  sudo ln -sf /Applications/Pica.app/Contents/MacOS/pica /usr/local/bin/pica
  ```
- **Windows**：MSI 安装版与便携版都自带 `pica.exe`（位于 `pica-desktop.exe` 同目录），将该目录加入用户 `PATH` 即可在任意终端调用。
- **Linux**：DEB 安装后位于系统 `PATH`；tar.gz 运行 `./install.sh` 后位于 `~/.local/bin/pica`（确认 `~/.local/bin` 在你的 shell `PATH` 中）。

---

## Linux 下使用 IBus 拼音输入法按 Esc 取消候选偶发残留怎么办？

部分 X11 桌面环境下的 IBus 桥接在按 `Esc` 取消候选时偶尔不会发送取消通知。Pica 已经加了保护：只要点击正文或切换窗口，编辑器就会自动丢弃未确认的预编辑文字，**保存时永远只落盘你真正确认过的正文**。如果按 `Esc` 后偶尔看到残留的下划线候选字，点一下正文再继续输入或保存即可（跟踪于 [#690](https://github.com/isitlive/pica/issues/690)）。

---

## 如何查看全部功能的真实完成度或反馈问题？

- 每一项能力的真实实现状态（含“已实装 / 部分实装”透明边界）均维护在 [能力状态清单](https://github.com/isitlive/pica/blob/main/docs/feature-status.zh-CN.md)（在桌面端也可通过 **设置 → 关于** 直达）。
- 遇到 Bug 或建议，欢迎附带你的系统版本与 `pica --version` 输出提交至 [GitHub Issues](https://github.com/isitlive/pica/issues)。
