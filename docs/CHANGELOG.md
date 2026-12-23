# 变更记录

## 2026-12-23 (`v2.1.1` 纯白与标准蓝主题重绘)

### 视觉配色统一
- 对齐 `ChatInsight` 与 `pubflow-Pro` 的简洁浅色 SaaS 视觉体系：侧栏、卡片与主工作区统一为纯白 + 浅灰（`#ffffff` / `#f6f7f9` / `#0f172a`），主强调色统一为标准钴蓝（`#2563eb` / `#1d4ed8` / `#eff6ff`），深色模式同步切换为深石板蓝灰。
- 彻底移除默认内置分类、图表调色板与树图中的暗绿色（`#059669` / `#17795e`），绿色（`#16a34a`）仅保留给「在线 / 活跃」状态指示点与状态徽章。
- 重新拍摄并更新全部 4 张控制台截图（`Live.png`、`Home.png`、`Reports.png`、`Settings.png`）。

## 2026-12-23 (`v2.1.0` 集群式实时监控墙、右侧详情抽屉与总报告重构)

### 面向多设备集群的架构与界面升级
- **实时监控墙 (`/live`) 彻底重构**：移除行内手风琴展开，改为面向 50–100+ 设备的监控大屏卡片墙，每张卡片展示当前访问、实时摘要、Top 3 应用占比与 3 个标签（项目 / 分类 / 域名）；支持 **精简 / 标准 / 详尽** 三档信息密度切换（持久化至 `localStorage`）、7 态筛选（含异常）、多种排序及紧凑表格视图。
- **右侧滑出详情抽屉 (`DeviceMonitorDrawer`)**：点击任意卡片或表格行滑出，聚合当前访问 Hero、健康告警、核心指标、Top 应用进度条、标签、最新截图预览与最近访问记录，支持 `←/→`/`J`/`K` 连续巡检与 `Esc` 关闭、快捷暂停/恢复采集与 CSV 导出。
- **集群概览 (`/`) 与集群总报告 (`/reports`)**：侧边栏重组为「监控中心 / 报告与策略 / 个人工具」，首页升级为集群 KPI + 异常与关注清单 + 各设备横向对比排行 + 高频应用/域名覆盖设备数；日报页默认首屏新增「集群总报告」标签页及 Markdown 导出。
- **设备详情页 (`/devices/:deviceId`) 视觉修复**：重排全宽「当前访问」Hero 与 4 列 KPI 条，修复时间线圆点与竖线 4px 偏移、图标换行挤压、重复标题与操作按钮遮挡问题，统一 24 小时制时间戳。

### 后端零 N+1 集群引擎与稳定性修复
- 新增 `GET /api/fleet/live`、`GET /api/reports/fleet`、`GET /api/reports/fleet/export`（`src/server/src/fleet.rs`），通过批量 SQLite 查询与窗口函数一次性汇总全部设备元数据与最新截图，并改为按设备独立计算专注度后加权聚合，避免全局池化失真。
- `AppState` 新增独立 `last_heartbeat_at` 映射与 `upsert_device` 时间戳单调保护，防止重复心跳合并导致误判离线或离线队列重放覆盖最新实时状态。
- 隔离验收脚本 `scripts/test-acceptance.sh` 新增集群接口冒烟检查。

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
