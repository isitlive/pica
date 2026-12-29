# 用户意图与第一性原理决策规范

本文档从**双向第一性原理**与**奥卡姆剃刀原则**出发，规范 Pica 的产品交互设计与底层能力演进：自上而下将用户真实意图画成一棵**业务逻辑思维导图**，逐个叶子节点打磨「触发 → 执行 → 反馈 → 退回」闭环；自下而上拷问多个叶子共享的底层引擎是否最简单、最直接、唯一真值。

代码真值以 `crates/pica-ui/`、`crates/pica-workbench/` 及各核心 Crate 为准（当前基线对应 **Wave 0–11 完成后的 `v1.4.2` 状态**）。以后每增加功能、调整布局、改动动效或删减按钮，先对着本文档第 3–4 节的导图与体检表查节点归属。

## 1. 双向第一性原理决策框架

做任何产品设计、架构调整或功能增删之前，必须同时通过**自上而下**与**自下而上**两个方向的审查。

### 1.1 自上而下（Top-Down）：用户意图 × 认知与注意力物理瓶颈

从人的真实使用出发，而不是从系统已有的模块结构出发，按四步审视：

1. **锚定真实意图**：用户在这一刻到底想达成什么目标（启动进入、找笔记、阅读写作、调度命令、掌控状态、定制输出）？绝不把内部概念（如“工作区元表面”“插件宿主”“构建状态机”）直接暴露成用户必须理解的心智模型。
2. **尊重人的物理与认知瓶颈**：
   - **工作记忆有限（4±1 组块）**：同一导航栏、侧栏、菜单分组或设置页不堆砌互相竞争的平行选项；超过认知容量的列表必须归并或分级。
   - **注意力与心流连续性**：写作过程中杜绝非预期的焦点偷窃、页面跳变（layout shift）、静默态常驻红点、1 帧旋转器闪烁或全屏交叉淡入闪动。
   - **空间记忆稳定性与物理连续感**：核心地标（侧栏开关、视图切换、命令面板、状态栏输入法/字数/Agent/铃铛）位置与语义保持稳定，不随窗口宽度或输入法文本长度横向抖动；侧栏与抽屉展开遵循临界阻尼平滑滑展而非瞬间硬跳。
   - **决策零摩擦**：同一用户意图只保留一条最清晰的主路径，避免让用户在 2–5 个相似入口/弹窗之间猜测“该点哪一个”。
3. **按四拍压短完整路径**：每项高频意图必须显式设计「**触发 → 执行 → 反馈 → 退回**」完整闭环，尽量减少跳转层数、弹窗嵌套与上下文切换。
4. **默认克制，渐进暴露**：默认画布只为最高频的「读 / 写 / 找」留白；选中文本、表格/代码块与审阅胶囊按需浮现；低频工具（站点发布、语法工坊、存储维护、外部同步、诊断排查）退居二线，按需召唤。

### 1.2 自下而上（Bottom-Up）：底层能力实现的四连拷问

确定用户路径后，从底层工程与机制出发连续追问四个问题：

1. **为什么用这种方式提供该能力？** 是否在重复造轮子（手写标准库或工作区 `Cargo.lock` 已有成熟依赖就能解决的算法/协议/解析器，或手写第二套扫描、缓存、异步通道）？
2. **它解决的是真实问题，还是纸面抽象？** 是否存在零生产调用的“预留扩展层”、只服务 1 个具体实现的重型动态注册表/Schema 框架，或抓不到真实 bug 的防御性测试/脚本剧场？
3. **能不能删掉多余的中间层，换成更直接的做法？** 优先用**类型系统 + 单一真相源（Single Source of Truth）**把整类 bug（状态漂移、z-order 错位、快捷键失步、重复报错）在编译期消灭，而不是靠更多同步代码与运行时兜底去修补。
4. **这是维护成本最低、运行最有效、验证信噪比最高的方式吗？** 优先共享一份核心引擎（CST、索引、异步槽、Diff 渲染、Toast 管线、五层动效策略），用最少代码换取最高性能、最低心智负担与最快反馈闭环。

### 1.3 双向交汇准入门禁（改动前 4 问）

新增功能或修复复杂问题时，必须满足：

- **意图唯一**：是否收敛进现有主路径，未制造互相竞争的第二套入口、弹窗或报错通道？
- **认知与动效零税**：是否不抢正文焦点、不引入非预期布局跳变、不破坏五层分级动效边界、不增加默认写作态噪声？
- **底层单一真相**：是否复用 `pica-markdown` CST、`WorkspaceCatalog`、`async_slot`、`ToastHost`、`CommandId` 与单一弹层表，未复制平行缓存、平行枚举或手写重复工具？
- **删大于增优先**：如果复杂问题源自过度设计，先删减、合并或消除中间层，再决定是否需要新增代码。

### 1.4 思维导图五步手术法

把整个产品画成「**用户 → 一级意图域 → 叶子操作 → 底层共享引擎**」的业务逻辑树后，优化动作就收敛为五种确定性手术：

1. **合并重复分叉**：两个叶子节点解决同一意图（如旧版右栏 `Actions`、通知铃铛与任务中心、本地历史与已发布 Artifact、`github_manager` 与 `github`），合并为一条主路径。
2. **剪除悬空节点**：代码或开关存在，但没挂在任何真实用户路径上（如已删除的 Layer 0 `pica-pack.toml` 引擎、已退役的孤儿 `SidebarTab::Publish`），直接删掉。
3. **归位错挂节点**：节点挂错了心智父分支（如旧版媒体库/空目录清理藏在只读统计页下，现已归位至「设置 → 文件与存储」，统计降噪为状态栏紧凑浮层），移回用户直觉所在分支。
4. **压短四拍闭环**：检查每个叶子的 `触发 → 执行 → 反馈 → 退回`，消除多余点击、垂直跳变（`⌘F` 右上悬浮、审阅胶囊底部居中）、保存确认废步（设置即时落盘）与退回丢焦。
5. **收束共享底座**：凡多个叶子都在做同类底层操作（扫描笔记标题、构建站点、哈希缓存、异步 worker、二次确认框、错误提示、Diff 渲染），在树底端收敛到同一引擎。

## 2. 三项交互铁律

1. **一意图一主入口**：禁止同一用户意图在主界面并存两套互相竞争的入口。新需求优先收敛进现有主路径，而不是新增弹窗、侧栏 Tab 或按钮。
2. **正文第一公民与焦点必回**：开关工具侧栏不抢走正文编辑焦点；关闭任意临时弹窗、浮层、命令面板或全舞台覆层后，焦点必须严格回到原正文或触发控件。
3. **渐进暴露、克制动效与统一反馈**：常态写作保持低噪声界面；上下文工具按需浮现；五层动效物理克制且静止零重绘；所有瞬时确认与报错走统一反馈通道，拒绝多套提示叠加或残留。

## 3. 用户意图业务逻辑思维导图（v1.4.2）

### 3.1 顶层意图路由总图

```mermaid
flowchart LR
    U["用户使用 Pica"]

    U --> D0["0. 启动与会话模式"]
    U --> D1["1. 找东西与精准定位"]
    U --> D2["2. 专注阅读与写作"]
    U --> D3["3. 操作调度与界面控制"]
    U --> D4["4. 状态掌控、排错与 AI 协作"]
    U --> D5["5. 样式定制、存储维护与对外输出"]

    D0 --> B0["底座: SessionPersistence / WindowSessionMode / SingleInstance IPC"]
    D1 --> B1["底座: WorkspaceCatalog / note_meta / async_slot / CST"]
    D2 --> B2["底座: pica-buffer Rope / pica-markdown CST / SaveFlow 原子写入"]
    D3 --> B3["底座: CommandId / KeybindingsHost / OverlayKind 单一弹层表"]
    D4 --> B4["底座: ToastHost / ActivityCenter / AgentCenter / Sidecar & MCP"]
    D5 --> B5["底座: SettingsStore(v18) / pica-export / pica-publish::SiteRequest"]
```

### 3.2 域 0：启动与会话模式

```mermaid
flowchart LR
    D0["0. 启动与会话模式"]
    D0 --> N01["0.1 打开或切换工作区"]
    D0 --> N02["0.2 随手记 (Quick Note)"]
    D0 --> N03["0.3 单文件独立编辑"]
    D0 --> N04["0.4 升级单文件/随手记为工作区"]
    N01 & N02 & N03 & N04 --> S0["SessionPersistence + WindowSessionMode + SingleInstanceHost"]
```

### 3.3 域 1：找东西与精准定位

```mermaid
flowchart LR
    D1["1. 找东西与精准定位"]
    D1 --> N11["1.1 按名/标题/正文秒跳 (QuickOpen)"]
    D1 --> N12["1.2 全文/正则查资料与并读 (侧栏 Search)"]
    D1 --> N13["1.3 目录层级浏览 (Files / 文件夹画廊)"]
    D1 --> N14["1.4 文内查找与替换 (右上零位移 FindBar)"]
    D1 --> N15["1.5 结构定位 (大纲 / 面包屑 / 书签)"]
    D1 --> N16["1.6 历史导航与分栏对照 (前进/后退/4 栏)"]
    N11 & N12 --> E1A["WorkspaceCatalog + 异步 EventChannel"]
    N13 --> E1B["FilesTree + FolderBrowser + note_meta 标题缓存"]
    N14 & N15 --> E1C["pica-editor FindState + CST Outline + Bookmarks"]
    N16 --> E1D["WindowDock 导航历史 + rune_kit::Dock"]
```

### 3.4 域 2：专注阅读与写作

```mermaid
flowchart LR
    D2["2. 专注阅读与写作"]
    D2 --> N21["2.1 连续读写与三态投影 (实时/源码/只读)"]
    D2 --> N22["2.2 富文本块编辑 (表格/公式/Mermaid/代码/图宽)"]
    D2 --> N23["2.3 媒体资源与附件 (粘贴/拖拽/PDF/音视频)"]
    D2 --> N24["2.4 无打扰专注、分层动效与输入法指示"]
    D2 --> N25["2.5 拼写语法检查与词条浮窗"]
    D2 --> N26["2.6 保存、外部冲突与统一历史回溯 (本地/已发布)"]
    N21 & N22 & N25 --> E2A["Rope + pica-markdown CST + 虚拟行渲染"]
    N23 --> E2B["AssetStore + MediaImportHost + PDF/Resource 视图"]
    N24 --> E2C["FocusWriting + 五层动效 + 零位移状态栏 IME"]
    N26 --> E2D["SaveFlow + RecoveryController + LocalHistory + ArtifactHistory"]
```

### 3.5 域 3：操作调度与界面控制

```mermaid
flowchart LR
    D3["3. 操作调度与界面控制"]
    D3 --> N31["3.1 全局命令检索 (CommandPalette)"]
    D3 --> N32["3.2 上下文浮动选区栏与块内操作"]
    D3 --> N33["3.3 顶部五菜单 (File/Edit/View/Go/Window)"]
    D3 --> N34["3.4 快捷键自定义与弹层仲裁"]
    N31 & N32 & N33 --> E3A["CommandId + MenuSpec + SelectionToolbar"]
    N34 --> E3B["KeybindingsHost + OverlayKind 单一 z-order 表"]
```

### 3.6 域 4：状态掌控、排错与 AI 协作

```mermaid
flowchart LR
    D4["4. 状态掌控、排错与 AI 协作"]
    D4 --> N41["4.1 瞬时成功/报错反馈 (Toast)"]
    D4 --> N42["4.2 统一活动与通知中心 (状态栏最右入口)"]
    D4 --> N43["4.3 文档问题诊断与底部平滑抽屉 (Problems)"]
    D4 --> N44["4.4 批注与协作评论 (右栏 Comments)"]
    D4 --> N45["4.5 统一 AgentCenter 与底部悬浮审阅胶囊"]
    N41 & N42 --> E4A["ToastHost + ActivityCenter (150ms 检查防抖)"]
    N43 --> E4B["ProblemsDrawer + QuickFix Popover"]
    N44 & N45 --> E4C["SidecarHost + MCP WriteGate + InlineReview"]
```

### 3.7 域 5：样式定制、存储维护与对外输出

```mermaid
flowchart LR
    D5["5. 样式定制、存储维护与对外输出"]
    D5 --> N51["5.1 即时落盘全舞台设置 (3 组 9 节)"]
    D5 --> N52["5.2 排版与实时样稿 (Typography)"]
    D5 --> N53["5.3 全舞台语法工坊 (SyntaxStudio)"]
    D5 --> N54["5.4 状态栏紧凑统计浮层 × 文件与存储维护"]
    D5 --> N55["5.5 单文档导出与模态发布中心"]
    D5 --> N56["5.6 5 个官方内置插件与纯 Rust 沙箱扩展"]
    N51 & N52 & N53 --> E5A["SettingsStore(v18) + CustomSyntaxRuleSet"]
    N54 --> E5B["WorkspaceStatsHost (Stats Popover / Files & Storage)"]
    N55 --> E5C["ExportDrawer + PublishCenter + SiteRequest"]
    N56 --> E5D["OFFICIAL_PLUGINS (5 个) + rune-psychoscript 沙箱"]
```

## 4. 叶子节点逐项第一性原理体检表（v1.4.2）

以下 31 个叶子节点覆盖 Pica `v1.4.2` 全部真实用户路径。状态图例：**健康**（主路径唯一、闭环清晰、底座共享）、**持续演进**（主链路健康，仍保留后续渐进深化空间）。

### 4.1 域 0：启动与会话模式

| ID | 叶子意图 | 唯一主入口（触发） | 四拍闭环（执行 → 反馈 → 退回） | 底层单一真相源 | 体检结论 |
| --- | --- | --- | --- | --- | --- |
| `0.1` | 打开或切换工作区 | 启动台 `Welcome` / 顶栏 Launcher 按钮 / `File → Open Folder` | 选文件夹（含置顶/最近）→ 异步加载树与会话并提示缺失路径 → 关闭启动台返回文档 | `SessionPersistence` / `AppState` / `SingleInstanceHost` | **健康** |
| `0.2` | 随手记 (Quick Note) | 启动行为配置 / Launcher / 系统托盘 | 独立 `900×640` 窗口写收件箱草稿 → 自动保存无噪声 → 退出或切回工作区 | `WindowSessionMode::QuickNote` / `InboxPanel` | **健康** |
| `0.3` | 单文件独立编辑 | 拖入/命令行传入单文件 / `File → Open File` | 独立窄框原路径读写，不扫描父目录、不建 `.pica-*` → 原子保存 → 关窗结束 | `WindowSessionMode::SingleFile` | **健康** |
| `0.4` | 升级单文件/随手记为工作区 | 菜单/命令面板 `Move to Workspace` | `Plan → Commit → Source Cleanup` 三阶段迁移并重绑标签 → 失败显式告警 → `Esc` 取消不改磁盘 | `MoveToWorkspaceModal` | **健康** |

### 4.2 域 1：找东西与精准定位

| ID | 叶子意图 | 唯一主入口（触发） | 四拍闭环（执行 → 反馈 → 退回） | 底层单一真相源 | 体检结论 |
| --- | --- | --- | --- | --- | --- |
| `1.1` | 按名/标题/正文秒跳 | `⌘P / Ctrl+P`（QuickOpen）、`Go → Go to File` | 融合「全部 / 文件与标题 / 全文内容」，不改动左右侧栏布局 → 实时刷新命中 → 回车直达行首或 `Esc` 回到原光标 | `QuickOpen` / `WorkspaceCatalog` | **健康** |
| `1.2` | 全文/正则查资料与并读 | `⌘⇧F / Ctrl+Shift+F`、活动栏 `Search` | 左栏平滑滑出正则/全文分组，支持一键并排对照 → 异步扫描丢弃过期代次 → 收起侧栏不丢正文焦点 | `SidebarTab::Search` / `SearchHost` | **健康** |
| `1.3` | 目录层级浏览 | 活动栏 `Files`、面包屑目录点击 | 左侧文件树（平滑滑展）或主舞台文件夹画廊/列表 → `note_meta` 异步补标题不抖行高 → 点击笔记或收起侧栏 | `SidebarTab::Files` / `ActiveSurface::FolderBrowser` | **健康** |
| `1.4` | 文内查找与替换 | `⌘F / Ctrl+F`、`⌥⌘F / Ctrl+H` | 右上角悬浮卡片输入，**正文垂直零位移** → 实时计数与高亮跳转 → `Esc` 关闭并还焦正文 | `FindPanel` / `pica-editor::FindState` | **健康** |
| `1.5` | 结构定位（大纲/面包屑/书签） | 右栏 `Outline`（克制高亮无蓝条）、顶栏面包屑、底栏书签 | 同步解析未保存标题，单窗格书签位于底栏左侧向上弹出，支持 `⌘F2` 标行与 `⌥F2` 跳书签 → 平滑定位 → `Esc` 关闭弹层并还焦 | CST Outline / `Bookmarks` / `LocationSiblings` | **健康** |
| `1.6` | 多标签总览、历史导航与分栏对照 | 顶栏多行 `Tab Deck` 展开钮、`Go → Back / Forward`、`Window → Split Right` | 多标签点击展开全宽多行圆角芯片总览一键定位/清理；最多 4 栏独立视图，同文件共享 `Rope` 与撤销 → 关栏保留另一份编辑态 | `WindowDock` / `tab_deck` / `rune_kit::Dock` | **健康** |

### 4.3 域 2：专注阅读与写作

| ID | 叶子意图 | 唯一主入口（触发） | 四拍闭环（执行 → 反馈 → 退回） | 底层单一真相源 | 体检结论 |
| --- | --- | --- | --- | --- | --- |
| `2.1` | 连续读写与三态投影 | 打开即编辑；单窗格底栏左侧（分屏窗格头）投影切换器（实时预览 / 源码 / 只读） | 单一 `Rope` + CST 直接块渲染，实时与只读垂直排版 1:1 零跳变；选区等高连续高亮，默认复制纯净 Markdown 源码 → `Mod+Z` 逐步撤销 | `Rope` / `ProjectionPolicy` / `pica-markdown` | **健康** |
| `2.2` | 富文本块编辑 | 文内点击表格/公式/Mermaid/代码/图片，或 `/` 斜杠菜单 | 2D 表格原位流、公式/Mermaid 智能贴靠预览、`ImagePropsPopover` 宽幅调整 → 不遮挡源码 → `Esc` 恢复光标 | `rich_islands` / `RichBlockEditor` / `ImagePropsPopover` | **健康** |
| `2.3` | 媒体资源与附件 | 粘贴图片、外部拖入文件、点击 PDF/音视频标签 | 异步拷贝去重入 `.pica-assets/` 并追踪插入点 → 进度入活动中心、结果入 Toast → 只读模式拒绝写入 | `AssetStore` / `MediaImportHost` / `ActiveSurface::{Pdf,Resource}` | **健康** |
| `2.4` | 无打扰专注、分层动效与可配输入法 | 左侧活动栏「专注写作」按钮 / 命令面板；自动 IME 指示器 | 侧栏与底栏临界阻尼滑展，正文零延迟；无黑边光标上方 `中`/`A` 轻脉冲，状态栏最左端极简可配短标（`EN`/`中`/`EN ⇧`）仅向左伸展零邻位位移 | `focus_writing` / 五层动效模型 / `ImeDisplayConfig` | **健康** |
| `2.5` | 拼写语法检查与词条浮窗 | 自动后台检查；点击波浪线/脚注/术语 | 浮窗提供拼写建议、词库收录或公式/术语渲染预览 → 事务替换可撤销 → `Esc`/外点关闭 | `SpellHost` / `definitions_preview` / `GlossaryVault` | **健康** |
| `2.6` | 保存、外部冲突与统一历史回溯 | 自动保存 / `⌘S` / 冲突横幅 / 统一 `Local History` | 原子写盘保 CRLF/BOM；冲突对比不覆盖本地；历史统一 `全部 \| 本地快照 \| 已发布版本`，共享渲染 Diff 与**按住看原文**，按段/整篇还原均可 `Mod+Z` 撤销 | `SaveFlow` / `LocalHistoryStore` / `ArtifactHistoryService` / `VirtualDiffState` | **健康** |

### 4.4 域 3：操作调度与界面控制

| ID | 叶子意图 | 唯一主入口（触发） | 四拍闭环（执行 → 反馈 → 退回） | 底层单一真相源 | 体检结论 |
| --- | --- | --- | --- | --- | --- |
| `3.1` | 全局命令检索 | 左侧活动栏 `>_`、`⌘⇧P / Ctrl+Shift+P`、`⌘K / Ctrl+K` | 居中浮窗模糊搜索全部可用命令（按上下文自动过滤）→ 即时执行并提示 → `Esc` 严格还焦原正文 | `CommandId` / `commands::Palette` | **健康** |
| `3.2` | 上下文浮动选区栏与源码复制 | 选中正文后自动于当前文档底部居中浮现 | 拖选与 IME 组词期隐藏，最左主按钮一键复制纯净 Markdown 源码，窄栏低频项收进 `•••`；提供格式、AI 摘录、批注与搜索 → 操作完自动更新或隐藏 | `SelectionToolbar` / `selection_actions` / `clipboard` | **健康**（Wave 7 已删除冗余右栏 `Actions` 轨道） |
| `3.3` | 顶部五菜单 | macOS 原生菜单栏 / Linux & Win `Menu`（`F10`） | 固定 `File / Edit / View / Go / Window` 五类，插件动作按 `MenuSection` 注入 → 执行反馈 → `Esc`/外点关闭 | `menus::build_menu_specs` / `MenuCommand::Command(CommandId)` | **健康** |
| `3.4` | 快捷键自定义与弹层仲裁 | `Settings → Keybindings`；全局 `Esc` | 录制快捷键自动冲突检测；所有浮层遵循 `OverlayKind::ALL_BY_Z_DESC` 单一仲裁表 → 即时落盘 | `KeybindingsHost` / `OverlayKind` | **健康** |

### 4.5 域 4：状态掌控、排错与 AI 协作

| ID | 叶子意图 | 唯一主入口（触发） | 四拍闭环（执行 → 反馈 → 退回） | 底层单一真相源 | 体检结论 |
| --- | --- | --- | --- | --- | --- |
| `4.1` | 瞬时成功/报错反馈 | 系统自动触发（保存、格式、复制、导出完成、失败） | 顶中微胶囊自动避让横幅/查找条/弹窗；右下角仅留可操作错误 Toast → 自动淡出或点击消除 | `ToastHost` | **健康** |
| `4.2` | 静谧活动与通知中心 | 状态栏最右侧单一铃铛入口（`⌘⇧N`）与底部工作台 `活动通知` 标签 | 空闲时静谧无字，运行/告警时显现徽标；支持底部工作台全宽检视与快速弹层，后台快检带 `150ms` 防抖防 1 帧闪烁 | `NotificationCenterHost` / `TaskCenterHost` / `BottomDockTab::Activity` | **健康** |
| `4.3` | 文档问题诊断与可拖拽底部工作台 | 状态栏问题角标（>0 才显示）/ 命令面板 `Open Problems` | 舞台列底部平滑滑出可拖拽调高、可展开的 3 标签 `BottomWorkbenchDock`（`工作区问题 \| Agent 审阅 \| 活动通知`），正文波浪线点击弹 QuickFix → 修复走事务可撤销 → 再次点击或 `Esc` 收起 | `ProblemsState` / `BottomWorkbenchDock` / `problems-drawer-slot` | **健康**（Wave 12 升级为可拖拽 3 标签统一底栏） |
| `4.4` | 批注与协作评论 | 右栏 `Comments` tab / `⇧⌘M / Ctrl+Shift+M` | 锚定 W3C `TextQuoteSelector` 添加/回复/解决批注，正文改动重定位 → 侧车存 `.pica-comments/` 不污染正文 → 切回 `Outline` 或收起右栏 | `SidecarHost` / `CommentsPanelState` | **健康** |
| `4.5` | 逐块边框高亮 Agent 审阅 | 状态栏静谧 `Agent` 图标（空闲无字、只读/待审显现徽标）+ 底部工作台 `Agent 审阅` 标签 + 底部悬浮审阅胶囊 | 正文每处改动按顶层块拆分并以圆角主题边框圈出；默认干净 **`终稿`** + **`按住看原文`** + **`终稿 \| 修订`**；胶囊提供醒目带框 **`↑ / ↓`**、逐项 **`放弃此项 / 采纳此项`**、`Alt+↑/↓/↵/⌫` 与 **`全部放弃 / 全部采纳`**；底栏常驻读写锁切换与全宽 Diff 清单 | `McpWriteMode` / `WriteGate` / `InlineReview` / `BottomDockTab::AgentReview` | **健康** |

### 4.6 域 5：样式定制、存储维护与对外输出

| ID | 叶子意图 | 唯一主入口（触发） | 四拍闭环（执行 → 反馈 → 退回） | 底层单一真相源 | 体检结论 |
| --- | --- | --- | --- | --- | --- |
| `5.1` | 即时落盘全舞台设置 | 活动栏齿轮 / `⌘, / Ctrl+,`（3 组 9 节） | 全舞台零闪动硬切打开（`Appearance` 已并入 `General`），支持顶部搜索，修改**即时落盘**无保存/放弃页脚 → `⌘W / Esc` 仅关闭覆层回原正文 | `SettingsStore`（`SETTINGS_VERSION = 18`） | **健康** |
| `5.2` | 排版与实时样稿 | `Settings → Typography` | 宽屏中区实时样稿、右侧参数指标；汇总自定义语法规则数并一键直达 `SyntaxStudio` → 即时生效 | `TypographyForm` / `typography_view` | **健康** |
| `5.3` | 全舞台语法工坊 | `View → Syntax Studio` / 命令面板 / `Settings → Typography` | 全舞台覆层实时调试全局/工作区自定义规则与内置 `:::fold`/`:::proof` → 对比预览与一键恢复默认 → `⌘W / Esc` 关闭 | `SyntaxStudioOverlay` / `CustomSyntaxRuleSet` | **健康** |
| `5.4` | 统计洞察 × 文件与存储维护 | **统计只读**：点击状态栏字数弹出紧凑统计浮层<br>**存储维护**：浮层「管理存储…」或 `Settings → Files & Storage` | 统计浮层轻盈只读（字数/近 7 天活跃/工作区概览）；`Files & Storage` 集中承载自动保存、目录行数分布环形图、`.pica-assets` GC、散落媒体收纳与空目录清理 → 后台异步唤醒 | `WorkspaceStatsHost` / `ActivePopover::Stats` / `usage_stats::maintenance` | **健康** |
| `5.5` | 单文档导出与模态发布中心 | **单篇导出**：`ExportDrawer`（含常驻重新检查按钮）<br>**整站发布**：模态 `PublishCenter`（`File → Publish`） | 单篇走随包 Pandoc/Typst 或免 Pandoc 便携 Markdown；整站走模态 `PublishCenter` 与各向导统一 `← 返回`，共用 `pica_publish::SiteRequest` → 完成后弹 Reveal Toast → `Esc` 逐层回正文 | `ExportPanel` / `PublishCenter` / `pica_publish::SiteRequest` | **健康** |
| `5.6` | 5 个官方内置插件与沙箱扩展 | `Settings → Plugins`（**5 个官方内置插件**开关 + 外部 `plugin.toml` 健康体检） | 12 项核心能力已内建常开；默认仅启用 `backup_sync`，其余 4 项（`github`、`site_publishing`、`feishu`、`ai_prompts`）按需热启停；外部扩展走纯 Rust `rune-psychoscript` 休眠态沙箱与 `DecisionCard` 三态审批 | `OFFICIAL_PLUGINS`（5 个） / `ExternalPluginRuntime` | **持续演进**（`github_manager` 已合并进 `github`，Layer 0 死引擎已清空） |

## 5. 日常改动「按图施工」SOP 与验收基线

以后每提一个 UI 或功能改动，按四步自检：

1. **定位节点**：在第 3 节思维导图里指认改动属于哪个叶子 ID（例如 `1.4`、`4.2`、`5.4`）。如果找不到对应意图节点，先问“这是不是该合并进已有节点，还是伪需求”。
2. **执行五步手术检查**：是否引入重复入口（分叉）？是否留下零调用代码/孤儿状态（悬空）？是否放错设置分组/侧栏（错挂）？是否增加点击层数、焦点丢失、页面跳变或破坏五层动效（四拍变差）？是否复制了已有底层引擎（未收束底座）？
3. **同步更新导图与体检表**：凡增删顶层入口、侧栏 Tab、主表面、设置分组、动效层级或共享引擎，必须在同一 PR 内同步更新本文档第 3–4 节。
4. **跑通验证基线**：遵循 [维护与 UI 自查指南](maintenance-and-ui-check.zh-CN.md)——运行 `python3 -I scripts/check-repo-guards.py`、`RUST_TEST_THREADS=4 bash scripts/check.sh`、`cargo test --locked -p pica-workbench --test i18n_keys`，并通过 `python3 -I scripts/pica-visual-check.py --build --out-dir /tmp/pica-snaps` 与 `python3 -I scripts/pica-motion-check.py --build` 核对真图与 120Hz 动效门禁。

## 6. 已完成收敛里程碑（Wave 0–11）

- **Phase 1–4（早期收敛）**：移除右栏内嵌 `actions-query` 搜索框并统一收口 `CommandPalette`；底栏 `问题` / `审阅` 角标静默化；`CustomSyntax` 合并入 `Typography`；活动栏移除常驻 `Publish` 与 `Artifacts`。
- **Wave 0（`0e670d7d`）**：修复 `macos_arm_dispatch.py`、`rune-canary.yml`、`check-fast.sh` 过滤器与 `SiteVisibility` Z-order；清理死代码与冗余依赖。
- **Wave 1（`af7e5644`）**：删除竞争的 `window.status` / `StatusNoticeOverlay`，全部反馈收敛至 `ToastHost` + `NotificationCenterHost`；消除侧栏双头、补齐工具页状态栏、写锁锚定状态栏。
- **Wave 2A / 2B（`fdfff08d` / `d3fa410c`）**：复用标准依赖与公共原子写/CST helper，用 `regex::Regex` 替代破坏 CJK `?` 的 `globset`；合并静态守卫为 `check-repo-guards.py`，精简 `clippy.toml`，清理死字段 `state_graph`，迁移 `i18n_keys`。
- **Wave 3A / 3B（`07c563d8` / `d8b960aa`）**：统一 `OverlayKind` 弹层表、`ActivePopover`、`DocEphemeralState`、`confirm_dialog_view`、`MenuCommand::Command(CommandId)` 与单一搜索开关；共享 `WakerSlot` 与 `async_slot`，抽取 `note_meta.rs`、`hash.rs`、`definitions_preview.rs`、`theme_switch.rs`、`theme_cjk.rs`。
- **Wave 4（`2905d6b1`）**：消除 `menu_expanded` 引发的三处窗口跳动；`⌘F` 改为零位移悬浮卡片；充实 `Go` 菜单；删除 `site_export_request.rs` 复用 `pica_publish::SiteRequest`；退役孤儿 `SidebarTab::Publish` 转为模态 `PublishCenter`；维护功能从统计页归位至「文件与存储」；移除活动栏常驻语法工坊图标。
- **Wave 5（`d30994e3`）**：删除零调用 Layer 0 `pica-pack.toml` 引擎与 `plugin_packs`（净减约 2,800 行）；删除冗余 `SiteRequest::run_for_publish`；默认构建下将 `script-plugins` 事件开销彻底门控。
- **Wave 6（`70b9a8f5`）**：修复导航、状态栏与弹层缺陷，稳定语义地标，统一菜单与搜索交接。
- **Wave 7（`bf627ff5`）**：移除常驻右栏 `Actions` 轨道（净减约 2,492 行），引入底部悬浮选区工具栏（含阅读模式批注与搜索）、块内直接编辑与 `ImagePropsPopover`，文件夹浏览收束为画廊模式。
- **Wave 8（`92df41f2`）**：`ActiveSurface` 收敛为 4 种内容表面（`Document` / `FolderBrowser` / `Pdf` / `Resource`）；`Settings` 与 `Syntax Studio` 改为全舞台覆层（`⌘W` 仅关覆层不关标签）；`TaskCenter` / `Stats` 转为状态栏悬浮弹层；`Problems` 转为底部可收起抽屉；`Published Artifacts` 并入 `LocalHistory`（`All | Local | Published`，还原可 `Mod+Z` 撤销）；Settings 改为即时落盘并移除保存/放弃页脚，合并 `Appearance` → `General`，目录行数环形图归位 `Files & Storage`。
- **Wave 9**：导出抽屉头常驻 `Recheck` 按钮；统一 `PublishCenter` 与向导 `← 返回`；合并 `github_manager` → `github`（官方插件 `6 → 5`，兼容旧配置），新增 `GitPull` / `GitPush`；飞书 CLI 路径内联配置。
- **Wave 10**：移除右栏大纲活跃项左侧蓝色竖条；合并通知中心与任务中心为状态栏最右单一「活动与通知」弹层；合并状态栏 `Agent` 审阅与读写锁为单一 `AgentCenter` 弹层；将文内审阅条迁移至文档底部居中悬浮胶囊（零顶部跳变、支持「按住看原文」）。
- **Wave 11（`v1.4.2`）**：确立**五层分级动效模型**（恢复 `rune_kit::Dialog` 与按钮/开关 OKLab 弹簧、左/右栏与底部问题抽屉临界阻尼平滑滑展且与正文列同相位锁步、全舞台 `mount_whole()` + `MotionIntent::CUT` 零闪动硬切、单容器非继承 `frame_motion(Anim::INSTANT)`）；状态栏输入法指示器移至右侧信息组最左端（`spacer()` 旁）实现按 `Shift`/切换时 **0px 邻位位移**；后台快速工作区检查增加 `150ms` 旋转器防抖消除 1 帧闪烁；新增官方 120Hz 5 场景动效门禁 `scripts/pica-motion-check.py`。
- **Wave 12（浮动卡片壳层 × 统一底部工作台 × 逐块 Agent 审阅）**：确立 Linear/Arc 式对称 `8pt` 凹陷浮动圆角卡片壳层（移除活动栏硬竖线，正文/大纲批注/底部工作台/Tab Deck 统一 `10pt` 圆角）；多标签溢出升级为标题栏下方全宽展开多行 **Tab Deck**；命令面板迁入左侧活动栏，单窗格视图模式与书签迁至底部状态栏左侧向上弹出并支持底栏弹层单击直切；状态栏空闲静谧化（无常驻「已完成 N」/「Agent 可写」文字噪音）并支持在「设置 → 编辑器」自定义输入法极简映射；底部工作台升级为可拖拽调高/展开的 3 标签统一面板（`工作区问题 | Agent 审阅 | 活动通知`）；Agent 审阅升级为按顶层 Markdown 块精准拆分、圆角主题边框高亮、默认 `终稿`（移除 `对照`，保留 `按住看原文` 与 `终稿 | 修订`）、醒目 `↑/↓` 与逐项 `放弃此项 / 采纳此项`；去除光标输入法徽标黑边、统一中英文混排等高连续选区高亮，并将默认复制与选区栏主按钮统一为纯净 Markdown 源码复制。
