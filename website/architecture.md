# 系统架构、五层护栏与隐私

Pica 用工程纪律兑现产品克制：整个代码库由 **19 个严格单向分层的 Rust Crate** 构成，零 Electron、零 WebView、零 GPUI、零 MPL-2.0，全部 19 个 Workspace Crate 强制开启 `unsafe_code = "forbid"`。

---

## 1. 19 个严格单向分层的 Rust Crate

只有最顶层的 `pica-ui` 与 `apps/pica-desktop` 链接 Rune GPU 引擎；所有文本缓冲、Markdown CST、编辑命令、工作区索引、导出、备份同步与 CLI 控制面全部做到**零 UI 依赖（Sans-IO 优先）**，既支撑桌面实时渲染，也支撑 CLI 离线批处理。

```text
用户键鼠 / IME / 触控板                       AI Agent / 终端脚本（28 条语义 pica CLI）
           │                                                │
           ▼                                                ▼
   pica-editor 纯命令层                           pica-cli → pica-ipc (Unix IPC / 无头回退)
    → 原子 Transaction(User)                        → pica-mcp 语义内核 → Transaction(Agent)
           │                                                │
           └────────────────────────┬───────────────────────┘
                                    ▼
       pica-workspace（WorkspaceSession + 单实例 DocumentRegistry）
         ├─ 文件树 / .gitignore / 内存优先搜索 / 双链与引用索引
         ├─ 隐藏媒体库 .pica-assets/{images,audio,video}/ + ledger.json
         └─ DocumentSession（跨分屏、跨窗口、跨 CLI 全局共享唯一状态）
              ├─ pica-buffer: 不可变 CoW Rope + UTF-8/UTF-16/行号 + UndoHistory
              ├─ pica-markdown: 唯一无损增量 Green/Red CST (CommonMark 652/652)
              └─ 22 条并行缓存诊断 + QuickFix（全部锚定 BufferOffset）
                                    │
         ┌──────────────────────────┼──────────────────────────┐
         ▼                          ▼                          ▼
 pica-workbench             pica-export / pica-publish    pica-sync / pica-lark
  (零 UI 依赖工作台核心)      - CST → Pandoc JSON AST       - 内容寻址去重备份/同步
  - 标签/历史/审阅/i18n        → 随包 Pandoc / Typst         (Local / S3 / WebDAV)
  - 4 个官方插件门控          - 免 Pandoc 便携 Markdown     - 飞书 .md / Docx 三方合并
  - ActionRegistry & 任务     - 静态站构建 & 内部 Git 发布
         │
         ▼
 pica-ui + apps/pica-desktop（唯一 Rune GPU 桌面宿主，f2825b95）
```

| 分层 | Crate | 职责边界 |
| --- | --- | --- |
| **文本与语法内核** | `pica-buffer`, `pica-markdown`, `pica-editor` | CoW `Rope`、无损增量 CST、三态投影、2D 表格、查找替换与 Level 1/2 无损格式化 |
| **工作区与同步** | `pica-workspace`, `pica-sync` | 单实例文档注册表、媒体库收纳与 GC、空目录清理、去重加密备份与多端同步 |
| **出版与外部集成** | `pica-export`, `pica-publish`, `pica-git`, `pica-github`, `pica-lark` | 离线多格式与便携 Markdown 批量导出、静态站、受限内部 Git、GitHub 发布与飞书同步 |
| **基础叶子层** | `pica-settings`, `pica-ipc`, `pica-pdf`, `pica-media` | 版本化设置（`SETTINGS_VERSION = 19`）与 `ProfileGuard`、本机 IPC v2、纯 Rust `hayro` PDF、魔数媒体探测 |
| **控制面与工作台** | `pica-mcp`, `pica-cli`, `pica-workbench` | 嵌入式语义编辑/三档审阅内核、28 条语义 CLI、标签/统一历史/4 个官方内置插件门控与中英双语表 |
| **桌面宿主** | `pica-ui`, `apps/pica-desktop` | Rune 原生 GPU 界面、五层分级动效、按需 `--features tooling` 无头截图与 120Hz 动效门禁 |

---

## 2. 八项不可违背的架构铁律

1. **单一文本真相**：同路径文档跨分屏、跨窗口、跨 CLI 全局共享唯一 `DocumentSession` 与 `Rope`，严禁文本镜像副本。
2. **单一语法前端**：编辑、大纲、搜索、诊断、格式化与导出共用 `pica-markdown` 无损增量 CST，严禁第二套解析器或正则预处理。
3. **强类型字节坐标**：跨层统一使用 `BufferOffset` + 按视口懒加载的 `ViewportProjection`；UTF-16 仅在 OS IME 边界换算。
4. **全程原子与可撤销**：保留原始 CRLF/LF、BOM 与未改动空白；编辑、格式化、本地历史/已发布版本恢复及已开文档链接改写均走 `Transaction`。
5. **五层分级动效边界**：禁止在根容器一刀切关闭弹簧或全局清零过渡；侧栏/抽屉临界阻尼滑展与阅读列锁步，全舞台覆层硬切零闪动，正文零延迟。
6. **零主线程自旋**：后台扫描与富媒体解码完成时才唤醒 UI，静止态保持 `the window draws none`。
7. **依赖纯净与内存安全**：全部 19 个 Workspace Crate 强制 `unsafe_code = "forbid"`，零 `[patch.crates-io]`，Rune 统一锁定单一 rev（`f2825b95`）。
8. **内建核心与插件解耦**：12 项核心写作/阅读能力内建常开，**4 个官方内置插件**停用后不影响正文读写与保存。

---

## 3. 五层自动化质量护栏

我们不依赖脆弱的万行几何像素断言或手工点测，而是用五层互补的自动化门禁把回归拦在合并之前：

| 护栏 | 工具 / 入口 | 守住什么 |
| --- | --- | --- |
| **1. 毫秒级静态守卫** | `scripts/check-repo-guards.py`、`check-boundaries.sh`、`check-plugin-contract.py`、`check_docs_parity.py`、`check_skill_version.py` | Crate 单向边界、生产文件 `≤ 1500L` 防大泥球、零 `.backdrop_blur`、零裸滚动条 key、Sans-IO 与单写者边界、插件契约与版本/文档强一致 |
| **2. 运行时健康与 `T0–T4`** | `layout_audit` + `layout_audit/transient.rs` | 零 `NaN`/负宽高、零重复兄弟 key（`T0`）、正文无残影与异常滑动（`T1–T2`）、审阅终态零残留（`T3–T4`） |
| **3. 12 场景无头 GPU 真图** | `scripts/pica-visual-check.py` | 亮/暗双主题极性、macOS 红绿灯零压盖、静止零空闲重绘、布局节点预算与长文档 CPU 耗时 |
| **4. 5 场景 120Hz 动效门禁** | `scripts/pica-motion-check.py` | 基于 Rune 官方 `RUNE_MOTION_GATE` 与 `--strip`，在 120Hz 下验证侧栏/抽屉平滑滑展、全舞台硬切无闪动、真实 `Dialog` 与悬停弹簧存活 |
| **5. 夜间 Fuzz 与上游 Canary** | `fuzz/` + `rune-canary.yml` | 持续模糊测试 `pica-buffer` / `pica-markdown` 解析器稳定性，并每日追踪上游 Rune 演进 |

---

## 4. 离线优先与零遥测隐私承诺

- **零遥测、零统计上报、零云端账号**：Pica 不会在后台收集你的使用习惯、设备指纹、文件名或文档内容。
- **使用统计只留本机**：状态栏统计浮层与「文件与存储」的数据完全保存在本机用户数据目录，永不外传。
- **所有网络行为显式且可控**：
  - 导出运行时（Pandoc / Typst / Noto Sans SC）完全随包离线，执行时清空环境并配置死代理，绝对零联网；
  - 更新检查默认关闭，即便手动点击也仅匿名请求公开的 GitHub Releases API，绝不携带令牌、Cookie 或文件路径；
  - 远端同步（S3 / WebDAV / GitHub / 飞书）仅在你显式启用对应官方插件并完成授权后按需发往你指定的目标服务；
  - 外部沙箱插件的敏感密钥由宿主经 <code v-pre>{{secret:name}}</code> 代理注入，高危权限须经 `DecisionCard` + `450 ms` `SettleGuard` 明确审批。
