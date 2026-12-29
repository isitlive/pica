# 备份、同步、导出与发布

写完一篇深度长文只是开始。Pica 为你内置了从**本机统计洞察**、**存储库清理**、**内容寻址去重备份**到**随包离线多格式出版**与**静态站发布**的完整工具链，全程无第三方账号绑架。

---

## 1. 状态栏统计浮层 × 文件与存储维护

`v1.4.2` 将“随时看一眼写作数据”与“低频整理磁盘空间”清晰拆分为两个顺手入口，所有统计数据严格只保存在本机：

- **状态栏紧凑统计浮层**：点击底部状态栏的字数 / 预计阅读时间，立即弹出自适应高度的统计卡片，展示当前文档字数、字符与段落（实时包含未保存草稿）、近 7 天写入活跃度与工作区总览。
- **一键直达存储维护**：点击浮层底部的 **「管理存储…」**（或打开 **设置 → 文件与存储**），查看各目录行数分布环形图、`.pica-assets` 磁盘构成，并一站式执行：
  - **散落媒体收纳**：先预览方案，默认保留原件，改写引用时原样保留 BOM、换行与查询参数（CLI：`pica media collect --dry-run --keep-originals`）；
  - **孤立媒体清理**：安全回收未被任何笔记引用的 `.pica-assets` 副本（CLI：`pica media gc --dry-run`）；
  - **空目录一键清理**：安全移除嵌套空目录，严格保护 `.git`、`.pica-*`、隐藏目录与符号链接（CLI：`pica clean --dry-run`）。

<PicaShot
  light="/images/stats-popover-light.png"
  dark="/images/stats-popover-dark.png"
  alt="Pica 状态栏使用统计浮层（亮色）"
  alt-dark="Pica 状态栏使用统计浮层（暗色）"
  caption="点击底部状态栏字数即可弹出紧凑统计浮层，不打断当前正文阅读；需要深度清理磁盘时点击「管理存储…」直达设置页。"
/>

---

## 2. 内容寻址去重备份与多端同步（`pica-sync`）

Pica 用默认开启的官方插件 `backup_sync` 取代了复杂的面向用户的 Git 面板，把时间留给写作：

- **开箱即用的本地高速快照**：默认免加密去重备份至 `Documents/Pica Backups/<工作区名>`，支持手动（`BackupNow` / `SyncNow` 命令）与后台定时静默备份；
- **零常驻内存膨胀**：快照元数据按需延迟加载，即使工作区包含上万文件与数十个历史快照，启动快照堆占用依然为 `0 B`；
- **开放对象存储与 WebDAV**：支持 AWS S3、Cloudflare R2、阿里云 OSS、MinIO 与标准 WebDAV，可选开启 **ChaCha20-Poly1305 客户端端到端加密**；
- **完整历史与 CLI 支持**：任意历史快照可预览与还原，孤立数据块一键 GC；同步配套 `pica backup` 全套命令行工具。

---

## 3. 免 Pandoc 便携 Markdown 与批量导出引擎

当你只想把笔记发给协作者、放进另一个仓库或粘贴到其他平台时，不需要重量级排版引擎：

```bash
# 免 Pandoc 便携 Markdown：自动降级自定义语法、展开词库、拷贝并重写媒体路径
pica export note.md \
  --to markdown --portable \
  --assets-dir ./dist/assets \
  --split-media-by-kind \
  --glossary-mode footnotes

# 整个工作区并发批量导出，跨笔记媒体按哈希去重、增量跳过未改文件
pica export --workspace --all \
  --to markdown --portable \
  --shared-assets-dir ./dist/assets \
  --incremental --jobs 4 --dry-run --json
```

`pica-export::batch` 同时支持目录镜像、`--flat --collision suffix`、按 `.gitignore` / `.picaignore` / Frontmatter 草稿与标签过滤、跨笔记链接策略（`rewrite` / `plain` / `strict`）以及 staging 原子输出防覆盖。

---

## 4. 随包离线多格式出版（HTML / PDF / DOCX / EPUB / Typst / LaTeX / PPTX）

所有非 Markdown 导出均遵循**两阶段离线安全管线**：

1. Pica 从内部唯一的 `pica-markdown` CST 直接生成标准 Pandoc JSON AST（绝不把原始文本交给外部解析器猜语法）；
2. 调用随安装包分发的固定版 **Pandoc 3.14**、**Typst 0.15.1** 与 **Noto Sans SC（Regular + Bold）** 离线渲染成品。

安全边界：
- 子进程清空环境变量并挂死代理（`127.0.0.1:9`），静态拒绝 Typst `@preview` 远端包注入，**导出过程绝对零联网、绝不扫描用户 `PATH`**；
- 导出抽屉顶部常驻「重新检查」按钮（完整运行时校验位于 **设置 → 关于**）；导出完成后中上方弹出微胶囊并附带「在文件管理器中显示」。

::: tip 关于 PDF 中的彩色 Emoji
出于「仅使用官方可验来源」的供应链约束，随包字体包含 Noto Sans SC（正文与中文粗体）以及 Typst 内置的 DejaVu Sans Mono 与 New Computer Modern Math，不包含第三方 Emoji 彩色字体。导出含 Emoji 的文档为 PDF 时，导出面板会主动提示。
:::

---

## 5. 统一发布中心、静态站点与飞书同步

- **静态文档站点（`site_publishing` 插件 / `pica export-site`）**：生成带左侧目录树、卡片目录、面包屑与亮/暗双主题的静态站；共用 `.pica-cache/site-html/` 渲染缓存，支持 `.pica-site.toml` 与 Frontmatter `draft: true` / `publish: false` 精确控制可见范围，并将**语法工坊里的字号、行高与自定义块样式直接随站写入样式表**。
- **模态发布中心与 GitHub 文档站（`github` 插件 / `pica publish-site`）**：经统一模态 `PublishCenter`（各向导带 `← 返回`）驱动本地静态站与 GitHub Pages 发布，支持设备码登录、钥匙串凭据、受限内部 Git 引擎（`core.hooksPath=/dev/null`，参数数组无 shell 注入）以及顶层 `Pull` / `Push` 命令。
- **飞书云空间双向同步（`feishu` 插件）**：基于 `pica-lark` 支持飞书原生 `.md` 与在线 Docx 文档三方合并同步，CLI 路径可在面板内联配置。
