# Pica 能力状态

本页如实说明 Pica 当前「已经能用、部分实装、正在规划」的全部功能。桌面端「设置 → 关于 → 打开能力状态页」链接指向本文件在 `main` 分支上的最新版本。

> **本次核对**：2026-12-31（`v1.9.0`，**19 个 Workspace Crate**，**4 个官方内置插件**）。
> 旧 GPUI 历史版本已归档于分支 `archive/main-gpui`（标签 `archive-gpui-main`）。

### 状态含义
- **已实装**：功能已合入 `main`，可通过界面或 CLI 使用并具备自动化回归测试。
- **部分实装**：主链路可用，但存在明确边界或待真机/后续补齐的缺口（写在说明中）。
- **规划中**：已有清晰的 GitHub Issue 与验收标准，尚未开始编码实现。

---

## 1. 启动、窗口与工作区导航

| 能力 | 状态 | 说明 |
| --- | --- | --- |
| 键盘优先紧凑启动器（`560×500`） | 已实装 | 无参数启动或返回启动器时弹出居中紧凑窗口，支持 `↑/↓`、`Enter`、`Esc`、实时搜索过滤与 `⌘1–9 / Ctrl+1–9` 快捷键：默认第 0 项「新建随手记」，第 1 项「打开工作区…」，其下直列最近工作区与最近单文件；进入完整工作区恢复其保存尺寸，进入随手记/单文件切至独立 `900×640` 常规笔记窗口，两者互不覆盖持久化几何 |
| 随手记（Quick Note）与单文件模式 | 已实装 | 随手记采用独立 `900×640` 常规笔记窗口，左侧活动栏直达（`⇧⌘N / Ctrl+Shift+N`）并在顶栏左侧提供一键 **`← 返回 <工作区名>`** 快速往返；内置统一圆角浮动卡片样式的虚拟化收件箱列表与原子防冲突新建；单篇保留「移入工作区」，批量归类与合并交由 `pica inbox list/read/new/move/merge` 控制面；外部单文件原路径读写，不生成 `.pica-*` 元目录 |
| 系统菜单栏常驻托盘入口 | 已实装 | 全局快速入口（分组菜单含新建随手记、固定/最近工作区、打开文件夹/文件、打开启动台与退出 Pica，设置中可随时启停；macOS/Windows/Linux 实机主点击菜单弹出与焦点行为需真机复核） |
| 左侧文件树、文件夹画廊与面包屑位置栏 | 已实装 | 支持画廊/列表下钻浏览、排序、摘录预览、星标置顶、新建、重命名、删除、拖拽移动和 `.gitignore`/`.picaignore` 过滤。点击已打开的文件回到对应标签页或分屏；改名或移动成功后未保存草稿自动跟随新路径，未改写的引用会列出数量、首个受影响文件与原因 |
| 悬浮标签列表与最多 4 窗格分屏 | 已实装 | 支持拖拽排序、数字键切换、前进/后退与重开关闭的标签；标签较多时点击顶栏网格按钮在按钮下方**悬浮弹出**紧凑竖排标签列表（零垂直推挤，支持当前高亮、逐项关闭与「关闭其他」）。各分屏在正文大卡内切分，独立保存光标、视图模式与滚动位置，共享正文 `Rope` 与撤销记录 |
| 快速打开与实时全文搜索 | 已实装 | `⌘P / Ctrl+P` 统一融合「全部 / 文件与标题 / 全文内容」三栏切换，回车直达行首；最左活动栏收束为极简 4 图标（`文件`、`搜索`、`随手记`、`专注模式`），已移除低频命令面板，所有有效能力在原生菜单、设置或主界面拥有直达入口 |
| 统一圆角浮动卡片与五层分级动效 | 已实装 | 对称 `8pt` 凹陷壳层承托全套 `10pt` 圆角浮动纸面卡片（左文件/搜索/随手记卡、正文卡、右大纲/书签卡、可拖拽底部工作台），三卡顶栏对齐 `38pt` 水平基线；专注模式化为四周均匀 `8pt` 留白的桌面纸张；空文档欢迎页居中对齐并支持失效「最近编辑」自动刷新与自愈提示；设置页改为独立不透明舞台层平滑缩放开合（零底层重影）；正文编辑零延迟（由 5 场景 120Hz `scripts/pica-motion-check.py` 守护） |
| 多窗口与独立工作区 | 部分实装 | 同规范根共享同一份 `WorkspaceSession` 与文档实例，互不包含的不同目录各自独立；非 Unix 平台单实例路由与多窗口完整布局持久化待补齐 |

---

## 2. 编辑、排版与富内容

| 能力 | 状态 | 说明 |
| --- | --- | --- |
| `源码` / `实时预览` / `只读` 三模态编辑与折叠 | 已实装 | 单一增量无损 Green/Red CST（CommonMark 652/652 全通过），单窗格视图切换器与书签归位于底部状态栏左侧向上弹出；支持 GFM、YAML/TOML Frontmatter、CJK 友好强调、`==高亮==`、Callout、上下标、脚注与术语释义；**实时预览与只读阅读共用统一空行与段距公式，切换模式垂直排版 1:1 零跳变**；只读模式保留完整标题 / `:::fold` / `:::proof` / Callout 折叠；Syntax Studio 显性展示内置 `:::fold` / `:::proof` 规则并支持覆写与一键恢复默认 |
| 等高连续选区、源码复制与底部悬浮选区栏 | 已实装 | 跨中英文/粗体/代码/公式选区合并为严格等高连续高亮；默认复制（`⌘C / Ctrl+C` 与选区栏最左主按钮）输出纯净精确的原始 Markdown 源码；选区栏在当前 Markdown 栏底部居中浮现，拖选及 IME 组词时自动隐藏，窄栏自动将低频动作收进 `•••`；图片支持点击打开 `10pt` 卡片式放大预览（滚轮/捏合缩放、指针锚定双击放大 ↔ 适应切换、拖拽平移、高分原图与 SVG 动态重光栅化、同文档多图切换、复制/导出，实时与只读/表格均可用）与 `ImagePropsPopover` 宽幅调整；工作区只读模式保留复制与搜索，单文件只读模式隐藏工具栏 |
| 智能成对输入、选区包裹与 2D 表格连续流 | 已实装 | 选中文本按 `*`/`~`/`=`/`$`/`` ` `` 及中英文成对括号引号自动包裹；IME 组合态冻结防误触；2D GFM 表格采用居中卡片式自适应智能排版（窄表紧贴内容、宽表按列权页内自动折行以极力避免横向滚动，零 `.pica-meta` 表格样式存储、移除手动列对齐与列宽拖拽），支持原位单元格编辑（绝不退回原始 `\| --- \|` 源码）、顶部静谧操作条（行列增删与一键可撤销删除表格）、单元格内公式/图片/脚注，末格 `Tab`/`Enter` 自动续行 |
| RaTeX 数学公式与原生 GPU 矢量 Mermaid | 已实装 | 支持行内 `$...$` 与行间 `$$...$$`、`\[...\]` 数学公式，独立行间公式自动右对齐编号 `(1)/(2)` 并兼容 `\tag{...}`，编辑期就地智能贴靠实时预览不遮源码（含一键可撤销删除）；公式、Mermaid、图片、围栏代码与音视频块在编辑态操作栏、浮窗编辑器、图片属性弹层及编辑态图片预览均提供一键可撤销删除键（自动整理空行、`⌘Z / Ctrl+Z` 无损恢复，只读模式隐藏）；公式与 Mermaid 浮卡编辑器统一采用上预览、下代码的卡片式上下布局，并在两张内卡之间的凹槽提供可拖动调整高度的分隔条（双击重置，短公式垂直居中）；Mermaid 原生 GPU 矢量绘制并支持滚轮/双指/双击缩放与平移，只读阅读模式点击 Mermaid 图可直接打开同款 `10pt` 卡片式放大预览（后台线程异步化跟踪于 [#419](https://github.com/isitlive/pica/issues/419)） |
| 围栏代码语法高亮与无损文档格式化 | 已实装 | 纯 Rust `rune-highlights` 后台语法高亮（80+ 语言，支持 `--no-default-features` 降级）与一键复制；`Shift+Alt+F` 与 `pica format` 基于同一 CST 无损格式化，支持 Level 1 严格等价（CJK/Emoji/公式表宽对齐、块间空行与可选中英混排留白）与 Level 2 安全修复（表格补齐、列表重排、嵌套围栏升阶），单块 `--block-ref` 局部增量校验，单事务可撤销 |
| 并行缓存诊断与二标签可拖拽底部工作台 | 已实装 | 全库多核分片并行扫描 + `(mtime, size)` 跨次缓存 + 本地资源反向依赖表（删图/改图自动失效并触发 `VMD203`）；编辑热路径快慢分层；内置结构与 `VML005` 自定义正则诊断规则（静默兼容旧 `.pica-lint.toml` 中的 `[aesthetics]` 字段）；与 `Agent 审阅` 统一收敛于可拖拽调高/展开的 2 标签底部工作台（`问题 \| Agent 审阅`），底栏零红字压迫 |
| 统一排版引擎与全舞台语法工坊（Syntax Studio） | 已实装 | `DocumentStyleSheet` + `ResolvedPageRail` + `ResolvedLineRules` 统一计算行高余量、边白零抖动源行号槽（`关闭 / 静谧跟随 / 极淡常驻`，窄屏自动退让、点击复制 `file:line`）与标题级别徽章；支持 `.pica-syntax.toml`、受控 `override_core` 与全舞台 Syntax Studio 可视化调参（`全局 / 工作区 / 打开配置文件`） |
| 长文档虚拟化与精准跳转 | 已实装 | 超过 64 个块自动切换 `El::virtual_rows` 视口排版，超过 2,048 个块抽样估计屏外行高；单块超过 64 KiB 启用 8 KiB 预览窗口；支持直跳文首、末尾空行与查找命中 |
| 大纲、书签与搜索并读 | 已实装 | 右栏收束为清爽 2 标签 `大纲 \| 书签`（无蓝色左竖条的克制高亮，支持跨章节自动跟随，点击书签跨折叠直跳原文）；搜索结果支持直接并读对照 |
| 文内查找与替换 | 已实装 | `⌘F / Ctrl+F` 查找，`⌥⌘F / Ctrl+H` 替换。计数变化与展开替换时关闭按钮保持原位，窄窗选项自动换行。编辑时仅输入查找词，关闭后恢复原选区与滚动位置。主动跳转或在阅读模式下查找会停留在命中处。长文档与正则检索使用后台任务，丢弃过期结果 |
| 脚注与独立词库小仓库（`.pica-glossary/`） | 已实装 | 支持 `[^id]`、`*[术语]: 释义` 与 `[[term:术语\|显示文本]]`，支持工作区 `.pica-glossary/` + 可选全局词库、Aho-Corasick 毫秒级匹配、悬浮卡一键收录/标为已掌握、`pica glossary` CLI 及 Markdown/HTML/PDF 三种导出模式（`plain` / `footnotes` / `appendix`） |
| 统一本地历史、已发布版本与外部冲突保护 | 已实装 | 打开与保存时去重保留本机快照，与已发布 Artifact 统一收口于历史视图（`全部 \| 本地快照 \| 已发布版本`）；精简为 **`快照 \| 修订 \| 当前稿`** 与明确按钮样式的**按住看原文**；修订视图统一采用**只读 Markdown 状态切换高亮对照**（松手看渲染后的当前版本并高亮改动处，按住「按住看原文」原地切到渲染后的快照原文并高亮删改处，按 CST 块级虚拟化杜绝大段/表格/列表/链接改动回退到源码，仅主动点击「源码」才查看原始 Markdown diff）；完整渲染 Callout（含深色模式配色与内嵌表格）、多段与列表修订、简洁图片占位卡；按段或整篇还原均走事务支持 `Mod+Z` 撤销；外部磁盘变更绝不静默覆盖 |
| 输入法与大写锁定指示器（#582、#681） | 部分实装 | 基于 Rune 原生输入源与转换模式：无黑边光标上方 `中` / `A` 切换时短暂缩放、输入即收；系统未报告输入模式时，光标旁不显示推测的语言，状态栏用问号标明最近一次输入。状态栏默认显示极简短标（`EN` / `中` / `日` / `한` / `EN ⇧` / `EN ⇪`，悬停显示完整名称），并可在「设置 → 编辑器」自由配置语言/修饰键/输入法引擎映射；紧贴右侧信息组最左端（`spacer()` 旁），按住 `Shift` 或切换状态时仅向左伸展，**对字数、光标、Agent 与铃铛零横向位移**。Linux X11 下 IBus 取消候选的偶发残留跟踪于 [#690](https://github.com/isitlive/pica/issues/690) |

---

## 3. 媒体库、PDF、存储维护与备份

| 能力 | 状态 | 说明 |
| --- | --- | --- |
| 统一分类隐藏媒体库（`.pica-assets/`） | 已实装 | 导入图片（含 SVG）/音频/视频按魔数探测类型自动收纳至 `.pica-assets/{images,audio,video}/` 并写入 `ledger.json`（SHA-256 唯一溯源与发布 URL 映射）；文件树与目录页默认隐藏该库；支持图片宽幅调整（`![alt\|width]` 与 `<img width>`） |
| 散落媒体收纳、孤立清理与空目录清理 | 已实装 | 桌面统一归位于「设置 → 文件与存储」（同时在状态栏统计浮层提供「管理存储…」直达），并配套 `pica media collect --dry-run --keep-originals`、`pica media gc [--dry-run]` 与 `pica clean [--dry-run]`；改写链接保留 BOM/换行/查询参数，严格保护 `.git`、`.pica-*` 与符号链接 |
| 独立媒体查看与内嵌音视频播放 | 已实装 | 非 Markdown UTF-8 文本复用 `Rope` 源码编辑；图片支持缩放平移查看；内嵌与独立音视频通过 Rune 跨平台播放器播放（已修复 macOS 遮挡帧自唤醒卡死 [#417](https://github.com/isitlive/pica/issues/417)） |
| 纯 Rust PDF 分屏阅读（`hayro`） | 已实装 | 支持分屏、连续滚动、缩放、页码跳转、`positioned_text` 文字选区与 Markdown `[批注](file.pdf#page=3)` 联动（进一步拖拽体验完善跟踪于 [#421](https://github.com/isitlive/pica/issues/421)） |
| 嵌入式内容寻址去重备份与同步（`pica-sync`） | 已实装 | 作为默认开启的官方插件呈现于「设置 → 备份与同步」，默认免加密高速备份至 `Documents/Pica Backups/<工作区名>`，支持手动/定时静默备份、历史快照还原、孤立块 GC，以及 S3 / R2 / OSS / MinIO / WebDAV 与可选 ChaCha20-Poly1305 端到端加密（配套 `pica backup` CLI） |

---

## 4. 导出、静态站点与外部同步

| 能力 | 状态 | 说明 |
| --- | --- | --- |
| 免 Pandoc 无损便携 Markdown 导出 | 已实装 | 桌面导出面板与 `pica export --to markdown --portable --assets-dir <DIR> [--split-media-by-kind] [--media-base-url <URL>] [--glossary-mode <MODE>]` 直接通过 CST 降级自定义语法、展开词库、复制引用媒体并改写路径，无需外部工具 |
| 批量笔记导出引擎与统一 `--dry-run` / `--json` | 已实装 | `pica-export::batch` 与 `pica export` 批量模式支持多路径/目录递归/`--workspace --all`、忽略与标签筛选、目录镜像与 `--flat`、`--shared-assets-dir` 跨笔记哈希去重、跨笔记链接策略、`--jobs` 并发、`--incremental` 增量跳过与 staging 原子发布 |
| 随包离线多格式导出（HTML/PDF/DOCX/EPUB/Typst/LaTeX/PPTX 等） | 已实装 | 统一由 `pica-markdown` CST 转 Pandoc JSON AST 交给随包 Pandoc 3.14 / Typst 0.15.1 / Noto Sans SC 执行，零联网；导出抽屉头常驻重新检查按钮，完成后弹中上胶囊附「在文件管理器中显示」 |
| 静态站点构建、渲染缓存与发布范围隐藏 | 已实装 | `pica export-site` 与模态「发布中心」生成带目录树/卡片/面包屑/双主题的静态站，共用 `.pica-cache/site-html/` 缓存，支持 `.pica-site.toml` 与 Frontmatter `draft: true` / `publish: false` 精确隐藏，并将样式工坊字号、行高与规则随站写入样式表 |
| 内部 Git 站点发布与 GitHub 文档站发布 | 部分实装 | `pica publish-site`、统一 `PublishCenter` 模态发布向导、GitHub 设备码登录与 Pull/Push 命令均在本地裸仓库与假服务全链路验证；真机 GitHub Pages 实测持续补充中 |
| 飞书云空间原生 `.md` 与在线 Docx 双向同步 | 部分实装 | `pica-lark` 核心、Docx 转换、三方合并与桌面面板已落地，依赖真实飞书账号的环境待手工实测 |

---

## 5. 设置、通知、统计、插件与 CLI / AI 协作

| 能力 | 状态 | 说明 |
| --- | --- | --- |
| 即时落盘全舞台设置（3 组 9 节，`SETTINGS_VERSION = 18`） | 已实装 | `⌘, / Ctrl+,` 全舞台覆盖打开（`⌘W / Esc` 仅关闭设置页不关后台标签），所有改动即时原子落盘，无底部保存/放弃栏；外观已合入「通用」，包含写作（通用、排版、编辑器、快捷键）、工作区（文件与存储、备份）、应用（插件、权限、关于）共 9 节 |
| 启动权限引导页与「设置 → 权限」专区 | 已实装 | 针对无 Apple 开发者证书的 ad-hoc macOS 构建每次更新会重置系统授权的场景，在 macOS 首次启动、检测到版本/二进制签名变更或工作区目录失权时自动展示独立启动权限页（日常已就绪直接进入主界面，也可随时跳过或重跑）；集中检测与引导「文件和文件夹（桌面/文稿/下载/最近工作区）」「完全磁盘访问（推荐）」「钥匙串凭据」，支持一键触发系统授权弹窗、直达对应系统设置面板、访达定位 `Pica.app` 与切回窗口自动复检；「设置 → 权限」同时汇集第三方插件权限与 Agent 的只读、先提案、文内审阅、自动保存四种模式。可选限制已连接 CLI 的最高写入权限，默认关闭。只读始终限制已连接的 CLI |
| 状态栏紧凑统计浮层与文件存储维护 | 已实装 | 状态栏点击字数/阅读时间弹出紧凑统计浮层（当前文档字数/行段、近 7 天活跃、工作区概览），并通过「管理存储…」一键进入「设置 → 文件与存储」查看目录行数分布环形图、执行 `.pica-assets` GC、散落媒体收纳与空目录清理；所有统计仅存本机 |
| 轻快对称底栏、上方居中 Toast 与运行错误记录 | 已实装 | 底栏高度 `32pt`、上下边距严格对称，移除 `99+` 红字胶囊与行列号，仅保留左（保存徽章、视图切换）与右（输入法、紧凑统计芯片、无数字底部面板图标）；底部工作台仅留 `问题 \| Agent 审阅` 2 标签；所有级别 Toast 统一上方居中（最新置顶、同类去重、上限 3 条保护警告/错误、悬停全栈暂停、强制有限消退），并已清除无意义成功提示噪音；真实 `Error/Warning` 自动归入「设置 → 关于 → 运行错误与诊断记录」（最近 50 条，支持一键复制与清除，并通过 `pica status --json` 只读暴露） |
| 逐块 Agent 审阅 | 已实装 | 状态栏 `Agent` 打开改动清单，支持查看原文、逐块比较与多 Agent 三方合并。单处修改只显示一组操作。`Alt+↑/↓` 跳转，`Alt+Enter / Backspace` 只处理当前项。Agent 可通过 `--review-note` 将不确定的修改单独提案。批量处理常规修改会留下这些问题。正文版本变化后，旧建议提示重新核对并可逐项移除。区分已保存、待保存与已有手动修改的草稿。详见[审阅协议](mcp-server.zh-CN.md) |
| 4 个官方内置插件与本地第三方插件安装 | 已实装 | 12 项核心写作/阅读能力已内建常开；「设置 → 插件」保留 **4 个官方内置插件**（附绿色官方认证勾标，`backup_sync` 默认开启；`github`、`site_publishing`、`feishu` 默认关闭；原 `github_manager` 已并入 `github`，`ai_prompts` 已移除），并支持桌面与 `pica plugins install/uninstall` 安装本地 `plugin.toml` 第三方插件 |
| `pica` CLI 控制面（34 条命令）与校验门禁 | 已实装 | 覆盖 `skill / op / update / status / daemon / watch / open / ui / style / prompt / glossary / artifact / plugins / doc / inbox / proposal / call / check / format / verify / export / export-site / publish-site / search / backup / media / clean`；支持 `block_ref`（`#3~k7f2`）稳定锚点、全局随手记归类合并（`pica inbox`）、无焦点 `pica open`、`pica verify` 门禁、`pica doc apply --format-touched --verify` 写时守卫与 Visual Co-Pilot（`pica ui targets / spotlight / act`）；配套版本强绑定 [`skills/pica/SKILL.md`](../skills/pica/SKILL.md) |
| 独立 `pica daemon` 与 Windows IPC（#420） | 部分实装 | `pica daemon`（含 HTTP v1 / SSE）、`pica watch` 与统一 `--dry-run` / `--json` 已实装；Windows 原生命名管道 IPC 传输待补齐 |
| 第三方纯 Rust 沙箱插件生态 | 已实装 | 单一真相源 `plugin-contract.json` + Codegen 防漂移；基于纯 Rust `rune-psychoscript` 休眠态沙箱运行时（`plugin.toml`、冷启动 0 VM / `64 KiB` 休眠队列 / 空闲自动回收）、3 原语事务桥（`__pica`/`__print`/`__guide`，单步 `Mod+Z` 原子撤销 + 异常全量回滚）、`@rune/ui` 零 VDOM 原生面板与热重载、`DecisionCard` + `450 ms` `SettleGuard` 高危权限三态审批与 SHA-256 哈希绑定、`{{secret:name}}` 零明文密钥代理、3-Strike 熔断与 `pica plugins doctor`，含 2 个外部示例插件（`examples/plugins/`），详见 [#422](https://github.com/isitlive/pica/issues/422)、[#502](https://github.com/isitlive/pica/issues/502) |
| Markdown Artifact 发布（#425） | 已实装 | 支持 `pica artifact publish`（内置 `note` / `daily-brief` / `tech-research` / `paper-reading` / `meeting-notes` 布局校验、dry-run、修订历史并入统一本地历史 Diff） |
| 渲染保障验证与 `.pica-lint.toml` 自定义规则 | 已实装 | `pica verify`（含 `--stdin`）对齐桌面 RaTeX 排版与 Mermaid 布局/SVG 渲染校验；支持 `VML005` 自定义正则规则及一键 QuickFix，并对旧 `.pica-lint.toml` 中的 `[aesthetics]` 字段静默向后兼容 |

---

## 6. 平台、性能与五层自动化质量门禁

| 能力 | 状态 | 说明 |
| --- | --- | --- |
| [桌面发布与版本更新](desktop-release.zh-CN.md) | 已实装 | Apple 芯片（`arm64`）macOS DMG（Homebrew Cask + 零依赖一键脚本；Intel Mac 最终支持 `v1.3.0`）、Windows MSI / ZIP、Linux DEB / tar.gz；GitHub Releases 稳定版检查、SHA-256 校验与确认后由用户安装 |
| 12 场景自动化 GPU 视觉与性能门禁（`pica-visual-check.py`） | 已实装 | 每次迭代自动检验深浅色极性、macOS 交通灯零重叠、零空闲重绘、零无键兄弟位移与长文档布局节点上限，覆盖随手记收件箱、分屏、统计浮层、书签、语法工坊与 400 行表格查找 |
| 5 场景 120Hz 动效与过渡健康门禁（`pica-motion-check.py`） | 已实装 | 基于 Rune 官方 `RUNE_MOTION_GATE` 与 `--trace`/`--strip`，在 120Hz 下自动验证侧栏/抽屉同步滑展、全舞台零闪动硬切、弹层/悬浮条过渡、真实 `rune_kit::Dialog` 弹窗与控件悬停弹簧、以及静止态 `the window draws none` |
| 性能与内存专项（CST ≤ 4 B/char、真机内存治理） | 部分实装 | #592 已根治 ~1.5 GiB `pica-sync` 快照常驻内存膨胀（10,000 文件 × 15 快照下启动快照堆占用 `0 B`，隔离桌面冷启动 Footprint `24.7 MiB`），接入 Rune `ImageCache` GPU 预算；CST ≤ 4 B/char 与上游字体占用基线继续跟踪于 [#419](https://github.com/isitlive/pica/issues/419) |
| Rune 深度特性接入与维护工具链 | 已实装 | 已接入 `region_with`、`prewarm_gpu`/`on_ready`、PDF `positioned_text`、纯 Rust `rune-highlights`（80+ 语言）、`sticky_top`、`capture_subtree`、`rune::print` 与按需 `--features tooling` 无头截图/动效门禁工具（详见 [系统架构](architecture.zh-CN.md) 与 [维护与 UI 自查指南](maintenance-and-ui-check.zh-CN.md)） |
| Linux 下 IBus 拼音取消候选（#689） | 部分实装 | X11 的 IBus 桥接偶尔不通知取消组词。点击正文或切换窗口时，编辑器会丢弃残留的预编辑文字，只保存已确认的内容。若按 Esc 后仍有带下划线的候选，先点一下正文再保存（[#690](https://github.com/isitlive/pica/issues/690)）。 |
