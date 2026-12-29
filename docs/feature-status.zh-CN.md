# Pica 能力状态

本页如实说明 Pica 当前「已经能用、部分实装、正在规划」的全部功能。桌面端「设置 → 关于 → 打开能力状态页」链接指向本文件在 `main` 分支上的最新版本。

> **本次核对**：2026-12-29（`v1.4.4`，**19 个 Workspace Crate**，**4 个官方内置插件**）。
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
| 随手记（Quick Note）与单文件模式 | 已实装 | 随手记采用独立 `900×640` 常规笔记窗口（从启动器、托盘或最大化工作区进入均退回常规窗口并按屏幕可用区钳位），内置轻量虚拟化左侧收件箱列表（后台可取消扫描、CST 展示标题、点击切换含脏文档保护、历史空文件永不误删）与原子 `create_quick_note_file` 防冲突新建；移入工作区采用 `Plan → Commit → Source Cleanup` 三阶段流水线；外部单文件共享独立笔记窗口且原路径读写，不生成 `.pica-*` 元目录 |
| 系统菜单栏常驻托盘入口 | 已实装 | 全局快速入口（分组菜单含新建随手记、固定/最近工作区、打开文件夹/文件、打开启动台与退出 Pica，设置中可随时启停；macOS/Windows/Linux 实机主点击菜单弹出与焦点行为需真机复核） |
| 左侧文件树、文件夹画廊与面包屑位置栏 | 已实装 | 支持画廊/列表下钻浏览、排序、摘录预览、星标置顶、新建、重命名、删除、拖拽移动和 `.gitignore`/`.picaignore` 过滤。点击已打开的文件回到对应标签页或分屏；改名或移动成功后未保存草稿自动跟随新路径，未改写的引用会列出数量、首个受影响文件与原因 |
| 多标签展开面板与最多 4 窗格分屏 | 已实装 | 支持拖拽排序、数字键切换、前进/后退与重开关闭的标签；标签较多时点击顶栏网格按钮在标题栏下方平滑展开全宽多行 **Tab Deck** 一眼定位当前标签与一键清理。各分屏独立保存光标、视图模式与滚动位置，同一篇笔记跨窗格共享正文 `Rope` 与撤销记录 |
| 快速打开与实时全文搜索 | 已实装 | `⌘P / Ctrl+P` 统一融合「全部 / 文件与标题 / 全文内容」三栏切换，回车直达行首；命令面板 `>_` 归位于左侧活动栏（紧随搜索），顶栏右侧仅留批注与大纲 |
| 浮动凹陷卡片美学、平滑滑展与五层分级动效 | 已实装 | 对称 `8pt` 凹陷壳层与统一 `10pt` 圆角浮动纸面卡片（正文舞台、右栏大纲/批注、可拖拽底部工作台与多行 Tab Deck）；左侧栏、右侧栏与底部工作台基于临界阻尼弹簧与阅读列宽变严格同相位滑展（OS 窗口缩放即时响应无拖尾）；按钮/控件保留 OKLab 弹性微交互；弹层/对话框统一 `10pt` 圆角与克制入场过渡；设置与语法工坊全舞台切换零闪动硬切；正文编辑零延迟（由 5 场景 120Hz `scripts/pica-motion-check.py` 守护） |
| 多窗口与独立工作区 | 部分实装 | 同规范根共享同一份 `WorkspaceSession` 与文档实例，互不包含的不同目录各自独立；非 Unix 平台单实例路由与多窗口完整布局持久化待补齐 |

---

## 2. 编辑、排版与富内容

| 能力 | 状态 | 说明 |
| --- | --- | --- |
| `源码` / `实时预览` / `只读` 三模态编辑与折叠 | 已实装 | 单一增量无损 Green/Red CST（CommonMark 652/652 全通过），单窗格视图切换器与书签归位于底部状态栏左侧向上弹出；支持 GFM、YAML/TOML Frontmatter、CJK 友好强调、`==高亮==`、Callout、上下标、脚注与术语释义；**实时预览与只读阅读共用统一空行与段距公式，切换模式垂直排版 1:1 零跳变**；只读模式保留完整标题 / `:::fold` / `:::proof` / Callout 折叠；Syntax Studio 显性展示内置 `:::fold` / `:::proof` 规则并支持覆写与一键恢复默认 |
| 等高连续选区、源码复制与底部悬浮选区栏 | 已实装 | 跨中英文/粗体/代码/公式选区合并为严格等高连续高亮；默认复制（`⌘C / Ctrl+C` 与选区栏最左主按钮）输出纯净精确的原始 Markdown 源码；选区栏在当前 Markdown 栏底部居中浮现，拖选及 IME 组词时自动隐藏，窄栏自动将低频动作收进 `•••`；图片支持 `ImagePropsPopover` 宽幅调整；工作区只读模式保留批注与搜索，单文件只读模式隐藏工具栏 |
| 智能成对输入、选区包裹与 2D 表格连续流 | 已实装 | 选中文本按 `*`/`~`/`=`/`$`/`` ` `` 及中英文成对括号引号自动包裹；IME 组合态冻结防误触；2D GFM 表格支持原位单元格编辑、行列增删/对齐菜单、单元格内公式与脚注，末格 `Tab`/`Enter` 自动续行 |
| RaTeX 数学公式与原生 GPU 矢量 Mermaid | 已实装 | 支持行内 `$...$` 与行间 `$$...$$`、`\[...\]` 数学公式，独立行间公式自动右对齐编号 `(1)/(2)` 并兼容 `\tag{...}`，编辑期就地智能贴靠实时预览不遮源码；Mermaid 原生 GPU 矢量绘制并支持缩放平移（后台线程异步化跟踪于 [#419](https://github.com/isitlive/pica/issues/419)） |
| 围栏代码语法高亮与无损文档格式化 | 已实装 | 纯 Rust `rune-highlights` 后台语法高亮（80+ 语言，支持 `--no-default-features` 降级）与一键复制；`Shift+Alt+F` 与 `pica format` 基于同一 CST 无损格式化，支持 Level 1 严格等价（CJK/Emoji/公式表宽对齐、块间空行与可选中英混排留白）与 Level 2 安全修复（表格补齐、列表重排、嵌套围栏升阶），单块 `--block-ref` 局部增量校验，单事务可撤销 |
| 22 条并行缓存诊断与三标签可拖拽底部工作台 | 已实装 | 全库多核分片并行扫描 + `(mtime, size)` 跨次缓存 + 本地资源反向依赖表（删图/改图自动失效并触发 `VMD203`）；编辑热路径快慢分层；内置 22 条诊断规则（含 `VMD007` 嵌套围栏、`VMD008` 折叠配对、`VMD009` 行内公式规范、`VMD105` 标题跳级/重锚、`VMD106` 绝对路径泄露）；与 `Agent 审阅`、`活动通知` 统一收敛于可拖拽调高/展开的 3 标签底部工作台，无问题时底栏零噪声 |
| 统一排版引擎与全舞台语法工坊（Syntax Studio） | 已实装 | `DocumentStyleSheet` + `ResolvedPageRail` + `ResolvedLineRules` 统一计算行高余量、边白零抖动源行号槽（`关闭 / 静谧跟随 / 极淡常驻`，窄屏自动退让、点击复制 `file:line`）与标题级别徽章；支持 `.pica-syntax.toml`、受控 `override_core` 与全舞台 Syntax Studio 可视化调参（`全局 / 工作区 / 打开配置文件`） |
| 长文档虚拟化与精准跳转 | 已实装 | 超过 64 个块自动切换 `El::virtual_rows` 视口排版，超过 2,048 个块抽样估计屏外行高；单块超过 64 KiB 启用 8 KiB 预览窗口；支持直跳文首、末尾空行与查找命中 |
| 大纲定位、批注与搜索并读 | 已实装 | 右栏仅保留 `大纲`（无蓝色左竖条的克制高亮，支持跨章节自动跟随）与 `批注`（`⇧⌘M / Ctrl+Shift+M`，按创建时间倒序，点击引文回跳原文，正文改动后结合前后文重定位，侧车保存于 `.pica-comments/`）；搜索结果支持直接并读对照 |
| 右上角零位移悬浮查找与替换 | 已实装 | `⌘F / Ctrl+F` 与 `⌥⌘F / Ctrl+H` 浮于文档右上角，正文垂直零跳变；自动带入短选区，长文档与正则检索走后台不卡输入，切换或改写自动丢弃过期结果 |
| 脚注与独立词库小仓库（`.pica-glossary/`） | 已实装 | 支持 `[^id]`、`*[术语]: 释义` 与 `[[term:术语\|显示文本]]`，支持工作区 `.pica-glossary/` + 可选全局词库、Aho-Corasick 毫秒级匹配、悬浮卡一键收录/标为已掌握、`pica glossary` CLI 及 Markdown/HTML/PDF 三种导出模式（`plain` / `footnotes` / `appendix`） |
| 统一本地历史、已发布版本与外部冲突保护 | 已实装 | 打开与保存时去重保留本机快照，与已发布 Artifact 统一收口于历史视图（`全部 \| 本地快照 \| 已发布版本`）；支持 `快照 / 修订 / 当前稿 / 分栏` 与**按住看原文**，按段、整组或整篇还原均走事务支持 `Mod+Z` 撤销；外部磁盘变更绝不静默覆盖 |
| 输入法与大写锁定指示器（#582、#681） | 部分实装 | 基于 Rune 原生输入源与转换模式：无黑边光标上方 `中` / `A` 切换时短暂缩放、输入即收；状态栏默认显示极简短标（`EN` / `中` / `日` / `한` / `EN ⇧` / `EN ⇪`，悬停显示完整名称），并可在「设置 → 编辑器」自由配置语言/修饰键/输入法引擎映射；紧贴右侧信息组最左端（`spacer()` 旁），按住 `Shift` 或切换状态时仅向左伸展，**对字数、光标、Agent 与铃铛零横向位移**。Linux X11 下 IBus 取消候选的偶发残留跟踪于 [#690](https://github.com/isitlive/pica/issues/690) |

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
| 即时落盘全舞台设置（3 组 9 节，`SETTINGS_VERSION = 18`） | 已实装 | `⌘, / Ctrl+,` 全舞台覆盖打开（`⌘W / Esc` 仅关闭设置页不关后台标签），所有改动即时原子落盘，无底部保存/放弃栏；外观已合入「通用」，包含写作（通用、排版、编辑器、快捷键）、工作区（文件与存储、备份）、应用（AI 提示词、插件、关于）共 9 节 |
| 状态栏紧凑统计浮层与文件存储维护 | 已实装 | 状态栏点击字数/阅读时间弹出紧凑统计浮层（当前文档字数/行段、近 7 天活跃、工作区概览），并通过「管理存储…」一键进入「设置 → 文件与存储」查看目录行数分布环形图、执行 `.pica-assets` GC、散落媒体收纳与空目录清理；所有统计仅存本机 |
| 静谧状态栏与统一三标签底部工作台 | 已实装 | 屏幕中上方单槽胶囊承接瞬时完成提示，右下角仅保留可操作的警告/错误 Toast；状态栏空闲时彻底安静（不常驻「已完成 N」或「Agent 可写」文字噪音，仅在运行、告警、只读锁定或待审时亮起徽标）；状态栏多个弹层支持单击直切；底栏点击问题/Agent/铃铛均可呼出可拖拽调高、可展开的统一三标签底部工作台（`工作区问题 \| Agent 审阅 \| 活动通知`） |
| 边框高亮逐块 Agent 审阅与底部悬浮审阅胶囊 | 已实装 | 正文每处 Agent 修改或新增块均按顶层 Markdown 块（段落/表格/标题/代码块/公式块）独立拆分并圈以醒目圆角主题边框；默认呈现干净 **`终稿`**，提供 **`按住看原文`** 与 **`终稿 \| 修订`** 切换；底部悬浮审阅胶囊提供醒目带框 **`↑ / ↓`** 跳转、逐项 **`放弃此项 / 采纳此项`**、`Alt+↑/↓/↵/⌫` 键盘流与 **`全部放弃 / 全部采纳`**；底栏 `Agent 审阅` 标签页常驻「可写 · 审阅 / 🔒 只读锁定」切换与全宽逐块 Diff 列表，支持多 Agent 三方 CoW 自动合并 |
| 4 个官方内置插件与本地第三方插件安装 | 已实装 | 12 项核心写作/阅读能力已内建常开；「设置 → 插件」保留 **4 个官方内置插件**（附绿色官方认证勾标，`backup_sync` 默认开启；`github`、`site_publishing`、`feishu` 默认关闭；原 `github_manager` 已并入 `github`，`ai_prompts` 已移除），并支持桌面与 `pica plugins install/uninstall` 安装本地 `plugin.toml` 第三方插件 |
| 将选区交给 Agent | 已实装 | 选中文字后点底部工具栏的 AI，可预览选区、补充指令并复制（窄栏先点 `•••`）；复制前校验文档版本与选区；需要实时上下文的 Agent 可直接使用 [Pica Skill](../skills/pica/SKILL.md) |
| `pica` CLI 控制面（34 条命令）与校验门禁 | 已实装 | 覆盖 `skill / op / update / status / daemon / watch / open / ui / style / prompt / glossary / artifact / plugins / doc / comment / proposal / call / check / format / verify / export / export-site / publish-site / search / backup / media / clean`；支持 `block_ref`（`#3~k7f2`）稳定锚点、无焦点 `pica open`、`pica verify` 门禁、`pica doc apply --format-touched --verify` 写时守卫与 Visual Co-Pilot（`pica ui targets / spotlight / act`）；配套版本强绑定 [`skills/pica/SKILL.md`](../skills/pica/SKILL.md) |
| 独立 `pica daemon` 与 Windows IPC（#420） | 部分实装 | `pica daemon`（含 HTTP v1 / SSE）、`pica watch` 与统一 `--dry-run` / `--json` 已实装；Windows 原生命名管道 IPC 传输待补齐 |
| 第三方纯 Rust 沙箱插件生态 | 已实装 | 单一真相源 `plugin-contract.json` + Codegen 防漂移；基于纯 Rust `rune-psychoscript` 休眠态沙箱运行时（`plugin.toml`、冷启动 0 VM / `64 KiB` 休眠队列 / 空闲自动回收）、3 原语事务桥（`__pica`/`__print`/`__guide`，单步 `Mod+Z` 原子撤销 + 异常全量回滚）、`@rune/ui` 零 VDOM 原生面板与热重载、`DecisionCard` + `450 ms` `SettleGuard` 高危权限三态审批与 SHA-256 哈希绑定、`{{secret:name}}` 零明文密钥代理、3-Strike 熔断与 `pica plugins doctor`，含 2 个外部示例插件（`examples/plugins/`），详见 [#422](https://github.com/isitlive/pica/issues/422)、[#502](https://github.com/isitlive/pica/issues/502) |
| Markdown Artifact 发布（#425） | 已实装 | 支持 `pica artifact publish`（内置 `note` / `daily-brief` / `tech-research` / `paper-reading` / `meeting-notes` 布局校验、dry-run、修订历史并入统一本地历史 Diff） |
| 渲染保障验证与 `.pica-lint.toml` 美学/自定义规则 | 已实装 | `pica verify`（含 `--stdin`）对齐桌面 RaTeX 排版与 Mermaid 布局/SVG 渲染校验；支持 `VML004` 强调密度与区分度检测（可配各语法信息量权重并提升为阻塞错误）与 `VML005` 自定义正则规则及一键 QuickFix |

---

## 6. 平台、性能与五层自动化质量门禁

| 能力 | 状态 | 说明 |
| --- | --- | --- |
| [桌面发布与版本更新](desktop-release.zh-CN.md) | 已实装 | Apple 芯片（`arm64`）macOS DMG（Homebrew Cask + 零依赖一键脚本；Intel Mac 最终支持 `v1.3.0`）、Windows MSI / ZIP、Linux DEB / tar.gz；GitHub Releases 稳定版检查、SHA-256 校验与确认后由用户安装 |
| 12 场景自动化 GPU 视觉与性能门禁（`pica-visual-check.py`） | 已实装 | 每次迭代自动检验深浅色极性、macOS 交通灯零重叠、零空闲重绘、零无键兄弟位移与长文档布局节点上限，覆盖分屏、统计浮层、批注、语法工坊与 400 行表格查找 |
| 5 场景 120Hz 动效与过渡健康门禁（`pica-motion-check.py`） | 已实装 | 基于 Rune 官方 `RUNE_MOTION_GATE` 与 `--trace`/`--strip`，在 120Hz 下自动验证侧栏/抽屉同步滑展、全舞台零闪动硬切、弹层/悬浮条过渡、真实 `rune_kit::Dialog` 弹窗与控件悬停弹簧、以及静止态 `the window draws none` |
| 性能与内存专项（CST ≤ 4 B/char、真机内存治理） | 部分实装 | #592 已根治 ~1.5 GiB `pica-sync` 快照常驻内存膨胀（10,000 文件 × 15 快照下启动快照堆占用 `0 B`，隔离桌面冷启动 Footprint `24.7 MiB`），接入 Rune `ImageCache` GPU 预算；CST ≤ 4 B/char 与上游字体占用基线继续跟踪于 [#419](https://github.com/isitlive/pica/issues/419) |
| Rune 深度特性接入与维护工具链 | 已实装 | 已接入 `region_with`、`prewarm_gpu`/`on_ready`、PDF `positioned_text`、纯 Rust `rune-highlights`（80+ 语言）、`sticky_top`、`capture_subtree`、`rune::print` 与按需 `--features tooling` 无头截图/动效门禁工具（详见 [系统架构](architecture.zh-CN.md) 与 [维护与 UI 自查指南](maintenance-and-ui-check.zh-CN.md)） |
| Linux 下 IBus 拼音取消候选（#689） | 部分实装 | X11 的 IBus 桥接偶尔不通知取消组词。点击正文或切换窗口时，编辑器会丢弃残留的预编辑文字，只保存已确认的内容。若按 Esc 后仍有带下划线的候选，先点一下正文再保存（[#690](https://github.com/isitlive/pica/issues/690)）。 |
