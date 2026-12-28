# 用户意图与第一性原理决策规范

本文档从**双向第一性原理**与**奥卡姆剃刀原则**出发，规范 Pica 的产品交互设计与底层能力演进：自上而下将用户真实意图画成一棵**业务逻辑思维导图**，逐个叶子节点打磨「触发 → 执行 → 反馈 → 退回」闭环；自下而上拷问多个叶子共享的底层引擎是否最简单、最直接、唯一真值。

代码真值以 `crates/pica-ui/`、`crates/pica-workbench/` 及各核心 Crate 为准（当前基线对应 Wave 0–5 完成后的 `main` 状态）。以后每增加功能、调整布局或删减按钮，先对着本文档第 3–4 节的导图与体检表查节点归属。

## 1. 双向第一性原理决策框架

做任何产品设计、架构调整或功能增删之前，必须同时通过**自上而下**与**自下而上**两个方向的审查。

### 1.1 自上而下（Top-Down）：用户意图 × 认知与注意力物理瓶颈

从人的真实使用出发，而不是从系统已有的模块结构出发，按四步审视：

1. **锚定真实意图**：用户在这一刻到底想达成什么目标（启动进入、找笔记、阅读写作、调度命令、掌控状态、定制输出）？绝不把内部概念（如“工作区元表面”“插件宿主”“构建状态机”）直接暴露成用户必须理解的心智模型。
2. **尊重人的物理与认知瓶颈**：
   - **工作记忆有限（4±1 组块）**：同一导航栏、侧栏、菜单分组或设置页不堆砌互相竞争的平行选项；超过认知容量的列表必须归并或分级。
   - **注意力与心流连续性**：写作过程中杜绝非预期的焦点偷窃、页面跳变（layout shift）、静默态常驻红点或重复弹窗打断。
   - **空间记忆稳定性**：核心地标（侧栏开关、视图切换、命令面板、Agent 写锁、底部状态栏）位置与语义保持稳定，不随窗口宽度、展开菜单或当前标签页类型“变形瞬移”。
   - **决策零摩擦**：同一用户意图只保留一条最清晰的主路径，避免让用户在 2–5 个相似入口/弹窗之间猜测“该点哪一个”。
3. **按四拍压短完整路径**：每项高频意图必须显式设计「**触发 → 执行 → 反馈 → 退回**」完整闭环，尽量减少跳转层数、弹窗嵌套与上下文切换。
4. **默认克制，渐进暴露**：默认画布只为最高频的「读 / 写 / 找」留白；选中文本、表格/代码块操作按需浮现；低频工具（站点发布、语法工坊、存储维护、外部同步、诊断排查）退居二线，按需召唤。

### 1.2 自下而上（Bottom-Up）：底层能力实现的四连拷问

确定用户路径后，从底层工程与机制出发连续追问四个问题：

1. **为什么用这种方式提供该能力？** 是否在重复造轮子（手写标准库或工作区 `Cargo.lock` 已有成熟依赖就能解决的算法/协议/解析器，或手写第二套扫描、缓存、异步通道）？
2. **它解决的是真实问题，还是纸面抽象？** 是否存在零生产调用的“预留扩展层”、只服务 1 个具体实现的重型动态注册表/Schema 框架，或抓不到真实 bug 的防御性测试/脚本剧场？
3. **能不能删掉多余的中间层，换成更直接的做法？** 优先用**类型系统 + 单一真相源（Single Source of Truth）**把整类 bug（状态漂移、z-order 错位、快捷键失步、重复报错）在编译期消灭，而不是靠更多同步代码与运行时兜底去修补。
4. **这是维护成本最低、运行最有效、验证信噪比最高的方式吗？** 优先共享一份核心引擎（CST、索引、异步槽、Diff 渲染、Toast 管线），用最少代码换取最高性能、最低心智负担与最快反馈闭环。

### 1.3 双向交汇准入门禁（改动前 4 问）

新增功能或修复复杂问题时，必须满足：

- **意图唯一**：是否收敛进现有主路径，未制造互相竞争的第二套入口、弹窗或报错通道？
- **认知零税**：是否不抢正文焦点、不引入多余布局跳变、不增加默认写作态噪声？
- **底层单一真相**：是否复用 `pica-markdown` CST、`WorkspaceCatalog`、`async_slot`、`ToastHost`、`CommandId` 与单一弹层表，未复制平行缓存、平行枚举或手写重复工具？
- **删大于增优先**：如果复杂问题源自过度设计，先删减、合并或消除中间层，再决定是否需要新增代码。

### 1.4 思维导图五步手术法

把整个产品画成「**用户 → 一级意图域 → 叶子操作 → 底层共享引擎**」的业务逻辑树后，优化动作就收敛为五种确定性手术：

1. **合并重复分叉**：两个叶子节点解决同一意图（如旧版右栏命令搜索框与居中 `CommandPalette` 并存），合并为一条主路径。
2. **剪除悬空节点**：代码或开关存在，但没挂在任何真实用户路径上（如已删除的 Layer 0 `pica-pack.toml` 引擎、已退役的孤儿 `SidebarTab::Publish`），直接删掉。
3. **归位错挂节点**：节点挂错了心智父分支（如旧版媒体库/空目录清理藏在只读「数据统计」页下，现已归位至「文件与存储」），移回用户直觉所在分支。
4. **压短四拍闭环**：检查每个叶子的 `触发 → 执行 → 反馈 → 退回`，消除多余点击、垂直跳变（如 `⌘F` 悬浮化）与退回后丢失焦点的问题。
5. **收束共享底座**：凡多个叶子都在做同类底层操作（扫描笔记标题、构建站点、哈希缓存、异步 worker、二次确认框、错误提示），在树底端收敛到同一引擎。

## 2. 三项交互铁律

1. **一意图一主入口**：禁止同一用户意图在主界面并存两套互相竞争的入口。新需求优先收敛进现有主路径，而不是新增弹窗、侧栏 Tab 或按钮。
2. **正文第一公民与焦点必回**：开关工具侧栏不抢走正文编辑焦点；关闭任意临时弹窗、浮层或命令面板后，焦点必须严格回到原正文或触发控件。
3. **渐进暴露与统一反馈**：常态写作保持低噪声界面；上下文工具按需浮现；低频功能退入统一命令面板或设置页；所有瞬时确认与报错走统一反馈通道，拒绝多套提示叠加或残留。

## 3. 用户意图业务逻辑思维导图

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
    D4 --> B4["底座: ToastHost / TaskCenter / WriteGate / Sidecar & MCP"]
    D5 --> B5["底座: SettingsStore / pica-export / pica-publish::SiteRequest"]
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
    D1 --> N11["1.1 按名/标题秒跳 (QuickOpen)"]
    D1 --> N12["1.2 全文/正则查资料 (侧栏 Search)"]
    D1 --> N13["1.3 目录层级浏览 (Files / FolderBrowser)"]
    D1 --> N14["1.4 文内查找与替换 (悬浮 FindBar)"]
    D1 --> N15["1.5 结构定位 (大纲 / 面包屑 / 书签)"]
    D1 --> N16["1.6 历史导航与分栏对照 (前进/后退/多栏)"]
    N11 & N12 --> E1A["WorkspaceCatalog + 异步 EventChannel"]
    N13 --> E1B["FilesTree + note_meta 标题缓存"]
    N14 & N15 --> E1C["pica-editor FindState + CST Outline + Bookmarks"]
    N16 --> E1D["WindowDock 导航历史 + rune_kit::Dock"]
```

### 3.4 域 2：专注阅读与写作

```mermaid
flowchart LR
    D2["2. 专注阅读与写作"]
    D2 --> N21["2.1 连续读写与三态投影 (实时/源码/只读)"]
    D2 --> N22["2.2 富文本块编辑 (表格/公式/Mermaid/代码)"]
    D2 --> N23["2.3 媒体资源与附件 (粘贴/拖拽/PDF/音视频)"]
    D2 --> N24["2.4 无打扰专注与稳定窗口框"]
    D2 --> N25["2.5 拼写语法检查与词条浮窗"]
    D2 --> N26["2.6 保存、外部冲突与本地历史回溯"]
    N21 & N22 & N25 --> E2A["Rope + pica-markdown CST + 虚拟行渲染"]
    N23 --> E2B["AssetStore + MediaImportHost + PDF/Resource 视图"]
    N24 --> E2C["FocusWriting + 稳定 Titlebar/FindBar"]
    N26 --> E2D["SaveFlow + RecoveryController + LocalHistoryStore"]
```

### 3.5 域 3：操作调度与界面控制

```mermaid
flowchart LR
    D3["3. 操作调度与界面控制"]
    D3 --> N31["3.1 全局命令检索 (CommandPalette)"]
    D3 --> N32["3.2 当前上下文操作 (右栏 Actions)"]
    D3 --> N33["3.3 顶部五菜单 (File/Edit/View/Go/Window)"]
    D3 --> N34["3.4 快捷键自定义与弹层仲裁"]
    N31 & N32 & N33 --> E3A["CommandId + MenuSpec 单一声明源"]
    N34 --> E3B["KeybindingsHost + OverlayKind 单一 z-order 表"]
```

### 3.6 域 4：状态掌控、排错与 AI 协作

```mermaid
flowchart LR
    D4["4. 状态掌控、排错与 AI 协作"]
    D4 --> N41["4.1 瞬时成功/报错反馈 (Toast)"]
    D4 --> N42["4.2 活动与通知中心 (状态栏最右统一入口)"]
    D4 --> N43["4.3 文档问题诊断与快速修复 (Problems)"]
    D4 --> N44["4.4 批注与协作评论 (Comments)"]
    D4 --> N45["4.5 Agent 权限、变更清单与底部悬浮审阅胶囊"]
    D4 --> N46["4.6 已发布 Artifact 版本回溯"]
    N41 & N42 --> E4A["ToastHost + NotificationCenterHost + TaskCenterHost"]
    N43 --> E4B["ProblemsState + QuickFix Popover"]
    N44 & N45 --> E4C["SidecarHost + MCP WriteGate + InlineReview"]
    N46 --> E4D["ArtifactHistoryService + VirtualDiffState"]
```

### 3.7 域 5：样式定制、存储维护与对外输出

```mermaid
flowchart LR
    D5["5. 样式定制、存储维护与对外输出"]
    D5 --> N51["5.1 外观、通用与编辑器偏好"]
    D5 --> N52["5.2 排版与实时样稿 (Typography)"]
    D5 --> N53["5.3 极客块样式工坊 (SyntaxStudio)"]
    D5 --> N54["5.4 空间统计与存储维护 (分工归位)"]
    D5 --> N55["5.5 单文档导出与整站发布"]
    D5 --> N56["5.6 官方插件与外部同步 (按需开关)"]
    N51 & N52 & N53 --> E5A["SettingsStore + CustomSyntaxRuleSet"]
    N54 --> E5B["WorkspaceStatsHost (Statistics 只读 / Files 维护)"]
    N55 --> E5C["ExportDrawer + pica-publish::SiteRequest"]
    N56 --> E5D["OFFICIAL_PLUGINS (6 个) + ExternalPluginRuntime"]
```

## 4. 叶子节点逐项第一性原理体检表

以下 32 个叶子节点覆盖 Pica 当前全部真实用户路径（对应 `d30994e3` 代码现状）。状态图例：**健康**（主路径唯一、闭环清晰、底座共享）、**观察/可精简**（功能正确，但存在未来进一步收敛或插件外置空间）。

### 4.1 域 0：启动与会话模式

| ID | 叶子意图 | 唯一主入口（触发） | 四拍闭环（执行 → 反馈 → 退回） | 底层单一真相源 | 体检结论与后续方向 |
| --- | --- | --- | --- | --- | --- |
| `0.1` | 打开或切换工作区 | 启动台 `Welcome` / 顶栏 Launcher 按钮 / `File → Open Folder` | 选文件夹（含置顶/最近）→ 异步加载树与会话并提示缺失路径 → 关闭启动台返回文档 | `SessionPersistence` / `AppState` / `SingleInstanceHost` | **健康**：多窗口与单实例 IPC 共用同一启动解析入口 |
| `0.2` | 随手记 (Quick Note) | 启动行为配置 / Launcher / `Inbox` 快捷入口 | 直接写收件箱草稿，轻量侧栏仅列收件箱 → 自动保存无噪声 → 退出或切回工作区 | `WindowSessionMode::QuickNote` / `InboxPanel` | **健康**：与工作区会话隔离，不污染历史空文件 |
| `0.3` | 单文件独立编辑 | 拖入/命令行传入单文件 / `File → Open File` | 独立窄框编辑，不扫描父目录 → 原子保存 → 关窗结束 | `WindowSessionMode::SingleFile` | **健康**：彻底避免扫描无关大目录 |
| `0.4` | 升级单文件/随手记为工作区 | 菜单/操作面板 `Move to Workspace` | 选目标工作区与子路径 → 迁移文件并重绑标签 → `Esc` 取消不改磁盘 | `MoveToWorkspaceModal` | **健康**：使用统一 `OverlayKind::MoveToWorkspaceModal` 仲裁 |

### 4.2 域 1：找东西与精准定位

| ID | 叶子意图 | 唯一主入口（触发） | 四拍闭环（执行 → 反馈 → 退回） | 底层单一真相源 | 体检结论与后续方向 |
| --- | --- | --- | --- | --- | --- |
| `1.1` | 按名/标题秒跳 | `⌘P / Ctrl+P`（QuickOpen）、`Go → Go to File` | 模糊匹配文件名/标题/词条，不改动左右侧栏布局；支持一键接力全文搜索 → 列表即时刷新 → `Esc` 回到原光标 | `QuickOpen` / `WorkspaceCatalog` | **健康**：主跳路径最短，不扰动布局 |
| `1.2` | 全文/正则查资料 | `⌘⇧F / Ctrl+Shift+F`、活动栏 `Search`、`Go → Search in Workspace` | 左栏展示正则/全文匹配分组，支持并排对照 → 异步扫描丢弃过期代次 → `Esc`/切换图标收起不丢正文 | `SidebarTab::Search` / `SearchHost`（`EventChannel`） | **健康**：与 `1.1` 分工明确（秒跳 vs 查资料） |
| `1.3` | 目录层级浏览 | 活动栏 `Files`、`Go → Folder Browser`、面包屑目录点击 | 树状浏览（单一文件头，无双层顶栏）或画廊/列表切换 → `note_meta` 异步补标题不抖行高 → 返回笔记或收起侧栏 | `SidebarTab::Files` / `FolderBrowser` / `note_meta` | **健康**：Wave 1/3B 已消除双头与 3 份重复标题读取 |
| `1.4` | 文内查找与替换 | `⌘F / Ctrl+F`、`Edit → Find` / `Replace` | 右上角悬浮磨砂卡片输入，**正文垂直零位移** → 实时计数与高亮跳转，可展开替换行 → `Esc` 关闭并还焦正文 | `FindPanel` / `pica-editor::FindState` | **健康**：Wave 4 已改为零位移悬浮卡片（测试已断言 `editor_y` 恒定） |
| `1.5` | 结构定位（大纲/面包屑/书签） | 右栏 `Outline`  tab、顶栏面包屑与书签、`Go → Bookmarks` | 实时解析未保存标题与同级文件，支持 `⌘F2` 标行与 `⌥F2` 跳书签 → 选中即平滑滚动定位 → `Esc` 关闭弹出菜单 | `SearchHost` CST Outline / `Bookmarks` / `LocationSiblings` | **健康**：打开已加载文档大纲改为同步零延迟 |
| `1.6` | 历史导航与分栏对照 | `Go → Back / Forward`、`Window → Split Right` | 前进/后退恢复原光标与滚动位置；多栏独立维护视图与标签 → 分栏宽度自适应让位 → 关闭分栏保留另一份编辑状态 | `WindowDock` 导航栈 / `rune_kit::Dock` | **健康**：单一 `SidebarTab` + `Dock` 状态源 |

### 4.3 域 2：专注阅读与写作

| ID | 叶子意图 | 唯一主入口（触发） | 四拍闭环（执行 → 反馈 → 退回） | 底层单一真相源 | 体检结论与后续方向 |
| --- | --- | --- | --- | --- | --- |
| `2.1` | 连续读写与三态投影 | 默认打开即编辑；顶栏投影切换器（实时预览 / 源码 / 只读） | 直接打字编辑（IME 组合态保护、智能成对输入），三态垂直排版稳定 → 实时渲染无双份文本副本 → `Mod+Z` 逐步撤销 | `Rope` / `ProjectionPolicy` / `pica-markdown` CST | **健康**：全链路单一 `Rope`，零双状态漂移 |
| `2.2` | 富文本块编辑 | 文内点击表格/公式/Mermaid/代码块，或 `/` 斜杠菜单 | 原位 2D 表格编辑或独立浮窗草稿编辑（`RichBlockEditor`）→ 实时预览不遮挡源码 → `Esc` 退出并恢复光标 | `rich_islands` / `RichBlockEditor` / `SlashMenu` | **健康**：按需浮现，不污染常规纯文字写作 |
| `2.3` | 媒体资源与附件 | 粘贴图片、外部拖入文件、点击 PDF/音视频标签 | 异步拷贝去重入 `.pica-assets/` 并追踪插入点 → 进度入 TaskCenter、结果入 Toast → 只读模式拒绝写入 | `AssetStore` / `MediaImportHost`（`EventChannel`） / `PdfTabState` / `ResourceTabState` | **健康**：Wave 3B 已统一异步信道，不阻塞主线程 |
| `2.4` | 无打扰专注与稳定窗口框 | 命令/右栏 `Focus writing`、`F10` 切换菜单栏（非 macOS） | 隐藏四周栏留白写作；切换菜单栏不再触发活动栏/标题栏/正文跳动 → 平滑过渡 → `Esc` 退出专注回到原栏 | `focus_writing` / `titlebar::tab_is_title` / `actions::activity_visible` | **健康**：Wave 4 已消除 `menu_expanded` 引发的三处联动跳变 |
| `2.5` | 拼写语法检查与词条浮窗 | 自动后台检查（`Settings → Editor` 开关）；点击波浪线/脚注/术语 | 浮窗提供拼写建议、加入词典或富文本公式/术语预览 → 事务性替换可撤销 → `Esc` 或外点关闭 | `SpellHost` / `definitions_preview` / `GlossaryVault` | **健康**：Wave 3B 已拆分 `definitions_preview.rs` 并收敛 FNV 哈希 |
| `2.6` | 保存、外部冲突与本地历史 | 自动保存 / `⌘S` / 冲突横幅 / `Local History` | 保留原始换行与 BOM 原子写盘；磁盘变动弹对比弹窗不覆盖本地；历史支持按段/整篇撤销式恢复 → 统一保存状态点与 Toast → 关闭弹窗回正文 | `SaveFlow` / `RecoveryController` / `LocalHistoryStore` / `VirtualDiffState` | **健康**：Wave 3B 已统一 `VirtualDiffState::install_waker` 与 `hash.rs` |

### 4.4 域 3：操作调度与界面控制

| ID | 叶子意图 | 唯一主入口（触发） | 四拍闭环（执行 → 反馈 → 退回） | 底层单一真相源 | 体检结论与后续方向 |
| --- | --- | --- | --- | --- | --- |
| `3.1` | 全局命令检索 | `⌘⇧P / Ctrl+Shift+P`、`⌘K / Ctrl+K`、`View → Command Palette` | 居中浮窗模糊搜索全部可用命令（自动按上下文过滤）→ 即时执行并提示结果 → `Esc` 严格还焦打开前控件/正文 | `CommandId` / `commands::Palette` | **健康**：已彻底移除竞争的右栏第二搜索框 |
| `3.2` | 当前上下文操作 | 右栏 `Actions` tab / 顶栏 `Actions` 按钮（`⌘⌥K`） | 无选区显示文档高频动作，有选区/表格/块时切为对象工具 → 不抢编辑器焦点 → 再次点击或快捷键收起 | `workbench_chrome/actions.rs` / `selection_actions` | **观察/可精简**：无选区时与命令面板/菜单仍有轻度重叠，后续可评估收敛为「轻量选中浮动条 + 固定 `Outline | Comments` 右栏」 |
| `3.3` | 顶部五菜单 | macOS 原生菜单栏 / Linux & Win `Menu`（`F10`） | 固定 `File / Edit / View / Go / Window` 五类，`Go` 承载高频跳转，插件动作按 `MenuSection` 注入 → 选中即执行 → `Esc`/外点关闭 | `menus::build_menu_specs` / `MenuCommand::Command(CommandId)` | **健康**：Wave 3A/4 已消除透传枚举并平衡 `Go` 菜单 |
| `3.4` | 快捷键自定义与弹层仲裁 | `Settings → Keybindings`；全局 `Esc` | 录制快捷键自动检测冲突；所有浮层严格遵循单一 z-order，同一时刻最多 1 个阻塞弹窗且禁止弹出层叠在弹窗后 → 实时生效提示 → 取消恢复 | `KeybindingsHost` / `OverlayKind::ALL_BY_Z_DESC` | **健康**：Wave 3A 已将 19/15 平行枚举收敛为单一声明表 |

### 4.5 域 4：状态掌控、排错与 AI 协作

| ID | 叶子意图 | 唯一主入口（触发） | 四拍闭环（执行 → 反馈 → 退回） | 底层单一真相源 | 体检结论与后续方向 |
| --- | --- | --- | --- | --- | --- |
| `4.1` | 瞬时成功/报错反馈 | 系统自动触发（保存、格式、复制、导出完成、失败） | 顶中微胶囊自动躲避横幅/悬浮查找条/弹窗，不挡按钮；失败带可操作按钮 → 到点自动淡出 → 点击消除 | `ToastHost` | **健康**：Wave 1 已彻底删掉竞争的 `window.status` / `StatusNoticeOverlay` |
| `4.2` | 活动与通知中心 | 底部状态栏最右侧单一入口（运行中显示旋转器与任务名，有告警显示「告警 N」，有未读完成显示「已完成 N」，空闲为静默铃铛） | 统一承接持久 I/O 告警（`需要处理`）、实时后台进度与取消（`进行中`）、近期完成记录（`最近`），关闭仅清未读角标而不自动擦除历史；空状态自适应紧凑高度 | `NotificationCenterHost` / `TaskCenterHost` / `ActivePopover::ActivityCenter` | **健康**：已合并左下角孤儿通知铃铛与右下角任务入口，移除冗余浮卡与五筛选 Tab |
| `4.3` | 文档问题诊断与快速修复 | 状态栏问题角标（>0 才显示）/ 命令面板 `Open Problems` | 主区列出工作区与当前文档诊断，正文内波浪线点击弹 QuickFix → 修复走事务可撤销 → 切回文档 | `ProblemsState` / `ActiveSurface::Problems` | **健康**：静默态零噪声，无问题时不占据底栏注意力 |
| `4.4` | 批注与协作评论 | 右栏 `Comments` tab / `Edit → Add Comment` | 锚定正文选区添加/回复/解决批注，磁盘变动增量同步 → 未读点提示 → 切回 `Outline` 或收起右栏 | `SidecarHost` / `CommentsPanelState` | **健康**：侧车文件不污染正文 Markdown |
| `4.5` | Agent 权限与文中修订审阅 | 状态栏单一 `Agent` 入口（`Agent 可写` / `🔒 Agent 只读` / `Agent · 待审 N`）打开统一 `AgentCenter` 弹层；有待审变更时文档底部居中浮现悬浮审阅胶囊 | 同一 `AgentCenter` 弹层管理写入权限与待审文件/提案；文内原位修订、底部悬浮胶囊支持零顶部跳变、**按住看原文**、`修订/对照/终稿` 切换与全局采纳/放弃；常规 Agent 文内编辑不再污染后台任务列表 | `McpWriteMode` / `WriteGate` / `InlineReview` / `ActivePopover::AgentCenter` | **健康**：权限、待审列表与文内审阅完成收口，消除顶部挤压与可写态误画闭锁图标 |
| `4.6` | 已发布 Artifact 版本回溯 | 命令面板 / `View → Artifacts` | 浏览已发布 Artifact 的历史版本差异并可单调递增恢复为新版本 → 虚拟化 Diff 渲染 → 切回文档 | `ArtifactHistoryService` / `ActiveSurface::Artifacts` | **观察/可精简**：与 `2.6` 本地历史同属“版本差异与恢复”心智，后续可评估并入统一历史视图/筛选器 |

### 4.6 域 5：样式定制、存储维护与对外输出

| ID | 叶子意图 | 唯一主入口（触发） | 四拍闭环（执行 → 反馈 → 退回） | 底层单一真相源 | 体检结论与后续方向 |
| --- | --- | --- | --- | --- | --- |
| `5.1` | 外观、通用与编辑器偏好 | 活动栏齿轮 / `⌘, / Ctrl+,`（`General` / `Appearance` / `Editor`） | 左侧 3 组清晰导航 + 顶部全文搜索；修改即时预览，底部统一「保存 / 放弃」→ 状态与错误提示明确 → 关闭返回原页 | `SettingsStore` / `SettingsPanel` | **健康**：设置模型与校验全部收敛在 `pica-settings` |
| `5.2` | 排版与实时样稿 | `Settings → Typography` | 宽屏中区实时样稿、右侧参数指标；同时汇总自定义语法规则数并一键直达 `SyntaxStudio` → 实时生效 → 保存或放弃 | `TypographyForm` / `typography_view` | **健康**：已吸收原独立的 `CustomSyntax` 设置页 |
| `5.3` | 极客块样式工坊 | `View → Syntax Studio` / 命令面板 / `Settings → Typography` | 低频极客能力不再常驻左侧活动栏；实时可视化调试内置与自定义语法块样式 → 独立对比预览 → `Esc` / 关闭并拦截未保存草稿 | `ActiveSurface::SyntaxStudio` / `CustomSyntaxRuleSet` | **健康**：Wave 4 已移出常驻活动栏图标，符合渐进暴露 |
| `5.4` | 空间统计与存储维护 | **统计只读**：`Settings → Statistics`（或状态栏字数）<br>**维护操作**：`Settings → Files & Storage`（或散落媒体横幅按钮） | `Statistics` 纯粹展示字数、目录饼图、磁盘构成与近 7 天活跃；`Files & Storage` 集中承载自动保存、`.pica-assets` 垃圾回收、散落媒体收纳与空目录清理 → 后台扫描唤醒 → 关闭返回 | `WorkspaceStatsHost` / `usage_stats::maintenance` | **健康**：Wave 4 已完成「只读洞察 vs 清理维护」彻底归位 |
| `5.5` | 单文档导出与整站发布 | **单篇导出**：`ExportDrawer`（`ExportDocument`）<br>**整站发布**：`PublishCenter` 弹窗（`File → Publish` / `OpenPublish`）→ `PublishWizard`；运行时健康检查保留在 `Settings → About` | 单篇走 Pandoc/Typst 抽屉预览与覆盖确认；整站走模态 `PublishCenter`（已退役孤儿 `SidebarTab::Publish`）与 5 步向导，本地建站与 GitHub Docs 共用唯一 `SiteRequest` → 进度入抽屉/TaskCenter，完成发 Reveal Toast → `Esc` 逐层关闭回正文 | `ExportPanel` / `pica_publish::SiteRequest` / `PublishSidebarState` | **健康**：Wave 4/5 已消除第二套 `SiteJob` 构造器与冗余 `run_for_publish` |
| `5.6` | 官方插件与外部同步 | `Settings → Plugins`（6 个官方内置插件开关 + 外部 `plugin.toml` 诊断）；启用后按需显现 `Backup` / `AiPrompts` / `GitHub` / `Feishu` | 默认仅保留核心写作面；启用 `backup_sync` / `ai_prompts` 后出现对应设置项；`script-plugins` 未开启时不分配面板签名与每编辑 JSON 事件 → Plugin Doctor 刷新状态 → 停用即时回收状态 | `OFFICIAL_PLUGINS`（6 个） / `ExternalPluginRuntime` | **观察/可精简**：Layer 0 `pica-pack.toml` 死引擎已在 Wave 5 删净；后续里程碑可先通过内部隔离缝把 `feishu` / `github_manager` / `site_publishing` 从主宿主解耦，再按需外置插件仓 |

## 5. 日常改动「按图施工」SOP 与验收基线

以后每提一个 UI 或功能改动，按四步自检：

1. **定位节点**：在第 3 节思维导图里指认改动属于哪个叶子 ID（例如 `1.4`、`5.4`）。如果找不到对应意图节点，先问“这是不是该合并进已有节点，还是伪需求”。
2. **执行五步手术检查**：是否引入重复入口（分叉）？是否留下零调用代码/孤儿状态（悬空）？是否放错设置分组/侧栏（错挂）？是否增加点击层数、焦点丢失或页面跳变（四拍变差）？是否复制了已有底层引擎（未收束底座）？
3. **同步更新导图与体检表**：凡增删顶层入口、侧栏 Tab、主表面、设置分组或共享引擎，必须在同一 PR 内同步更新本文档第 3–4 节。
4. **跑通验证基线**：遵循 [维护与 UI 自查指南](maintenance-and-ui-check.zh-CN.md)——运行 `python3 -I scripts/check-repo-guards.py`、`RUST_TEST_THREADS=4 bash scripts/check.sh`、`bash scripts/check-fast.sh`、`cargo test --locked -p pica-workbench --test i18n_keys`，并通过 `python3 -I scripts/pica-visual-check.py --build --out-dir /tmp/pica-snaps` 肉眼核对截图无重叠、截断与焦点错乱。

## 6. 已完成收敛里程碑

- **Phase 1–4（早期收敛）**：移除右栏内嵌 `actions-query` 搜索框并统一收口 `CommandPalette`；底栏 `问题` / `审阅` 角标静默化；`CustomSyntax` 合并入 `Typography`；活动栏移除常驻 `Publish` 与 `Artifacts`。
- **Wave 0（`0e670d7d`）**：修复 `macos_arm_dispatch.py`、`rune-canary.yml`、`check-fast.sh` 过滤器与 `SiteVisibility` Z-order；清理死代码与冗余依赖。
- **Wave 1（`af7e5644`）**：删除竞争的 `window.status` / `StatusNoticeOverlay`，全部反馈收敛至 `ToastHost` + `NotificationCenterHost`；消除侧栏双头、补齐工具页状态栏、写锁锚定状态栏。
- **Wave 2A / 2B（`fdfff08d` / `d3fa410c`）**：复用 `sha1`/`base64`/`hex`/`percent-encoding`/`roxmltree` 与公共原子写/CST helper，用 `regex::Regex` 替代破坏 CJK `?` 的 `globset`；合并静态守卫为 `check-repo-guards.py`，精简 `clippy.toml`，清理死字段 `state_graph`，迁移 `i18n_keys`。
- **Wave 3A / 3B（`07c563d8` / `d8b960aa`）**：统一 `OverlayKind` 弹层表、`ActivePopover`、`DocEphemeralState`、`confirm_dialog_view`、`MenuCommand::Command(CommandId)` 与单一搜索开关；共享 `WakerSlot` 与 `async_slot`，抽取 `note_meta.rs`、`hash.rs`、`definitions_preview.rs`、`theme_switch.rs`、`theme_cjk.rs`。
- **Wave 4（`2905d6b1`）**：消除 `menu_expanded` 引发的三处窗口跳动；`⌘F` 改为零位移悬浮磨砂卡片；充实 `Go` 菜单；删除 `site_export_request.rs` 复用 `pica_publish::SiteRequest`；退役孤儿 `SidebarTab::Publish` 转为模态 `PublishCenter`；维护功能从「数据统计」归位至「文件与存储」；移除活动栏常驻「语法工坊」图标。
- **Wave 5（`d30994e3`）**：删除零调用 Layer 0 `pica-pack.toml` 引擎与 `plugin_packs`（净减约 2,800 行）；删除冗余 `SiteRequest::run_for_publish`；默认构建下将 `last_plugin_panel_doc_sig` 与每编辑 `push_event("document.changed", ...)` 移至 `#[cfg(feature = "script-plugins")]` 下并精简 `plugin_runtime/stub.rs`。
- **Wave 6（`70b9a8f5`）**：修复导航、状态栏与弹层缺陷，稳定语义地标，统一菜单与搜索交接。
- **Wave 7（`bf627ff5`）**：移除常驻右栏 `Actions` 轨道（净减约 2,492 行），引入选区悬浮操作栏（含阅读模式批注与搜索）、块内直接编辑与 `ImagePropsPopover`，文件夹浏览收束为画廊模式。
- **Wave 8（`92df41f2`）**：`PaneTab` / `ActiveSurface` 去污染（仅保留 `Document` / `Pdf` / `Resource` / `Folders`），`Settings` 与 `Syntax Studio` 改为全舞台覆盖层（`Cmd+W` 正确关闭覆盖层而非后台标签），`TaskCenter` / `Stats` 转为状态栏悬浮弹层，`Problems` 转为底部可收起抽屉，`Published Artifacts` 并入 `LocalHistory`（支持 `All | Local | Published` 且打开文档还原可 `Mod+Z` 撤销）；Settings 改为即时落盘并移除 `Save` / `Discard` 页脚，合并 `Appearance` → `General`，目录行数分布环形图归位 `Files & Storage`，新增 `BackupNow` / `SyncNow` 命令。
- **Wave 9**：导出抽屉状态头常驻 `Recheck` 按钮（完整诊断仍保留在 `Settings → About`）；统一 `PublishCenter` 入口与各向导 `← 返回`、`SiteVisibility` 保存刷新与单菜单入口；合并 `github_manager` → `github`（官方插件 `6 → 5`，默认关闭且兼容读取旧 `github_manager` 配置），新增 `GitPull` / `GitPush` 命令并提升 `Pull` 为顶层按钮；飞书 CLI 路径配置内联展开，文件树右键菜单按笔记关联状态过滤。
- **Wave 10**：移除右栏大纲活跃项左侧蓝色边带；全局默认关闭 `Transition::opacity()` 消除打开设置及面板切换时的全屏闪动残影，仅保留弹窗/弹层/Toast 显式过渡；合并通知中心与任务中心为状态栏最右单一「活动与通知」弹层（自适应高度、移除五筛选 Tab 与右下角冗余进度浮卡、关闭不清历史）；合并状态栏 `Agent` 审阅与读写锁为单一 `AgentCenter` 弹层；将文内审阅条迁移至文档底部居中悬浮胶囊（零顶部跳变、支持「按住看原文」），常规 Agent 编辑与格式化不再写入任务列表。
