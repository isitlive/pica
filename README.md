<div align="center">
  <img src="docs/assets/pica.svg" alt="Pica logo" width="88" height="88">

  <h1>Pica</h1>

  <p><strong>本地优先的原生 GPU Markdown 知识工作台与 AI 协作控制面</strong></p>
  <p><em>Local-first native GPU Markdown workbench with lossless CST and reviewable AI edits.</em></p>

  <p>
    <a href="https://github.com/isitlive/pica/releases"><img src="https://img.shields.io/badge/version-1.9.0-6f42c1" alt="Version 1.9.0"></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-blue" alt="Apache-2.0 license"></a>
  </p>

  <p>
    <a href="https://isitlive.github.io/pica/">中文文档</a> ·
    <a href="https://isitlive.github.io/pica/en/">English Docs</a> ·
    <a href="https://github.com/isitlive/pica/releases/latest">下载安装</a> ·
    <a href="docs/feature-status.zh-CN.md">能力清单</a> ·
    <a href="skills/pica/SKILL.md">Agent Skill</a>
  </p>
</div>

## 特色

- **纯本地、无锁定**：直接打开任意目录或单文件，始终是标准 `.md`，保留原始换行与未改动字节。
- **原生 GPU 速度**：Rust + Rune 构建，无 Electron / WebView，统一卡片式界面与丝滑分层动效。
- **写得稳、不跳版**：无损增量 CST（CommonMark 652/652），实时预览 / 源码 / 只读三视图零跳变。
- **AI 可控协作**：`pica` CLI 直连实时会话，AI 改动走文内高亮审阅与单步撤销，最终确认归你。

## 核心功能

- **写作与排版**：实时预览 / 源码 / 只读切换、2D 连续编辑表格、RaTeX 数学公式、原生 GPU 矢量 Mermaid、80+ 语言高亮与无损格式化。
- **知识组织**：全文搜索、大纲与书签、双链与脚注、术语词库、全局随手记收件箱与多窗格分屏。
- **富媒体与阅读**：图片卡片放大预览、本地媒体库管理、音视频内嵌播放与纯 Rust PDF 分屏阅读。
- **历史与备份**：本地版本历史（渲染态差异对照、按段还原）与去重备份同步（本地 / S3 / WebDAV）。
- **离线交付**：免联网多格式导出（Markdown / HTML / PDF / DOCX / EPUB 等）与静态站点一键发布。
- **AI 控制面**：`pica` CLI 与 Agent Skill，支持结构化读写、写时门禁校验与实时审阅提案。

## 安装

预编译安装包覆盖 **macOS（Apple 芯片）**、**Windows x64** 与 **Linux x86_64**，见 [Releases](https://github.com/isitlive/pica/releases/latest) 与[安装说明](docs/desktop-release.zh-CN.md)。

```bash
# macOS (Homebrew)
brew install --cask isitlive/tap/pica

# macOS 一键脚本
curl -fsSL https://isitlive.github.io/pica/install-macos.sh | bash
```

从源码构建（需 Rust 1.99.1+）：

```bash
git clone https://github.com/isitlive/pica.git && cd pica
cargo build --locked --release -p pica-desktop -p pica-cli
```

## 更多

- [技术文档与架构](docs/README.md) · [参与开发](CONTRIBUTING.md)
- 主仓库采用 [Apache-2.0](LICENSE)（第三方声明见 [NOTICE](NOTICE)），插件示例采用 [MIT](examples/plugins/LICENSE)。
