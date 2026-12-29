# Pica 系统架构与核心契约

> 核对基线：`main`（`v1.5.0`，2026-12-29，**19 个严格单向分层 Crate**，**4 个官方内置插件**）。
> 本文是 Pica 端到端分层结构、模块所有权、核心不变量、五层分级动效模型与安全边界的唯一规范文档。

---

## 1. 19-Crate 单向分层与职责

```text
用户键盘 / 鼠标 / IME / 触控板                AI Agent / 终端脚本（pica CLI + Skill）
            │                                                │
            ▼                                                ▼
  pica-editor 纯命令层                           pica-cli → pica-ipc（Unix IPC / 无头回退）
    → 原子 Transaction(User)                       → pica-mcp 语义内核 → Transaction(Agent)
            │                                                │
            └───────────────────────┬────────────────────────┘
                                    ▼
      pica-workspace（WorkspaceSession & 单实例 DocumentRegistry）
        ├─ 文件夹工作区 / .gitignore 文件树 / 内存优先全文与结构化检索 / 双链索引
        ├─ 隐藏媒体库 .pica-assets/{images,audio,video}/ + ledger.json（SHA-256 溯源）
        └─ DocumentSession（跨分屏、跨窗口共享唯一文档状态）
             ├─ Rope + BufferMetadata（UTF-8 / UTF-16 / 行号 / Anchor / CRLF / BOM）
             ├─ UndoHistory（O(1) CoW 快照 + saved_revision 精确脏态）
             ├─ Incremental Green/Red CST + ReferenceIndex + GlossaryIndex
             └─ 分层诊断 + QuickFix（全部锚定 BufferOffset）
                                    │
        ┌───────────────────────────┼───────────────────────────┐
        ▼                           ▼                           ▼
pica-workbench               pica-export / pica-publish     pica-sync / pica-lark
  (零 UI 依赖应用核心)          - CST → Pandoc JSON AST        - 内容寻址去重备份/同步
  - 标签/分屏/历史/审阅           → 随包 Pandoc / Typst          (Local / S3 / WebDAV)
  - 4 个官方插件门控            - 免 Pandoc 便携 Markdown      - 飞书 .md / Docx 三方合并
  - 任务注册表与 TaskActor      - 静态站构建与内部 Git 发布
  - ActionRegistry & i18n
        │
        ▼
pica-ui + apps/pica-desktop（唯一 Rune GPU 桌面宿主）
```

| 分层 | Crate | 职责与核心约束 |
| --- | --- | --- |
| **文本与语法内核** | `pica-buffer` | 不可变 CoW `Rope`（`SumTree`）、UTF-8/UTF-16/行号摘要、`Transaction`、Undo/Redo、强类型 `BufferOffset` / `Anchor` |
| | `pica-markdown` | 唯一无损增量 Green/Red CST（CommonMark 652/652 + GFM + Pica 扩展）、`DialectFlags`、`ReferenceIndex`、`GlossaryIndex`、22 条诊断规则与 QuickFix；纯内存无 IO |
| | `pica-editor` | `DocumentSession`、`PaneState`、三模态投影（`RawSource` / `LiveWysiwyg` / `Reading`）、`ViewportProjection`、编辑命令、查找替换、无损格式化（Level 1/2） |
| **工作区与存储** | `pica-workspace` | 单实例 `DocumentRegistry`、文件监听、`.gitignore`/`.picaignore` 文件树、内存优先搜索、`.pica-assets` 统一媒体库与并行收纳、空目录清理、原子落盘 |
| | `pica-sync` | 内容寻址去重备份与三向同步（本地目录、S3/R2/OSS/MinIO、WebDAV、可选 ChaCha20-Poly1305 加密、按需延迟加载快照与孤立块 GC） |
| **导出、发布与同步** | `pica-export` | CST → Pandoc JSON AST（随包 Pandoc / Typst）、纯 Rust 免 Pandoc 便携 Markdown 导出、批量导出引擎与静态站点构建 |
| | `pica-publish` | 统一发布适配层（`preview` → `plan` → `publish`、`SiteRequest`、`.pica-publish/state.json`） |
| | `pica-git` | 站点发布内部 Git 引擎（参数数组、环境白名单、`core.hooksPath=/dev/null`、超时与单写者，不暴露用户 Git 面板） |
| | `pica-github` | GitHub 设备码登录、钥匙串令牌、域名白名单 REST 客户端、`PICA_GIT_ASKPASS` 与稳定版本检查下载 |
| | `pica-lark` | 飞书原生 `.md` 与在线 Docx 文档三方合并同步 |
| **基础叶子 Crate** | `pica-settings` | 版本化设置（`SETTINGS_VERSION = 18`）、即时原子持久化、4 个官方插件声明、本地外部插件安装、自定义语法样式 `[styles.*]` 与 `ProfileGuard` |
| | `pica-ipc` | 本机当前用户 Unix Socket 单实例与 CLI 控制面协议（v2，长度前缀 JSON） |
| | `pica-pdf` | 纯 Rust `hayro` 只读 PDF 解析、页面几何、文本提取与光栅化（永不进入 `Rope`） |
| | `pica-media` | 魔数探测图片/SVG/音视频类型与尺寸、大小上限校验（冲突报 `VMD203`） |
| **控制面与无 UI 核心** | `pica-mcp` | 嵌入式语义文档/工作区操作内核（多模态按原序读取、章节/表格/Frontmatter 原子编辑、`block_ref` 锚点、审阅提案队列、三方 CoW 合并与乐观锁） |
| | `pica-cli` | 统一 `pica` CLI（34 条语义命令、Live-first IPC、离线无头 CST 回退、`pica daemon` / `pica verify` / `pica skill` 等） |
| | `pica-workbench` | 零 UI 依赖工作台状态（标签、本地历史与已发布版本、**4 个官方插件**门控、任务注册表与 `TaskActor`、封闭 `ActionRegistry`、`write_gate`、`locales/ui.yml`） |
| **桌面宿主** | `pica-ui` | 唯一 Rune GPU 桌面界面（启动器、4 表面主壳层、全舞台覆层设置与语法工坊、统一状态栏、直接块渲染、`El::virtual_rows`、异步 Islands、五层分级动效） |
| | `apps/pica-desktop` | 轻量桌面可执行入口（支持按需 `--features tooling` 开启 Rune 无头调试工具与 120Hz 动效门禁） |

---

## 2. 核心不变量与官方插件边界

| 编号 | 不变量 | 含义 |
| --- | --- | --- |
| C-1 | 单一文本真相 | 文档内容唯一存于 `Rope`。同文件跨分屏与多窗口共享一个 `DocumentSession`，任何修改都是原子 `Transaction`。 |
| C-2 | 逐字节无损保存 | 落盘字节等于 `Rope` 字节，原样保留 CRLF/LF、BOM、未触碰空白与定界符。 |
| C-3 | 单一语法前端 | 全产品共用 `pica-markdown` 无损增量 CST，严禁第二套 Markdown 解析器或正则预处理。 |
| C-4 | 增量与全量等价 | 增量重解析得到的 Green 树、`ReferenceIndex`、`DiagnosticSet` 与全量重解析逐值一致。 |
| C-5 | 强类型坐标不越层 | 核心与渲染统一使用 `BufferOffset` 配合按视口懒加载的 `ViewportProjection`；UTF-16 仅出现在系统 IME 边界。 |
| C-6 | 全操作可撤销 | 所有用户编辑、格式化、本地历史与已发布版本恢复、已打开笔记的媒体链接改写均走 `Transaction` 支持 `Mod+Z`。 |
| C-7 | IME 安全 | 围栏/公式自动配对与成对符号输入在 IME 组合态下完全冻结。 |
| C-8 | 内建核心 vs 插件解耦 | 12 项核心能力（格式化、高亮、`rune-highlights`、Mermaid、数学公式、表格、诊断、PDF、媒体预览、笔记媒体、工作区工具、单篇导出、行内审阅）已内建常开；**4 个官方插件**（`backup_sync` 默认开启；`github`、`site_publishing`、`feishu` 默认关闭）停用后不得影响正文编辑、撤销与保存。外部脚本扩展统一采用纯 Rust `rune-psychoscript` 休眠态沙箱（`plugin.toml`，支持桌面与 CLI 本地目录安装/卸载）。 |
| C-9 | 零主线程自旋 | 后台任务与异步富媒体解码仅在完成时唤醒 UI；严禁在 `poll()` 内同步调用 Rune `Waker`，静止态保持零空闲重绘（`the window draws none`）。 |
| C-10 | 严格依赖与安全边界 | 仅 `{pica-desktop, pica-ui}` 链接 Rune（零 GPUI、零 MPL-2.0）；全部 19 个 Workspace Crate 强制 `unsafe_code = "forbid"`；保持 `pica-ui --no-default-features` 绿灯。 |

---

## 3. 桌面宿主壳层、媒体库与安全契约

- **启动模式与窗口策略**：紧凑键盘启动器（`560×500`）→ 随手记（`Quick Note`，独立 `900×640` 窗口 + 轻量收件箱，三阶段 `Plan → Commit → Source Cleanup` 移入工作区） / 单文件模式（原路径读写，不创建 `.pica-*`） / 完整工作区模式（独立持久化几何，互不覆盖）。
- **四表面主舞台与全舞台覆层**：
  - 主舞台 `ActiveSurface` 严格收敛为 4 种内容表面：`Document`、`FolderBrowser`（画廊/列表）、`Pdf`、`Resource`。
  - 左侧栏 `SidebarTab` 仅保留 `Files` 与 `Search`（与随手记收件箱栏统一为 `10pt` 圆角浮动 `paper` 卡片）；右侧栏 `RightInspectorTab` 仅保留 `Outline`（纯柔和高亮，无左侧蓝色竖条）、`Bookmarks` 与动态 `PluginPanel`。
  - `Settings`（即时落盘、3 组 9 节、无底部保存/放弃栏，「关于」页内置运行错误记录）与 `Syntax Studio` 作为全舞台覆层挂载，`⌘W / Esc` 仅关闭覆层而不误关后台标签。
  - `Problems` 与 `Agent 审阅` 收敛为舞台列底部可平滑滑展的 2 标签底部工作台；`Local History` 融合已发布版本（`全部 | 本地快照 | 已发布版本`），共享 `快照 | 修订 | 当前稿` 渲染态 Markdown Diff（含 Callout 合并与内嵌表格渲染）与「按住看原文」。
- **统一圆角浮动卡片壳层、悬浮标签列表与二标签底部工作台**：
  - 壳层采用对称 `8pt` 凹陷底色与统一 `10pt` 圆角纸面卡片（左栏文件/搜索/随手记、正文舞台、右栏大纲/书签、可拖拽底部工作台、设置内容卡），三卡内部顶栏齐平为 `38pt`；活动栏顶部收束为极简 4 图标（`文件`、`搜索`、`随手记`、`专注模式`，零硬竖线分隔，已移除低频命令面板），多标签溢出在标题栏按钮正下方悬浮弹出紧凑竖排标签列表（零布局推挤）。
  - **轻快对称底部状态栏**：左侧为保存圆点 + 视图模式切换（`实时预览 ▾`）+ 可选飞书状态；右侧为输入法短标（`EN`/`中`/`EN ⇧`，按住 `Shift` 仅向左伸展零邻位位移）、字数/阅读时间统计浮层与轻巧底部面板切换图标（彻底移除 `99+` 压迫红字、行列号与活动通知铃铛）；所有瞬时提示收敛至标题栏正下方的**上方居中 Toast 栈**（最新置顶、同类去重、上限 3 条保护警告/错误、悬停全栈暂停、强制有限消退）。
  - **统一可拖拽二标签底部工作台（`BottomWorkbenchDock`）**：收敛 `问题 | Agent 审阅` 于一体，支持 120fps 顶部手柄拖拽调高、双击复原与一键展开/还原；文档内按需悬浮条统一遵循 `10pt` 圆角与零位移规范，包括右上角查找/替换卡片（`⌘F` / `⌥⌘F`）、底部居中选区工具栏（首钮一键复制纯净 Markdown 源码，等高连续选区高亮）与底部居中 Agent 审阅胶囊（默认 `终稿`、按顶层块精准拆分与圆角边框高亮、醒目 `↑/↓`、逐项 `放弃此项 / 采纳此项`、带眼睛图标的 `按住看原文` 按钮与 `终稿 | 修订`）。
- **直接渲染与异步 Islands**：正文直接从 `DocumentSession` + CST run 构建（严禁用 `rune::TextEdit` 镜像正文）；超过 64 个顶层块自动切换 `El::virtual_rows`；公式（RaTeX）、高亮（纯 Rust `rune-highlights`，80+ 语言）、Mermaid、表格、媒体与 PDF 均复用统一 `DocumentStyleSheet` 与主题。
- **媒体库、历史与备份**：图片/音频/视频统一收纳于隐藏 `.pica-assets/{images,audio,video}/` 并由 `ledger.json` 按 SHA-256 溯源；本地历史快照隔离存放在用户数据目录；`pica-sync` 提供本地/S3/WebDAV 去重备份。
- **导出运行时安全**：非 Markdown 导出只调用随包固定的 Pandoc 3.14 / Typst 0.15.1 / Noto Sans SC（见 [随包导出运行时](export-runtime.zh-CN.md)），参数数组 + 清空环境 + 死代理（`127.0.0.1:9`）运行，绝不联网或扫描用户 `PATH`。
- **Rune 固定策略**：整组 Rune Crate 锁定于单一 rev（当前 `f2825b95`，`default-features = false`，零 `[patch.crates-io]`，零 MPL-2.0）；`rune-kit` 指向 `rune-kit-core`（禁用 `markdown` 与 `studio`）；无头 `--snap`/`--script`/`--tree` 与 `RUNE_MOTION_GATE` 通过按需特性 `--features tooling` 开启（仅额外引入一方 `rune-preview`，零发版体积开销）。

---

## 4. 五层分级动效模型（v1.4.2）

Pica 严格禁止一刀切关闭全局动画（如根容器 `.motion(Spring::NONE)` 或 `ctx.set_default_transition(Transition::none())`），也禁止全屏覆层做跨页面交叉淡入淡出。整个桌面壳层按五个层级分工：

| 层级 | 范围 | 动效策略与 Rune 原语 |
| --- | --- | --- |
| **L1 微交互** | 按钮、标签、列表项、开关、导航项悬停/激活/选中 | 保留 Rune OKLab 色彩与控件弹簧；需要冻结单容器尺寸但不破坏子控件悬停时，使用**非继承**的 `.frame_motion(Anim::INSTANT)` 而非继承式 `.motion(Spring::NONE)` |
| **L2 浮层与悬浮条** | `rune_kit::Dialog`、状态栏弹层、查找条、选区栏、审阅胶囊、Toast | 保留 `rune_kit::Dialog` 默认居中入场过渡；锚定弹层用 `anchored_popover_transition`，文档悬浮条用 `floating_bar_transition`；透明点击遮罩用 `Transition::none()` + `MotionIntent::CUT` 防整屏闪动 |
| **L3 侧栏与抽屉滑展** | 左侧栏 `navigation-column-slot`、右侧栏 `outline-inspector-slot`、底部 `problems-drawer-slot` | 统一绑定 `theme.kit().motion.disclosure` 临界阻尼弹簧 + `.clip_soft(0.0)`，与文档阅读列宽变严格同相位滑展；OS 窗口拖拽缩放时调用 `tx.instant()` 消除拖尾 |
| **L4 全舞台与标签切页** | 设置全舞台独立卡片、语法工坊、设置分节、主标签切换、启动台切工作区 | 设置页以独立不透明舞台卡实现轻缩放/位移克制弹簧开合（零底层穿透重影），内部设置分节、语法工坊与主标签切换保持 `Transition::none()` + `mount_whole()` + `MotionIntent::CUT` 零闪动硬切 |
| **L5 零延迟正文画布** | 文档正文块、虚拟行、光标、输入法上浮标识 | 正文容器 `.motion(Spring::NONE).instant_changes()`，严守 `T0–T4` 瞬态帧不变量；仅允许光标上方 `中`/`A` 切换时做轻克制脉冲缩放 |

该五层模型由官方 120Hz `RUNE_MOTION_GATE` 自动化门禁（`scripts/pica-motion-check.py`，5 个真实交互场景）持续守护。

---

## 5. 改动入口速查表（Where to Change What）

| 要改什么 | 正确入口 | 禁止误改位置 |
| --- | --- | --- |
| Markdown 语法、方言开关、22 条诊断码 | `crates/pica-markdown/src/` | 严禁在 `pica-ui` 或 `pica-export` 写正则预处理 |
| 编辑命令、自动配对、2D 表格、无损格式化 | `crates/pica-editor/src/{commands,format,table}.rs` | 不在 UI 事件处理器里直接拼字符串改文本 |
| 媒体收纳、孤立/空目录清理、搜索/重命名 | `crates/pica-workspace/src/` | 不在 UI 线程同步遍历大目录 |
| 备份与同步逻辑 | `crates/pica-sync/src/` + `crates/pica-ui/src/sync_panel.rs` | 不恢复面向用户的 Git 侧边栏 |
| 界面文案与诊断提示 | `crates/pica-workbench/locales/ui.yml`（中英同步） | 禁止硬编码中文，须过 `i18n_keys` 双向校验 |
| 官方插件开关、动作元数据、任务来源 | `crates/pica-settings/src/official_plugins.rs` + `crates/pica-workbench/src/{plugins,actions,tasks}.rs` | 不绕过 `ActionRegistry` 零散写死菜单与热键 |
| 排版防重叠、字号间距、样式工坊 | `crates/pica-ui/src/{layout_engine,style_customizer}.rs` | 不在组件内硬编码与 `DocumentStyleSheet` 脱节的尺寸 |
| 五层动效、弹层过渡、侧栏滑展、对话框 | `crates/pica-ui/src/ui_kit_dialogs.rs`、`crates/pica-ui/src/window/chrome.rs`、`crates/pica-ui/src/status_bar.rs` | 禁止在根视图加 `.motion(Spring::NONE)` 或全局覆盖 `default_transition(Transition::none())` |
| 启动器、窗口策略、多窗口路由 | `crates/pica-ui/src/window/`、`persistence.rs` | 禁止多窗口事件静默回退 `MAIN_WINDOW_KEY` |
| CLI 子命令与 Agent Skill | `crates/pica-cli/src/` + `skills/pica/SKILL.md` | 改完 CLI 必须同步更新 `skills/pica/SKILL.md` |
| 维护、UI 自查、无头截图与 120Hz 动效门禁 | [维护与 UI 自查指南](maintenance-and-ui-check.zh-CN.md) | 不再往 `layout_audit` 堆几何启发式或状态图猴子测试 |
