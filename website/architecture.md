# 系统架构、护栏与隐私

Pica 在工程上坚持**严格单向分层、纯无状态核心（Sans-IO）、受控 `unsafe` 隔离与轻量高信噪比护栏**，避免随着功能增长演变成难以维护的大泥球。

---

## 一、20 个 Workspace Crate 的单向分层

| 层级 | 核心 Crate | 职责与边界 |
|---|---|---|
| **文本与语法底座** | `pica-buffer`, `pica-markdown` | 不可变 CoW `Rope`（行/列/UTF-8 偏移）与无损增量 Green/Red CST（CommonMark 652/652） |
| **编辑与状态机** | `pica-editor`, `pica-workspace`, `pica-workbench` | 选区、事务撤销栈、三视图投影、工作区索引、状态图写门控（纯 Sans-IO，零 UI 依赖） |
| **领域能力** | `pica-export`, `pica-sync`, `pica-publish`, `pica-media`, `pica-input-source`, `pica-pdf`, `pica-git`, `pica-github`, `pica-lark` | 离线导出、去重备份/同步、静态站发布、媒体探测、低延迟输入源感知、纯 Rust PDF、Git/GitHub/飞书协议 |
| **协议与设置** | `pica-settings`, `pica-ipc`, `pica-mcp` | 配置持久化、本地 Unix IPC、Agent 协议与修订号防冲突 |
| **交互宿主** | `pica-ui`, `pica-desktop`, `pica-cli` | Rune 原生 GPU 工作台、桌面入口与 CLI 控制面 |

仓库根 `Cargo.toml` 全局强制 `unsafe_code = "forbid"`（仅单一隔离的零依赖叶子 Crate `pica-input-source` 在 `macOS`/`Windows` 子模块内封装最小公开 OS API FFI），并由 CI 治理脚本守卫依赖边界（零 GPUI、零传染性 MPL-2.0 依赖，禁止核心层反向依赖 UI）。

---

## 二、4 层轻量自动化护栏

我们避免维护脆弱的万行几何规则或抽象猴子框架，只保留四层高信噪比防线：

1. **静态架构与红线棘轮**（毫秒级，编译前执行）：
   - `scripts/check-architecture-purity.py`：守卫 4 个纯 Sans-IO 核心与持久化单写者边界；
   - `scripts/check-file-budget.py`：单文件 700 行上限与死代码棘轮；
   - `scripts/check-ui-invariants.py`：零裸 `"document-scroll"`、零不完整 `on_drag`、零丢弃 `spawn`、零 `.backdrop_blur(`、零 `SystemMaterial::Popover`、零装饰 `SPARKLE` 图标等红线；
   - `scripts/check_skill_version.py` & `scripts/check_docs_parity.py`：强校验版本号、插件数、Crate 数与文档链接一致性。
2. **运行时健康底线与规范控件镜像**（`crates/pica-ui/src/layout_audit/`）：
   - 校验存活可见元素无 `NaN`/负尺寸、零 `paint_keep` 不一致、零 `live_only`/panic/重复 key/portal 告警与兄弟键漂移；
   - **T0–T4 瞬态帧检查**：在 `16.6ms` 中间帧验证无 exiting 残影、无异常滑动、终态零残留 `agent_decorations` 与严格不相交的 `agent_ranges`；
   - 配合 `pica-workbench::ui_mirror` 自动生成的零漂移控件矩阵（`docs/ui-action-matrix.zh-CN.md`）。
3. **12 场景无头 GPU 真图与性能检查**（`scripts/pica-visual-check.py`）：
   - 按需启用 `--features tooling`（零正式发版体积开销），在真实排版与渲染引擎上截取 12 个工作台场景 PNG，自动验证明暗极性、macOS 红绿灯零重叠、静止帧零空闲重绘、布局节点数上限与 CPU p50。
4. **核心不变量 Fuzz 与上游 Rune Canary**：
   - 每日聚焦核心数据层（`pica-buffer`、`pica-markdown`、`pica-editor`、`pica-workspace`）的随机属性 Fuzz、覆盖率棘轮与导出视觉验收；
   - 定时追踪上游 `anomalyco/rune` 更新，三平台（Linux / macOS / Windows）全绿才自动同步。

---

## 三、数据隐私与离线承诺

- **本地优先、离线可用**：核心编辑、搜索、大纲、公式、Mermaid、批注、词库、本地历史、离线 PDF/HTML 导出与本地去重备份均无需联网。
- **零遥测**：Pica 不收集任何使用遥测、崩溃上报或笔记统计到远端服务器，「设置 → 数据统计」中的所有记录只存在你本机的数据目录。
- **按需联网且显式触发**：仅在你显式点击「检查更新」、配置云端同步（S3/WebDAV）、发布站点或使用飞书同步时才发起网络请求；版本检查接口匿名访问 GitHub 公开 Release 元数据，不携带任何 Cookie、登录态或笔记路径。
