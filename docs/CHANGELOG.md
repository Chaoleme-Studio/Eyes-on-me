# 变更记录

## 2026-12-23 (`v2.0.2` 实时监控页、多设备性能与 4 平台精简发版)

### 实时监控与 50–100 设备扩展
- 新增顶级侧边栏页面 **`/live` 实时监控**：状态分类筛选（活跃 / 空闲 / 锁屏 / 已暂停 / 离线）、搜索、紧凑表格/卡片双视图、懒分页、行内展开最近访问历史、一键暂停/恢复与跳转完整时间线/截图/分析。
- 跨设备实时抓取流上限由 `20` 提升至 **`200`**。
- 修复 `devices_response` 中的 N+1 查询（新增 `load_all_recording_states` 批量读取）。
- SQLite 补充 `idx_activity_log_ts` 全局时间索引，连接池调至 `8`，`cache_size = -64000`，`temp_store = MEMORY`。
- 修复前端 `isFreshActivity` 默认超时（`35s → 240s`），避免在 60s 心跳与 180s 合并窗口下误判设备离线闪烁。

### Release 矩阵精简
- 按目标平台精简为 4 个构建目标：`windows-amd64`（x86_64）、`darwin-arm64`（Apple Silicon）、`linux-amd64`、`linux-arm64`。

## 2026-12-23 (`v2.0.0` 及后续文档与分析增强)

### 架构与目录整理
- 统一将所有源码收拢至 `src/`（`shared`、`core`、`capture`、`media`、`ffi`、`agent`、`server`、`web`）。
- 整理脚本与文档目录：`_scripts/` → `scripts/`，`image/` → `docs/assets/`，`outputs/` → `docs/architecture/`，`eyes-on-me-launch-post/` → `docs/launch-post/`，`CHANGELOG.md` / `Todo.md` 移入 `docs/`。
- 清理历史 36 MB 膨胀数据库 `DB/`、旧 `_dist/`、空 `client-desktop.spool/` 与 0 字节 `eyes-on-me.db`。

### 动态库 SDK (`eyes-on-me-ffi`)
- 新增一站式 `eyes_agent_*` API：宿主仅需调用 `eyes_agent_create` + `eyes_agent_start` 即可获得采集、隐私过滤、可选截图、离线队列、HTTP 上报与控制拉取。
- 保留 `eyes_collector_*` 纯回调模式与无状态工具函数（`eyes_classify_event_json` 增补语义意图、`eyes_apply_privacy_json`、`eyes_compute_focus_json`、`eyes_redact_text`）。
- 修复 GitHub Actions Release 中多平台 FFI 产物重名覆盖与漏传问题。

### 上游核心能力迁移与新增分析维度
- 迁入 `Work-Review` 纯后端模块：语义意图分类、项目归属规则引擎、专注度与打断源指标、周期复盘缓存、只读 Git 提交采集、单调时钟漂移检测、隐私遮罩几何算法、空闲硬停与尾段回补、增量记忆索引、`VACUUM INTO` 热备份。
- 新增 3 项分析维度：**语义意图分布**（`semanticUsage`）、**作息与节奏摘要**（`rhythmSummary`）、**高频切换路径**（`topTransitions`）。

### 容量治理与前端重设计
- 针对 100 设备规模将默认心跳调整为 `60s`、默认关闭截图，并引入服务端动态下发 `CapturePolicy` 与重复 `activity_sample` 自动合并。
- 安装 `src/web/node_modules`，重设计亮/暗双主题侧边栏控制台，新增专注度圆环、项目/语义/作息/切换路径面板、周月复盘/Git 提交标签页与容量估算。

## 2026-03-27

### 桌面采集端
- 增加 `presence` 状态：`active`、`idle`、`locked`，补充锁屏/空闲检测与混合采集模式。
- 扩展浏览器识别、URL 推断和域名提取能力。

### 服务端、Web 与打包
- SQLite 持久化增加 `presence` 字段，新增浏览器/域名/页面三级聚合与 `today` 本地自然日范围。
- 服务端构建内嵌前端资源，环境变量前缀统一为 `EYES_ON_ME_*`。
