# Eyes on Me

[中文](README.md) | [English](README_EN.md)

基于 Rust 的多设备本地活动时长监控系统与热插拔动态库 SDK（`.dylib` / `.so` / `.dll`）。采集端无界面纯后台运行，所有分析、回放、日报、语义记忆与容量策略都在服务端和 Web 控制台完成。

---

## 1. 界面预览

### 实时监控墙（多设备同一时刻在用什么软件、在看什么窗口、Top 3 应用耗时条与项目标签）

![实时监控墙](docs/assets/Live.png)

### 单机实时详情抽屉（点击卡片滑出当前停留、Top 应用耗时与最近访问轨迹）

![单机实时详情抽屉](docs/assets/LiveDrawer.png)

### 集群概览（多设备 KPI、横向对比排行、集群 24h 活跃分布、分类占比与高频应用/域名耗时）

![集群概览](docs/assets/Home.png)

### 应用时长深度分析（Treemap 应用使用版图、窗口级下钻与浏览器站点统计）

![应用时长深度分析](docs/assets/Analysis.png)

### 集群总报告与日报复盘（集群总结 Markdown / 每日日报 / 周月复盘 / Git）

![集群与日报](docs/assets/Reports.png)

### 规则与备份（100 设备采集策略、项目归属、热备份、增量记忆重建）

![规则与备份](docs/assets/Settings.png)

---

## 2. 目录结构

```text
Eyes_on_me/
├── Cargo.toml                 # Rust Workspace
├── src/
│   ├── shared/                # eyes-on-me-shared：共享 DTO 与接口契约
│   ├── core/                  # eyes-on-me-core：纯领域逻辑（分类/隐私/语义意图/项目/专注度/切换路径/作息/Git/脱敏）
│   ├── capture/               # eyes-on-me-capture：无头采集引擎（macOS/Windows/Linux 原生钩子、空闲/锁屏检测）
│   ├── media/                 # eyes-on-me-media：截图、dHash 去重、OCR、离线队列隔离、HTTP 上报
│   ├── ffi/                   # eyes-on-me-ffi：热插拔 C-ABI 动态库（cdylib）与头文件/示例
│   ├── agent/                 # eyes-on-me-agent：薄守护进程（原 client-desktop）
│   ├── cli/                   # eyes-on-me-cli：独立命令行采集端（常驻终端实时状态、配置文件与离线缓存）
│   ├── server/                # eyes-on-me-server：Axum 服务端 + SQLite + MCP（原 client-server）
│   └── web/                   # Vue 3 + TypeScript + Vite 控制台（亮/暗双主题）
├── scripts/                   # 启动、打包、验收脚本
├── docs/                      # 文档、CHANGELOG、Todo、架构说明与截图资源
└── .github/workflows/         # CI 与跨平台 Release（含 FFI 动态库）
```

---

## 3. 集群监控与统计分析维度

| 维度 | 说明 |
|---|---|
| **实时监控墙 (`/live`)** | 面向 50–100+ 设备的卡片墙大屏：当前访问、实时摘要、Top 3 应用、3 个高信号标签（项目 / 分类 / 域名），支持 **精简 / 标准 / 详尽** 三档密度与紧凑表格切换；点击卡片打开右侧滑出详情抽屉（`←/→` 或 `J/K` 切设备、`Esc` 关闭） |
| **集群概览 (`/`)** | 接入/在线/空闲/异常暂停 KPI、异常与关注清单（离线队列积压、高频切换、低专注分、暂停、失联）、各设备横向对比排行、集群 24h 节奏与高频应用/域名（含覆盖设备数） |
| **集群总报告 (`/reports`)** | 默认首屏展示全集群 Markdown 执行摘要报告（支持 `/api/reports/fleet/export` 导出），并保留每日日报、周/月复盘与 Git 提交标签页 |
| 时长拆解 | 活跃总时长、排程内工作时长、非工作时段、浏览器时长、空闲与锁屏时长 |
| 应用与窗口 | 按应用聚合一级排行，点击抽屉下钻到每个窗口 / 标签页 |
| 浏览器分层 | `浏览器 → 域名 → 页面` 三级停留时长与会话次数 |
| 分类归属 | 内置约 140 个域名 / 70 个应用规则，支持自定义高优先级覆盖 |
| **语义意图分布** | 细分为 `编码开发 / 代码评审 / AI 协作 / 内容撰写 / 资料阅读 / 资料调研 / 会议沟通 / 即时聊天 / 任务规划 / 设计创作 / 休息娱乐` 等 |
| **项目归属** | 按应用/标题/域名/URL 路径/可执行路径（精确/包含/受限正则）聚合投入 |
| **专注度指标** | 综合专注分（0–100）、最长专注段、平均专注段、深度专注段（≥25m）、每小时切换数、主要短时打断源 |
| **作息与节奏摘要** | 峰值活跃小时、日均活跃时长、工作日 vs 周末占比、最早/最晚活跃时刻 |
| **高频切换路径** | `应用 A → 应用 B` 的跨应用跳转 Top N（30 分钟连续窗口） |
| 周期复盘与 Git | 周报/月报缓存与环比变化、按周投入柱状图、本地只读 Git 提交记录 |
| 工作会话与待办 | 连续工作片段聚类、TODO 线索抽取、截图 OCR 与语义/全文记忆检索 |

---

## 4. 自己怎么用（本机开发与自托管）

### 前置依赖
- Rust Stable
- Node.js 20+ 与 `pnpm`
- 可选：`tesseract`（OCR，不需要可设 `EYES_ON_ME_OCR_COMMAND=off`）

### 一键开发启动

```bash
# 1. 安装并构建前端
cd src/web && pnpm install && pnpm build && cd ../..

# 2. 启动服务端（默认 http://127.0.0.1:5010，数据在 DB/eyes-on-me.db）
./scripts/run-server.sh

# 3. 另开终端启动本机采集端（或使用独立 CLI 采集端）
./scripts/run-agent.sh
# 或：
./scripts/run-cli.sh --help   # 支持 --server/--device-id/--save 等参数，默认读写可执行文件旁配置与离线缓存
```

本地前端热更新开发：

```bash
./scripts/run-web-dev.sh   # 默认 http://127.0.0.1:5173，已代理 /api 到 5010
```

### 100 设备容量控制建议
旧版默认每 15 秒写一次重复心跳，单台设备 4 个月就会堆出 36 MB SQLite（72.4% 是重复记录）。现在默认改为：
- 心跳间隔 `60s`（可调 `10–600s`），空闲判定 `300s`，标签页兜底 `30s`
- **默认关闭截图**（如需开启，建议拉长冷却到 `120s+`）
- **服务端自动合并重复心跳**（`coalesceWindowSecs` 默认 `180s`）
- 控制台「规则与备份」页面内置实时 **100 设备 × 8h/天** 容量估算，保存后经 `/api/agent/control/{device_id}` 自动下发到所有端（截图开关与冷却零重启热生效）

### 维护与备份

- 控制台点击「立即热备份」或调用 `POST /api/backup` 执行 SQLite `VACUUM INTO` 热备份并返回 `sha256`
- 控制台或 `POST /api/memory/reindex?mode=incremental` 执行增量记忆索引重建
- 运行隔离验收套件：`bash scripts/test-acceptance.sh`
- 本地打包（含服务端、采集端与 `dist/sdk-<target>/` 动态库包）：`./scripts/package.sh`

---

## 5. 别人怎么用（团队部署与第三方接入）

### 局域网 / 公网部署服务端

```bash
EYES_ON_ME_AGENT_API_TOKEN='至少24位随机字符串-agent-token' \
EYES_ON_ME_DASHBOARD_TOKEN='至少24位随机字符串-dashboard-token' \
EYES_ON_ME_INTEGRATION_TOKEN='至少24位随机字符串-mcp-token' \
EYES_ON_ME_SECURE_COOKIE=1 \
./scripts/run-server-public.sh
```

公网模式强制要求所有 Token ≥ 24 个字符，控制台登录使用 `HttpOnly` + `SameSite=Strict` Cookie；生产环境请放在 HTTPS 反向代理或 VPN 后方。

### 采集端 / 外部服务上报协议

任意客户端只需使用 `Authorization: Bearer <AGENT_API_TOKEN>` 调用以下接口，即可与服务端完整对接（确保每台设备的 `deviceId` 唯一）：

- `POST /api/agent/activity`：上报 `ActivityEvent`
- `POST /api/agent/status`：上报设备状态文本
- `POST /api/agent/diagnostics`：上报权限/隐私规则数/积压数/版本诊断
- `GET /api/agent/control/{device_id}`：拉取启停控制与 `CapturePolicy`
- `POST /api/agent/control/{device_id}`：确认控制修订号
- `POST /api/agent/screenshots/{event_id}`：上传绑定截图（可选）

### MCP 集成

配置 `EYES_ON_ME_INTEGRATION_TOKEN` 后，外部 AI 客户端可通过 `POST /mcp`（Bearer Token）调用时间线、活动分析等只读工具。

---

## 6. DLL / dylib / so 动态库 SDK 怎么用

从 GitHub Releases 下载对应平台/架构的产物：
- Windows：`Eyes_on_me-ffi-windows-amd64.dll`（x86_64）
- macOS：`Eyes_on_me-ffi-darwin-arm64.dylib`（Apple Silicon ARM64）
- Linux：`Eyes_on_me-ffi-linux-{amd64,arm64}.so`（x86_64 / ARM64）
- 头文件与说明：`Eyes_on_me-ffi-eyes_on_me.h`、`Eyes_on_me-ffi-README.md`

### 方式 A：零代码一站式托管模式（推荐）

宿主程序**不用自己写采集、队列或 HTTP 上传**，只需调 2 个 C 函数即可把事件直接送到你的服务端（`callback` 可传 `NULL`）：

```c
#include "eyes_on_me.h"

const char *cfg =
  "{\"serverApiBaseUrl\":\"http://127.0.0.1:5010\","
  "\"apiToken\":\"your-agent-token\","
  "\"deviceId\":\"unique-device-01\","
  "\"agentName\":\"my-host-app\","
  "\"spoolDir\":\"./eyes-on-me.spool\","
  "\"screenshots\":{\"enabled\":false}}";

char *err = NULL;
EyesAgentHandle *agent = eyes_agent_create(cfg, NULL, NULL, &err);
if (!agent) { /* 处理并 eyes_string_free(err) */ }
if (eyes_agent_start(agent, &err) != EYES_OK) { /* 处理并 eyes_string_free(err) */ }

// 退出前优雅停机并刷盘
eyes_agent_stop(agent);
eyes_agent_destroy(agent);
```

Python `ctypes` 完整可运行示例见 [src/ffi/examples/host_demo.py](src/ffi/examples/host_demo.py) 与 [config.example.json](src/ffi/examples/config.example.json)。

### 方式 B：纯回调采集模式（`eyes_collector_*`）

如果宿主希望自己接管存储和传输，可调用 `eyes_collector_create` + `eyes_collector_start` 接收 JSON 回调事件。

### 方式 C：无状态工具函数

- `eyes_classify_event_json(event_json, rules_json)`：返回基础分类与细粒度语义意图
- `eyes_apply_privacy_json(event_json, filters_json)`：执行隐私跳过与匿名化过滤
- `eyes_compute_focus_json(activities_json, start_rfc3339, end_rfc3339)`：计算专注度指标
- `eyes_redact_text(text, extra_terms_json)`：脱敏 API Key / Token / 密钥 / PII

### 集成注意事项

1. **按平台/架构匹配**：不可混用 `.dylib` / `.so` / `.dll` 或 x64 / arm64。
2. **macOS 权限归属宿主**：将 `.dylib` 嵌进其他应用后，辅助功能 / 屏幕录制（TCC）权限需授给**宿主应用**；对外分发需给宿主与动态库签名公证。
3. **关于无感热更新**：不建议在进程内 `dlclose` 替换正在运行的 Rust/ObjC/Tokio 动态库。生产上建议「**规则/策略 JSON 热下发（已内置）+ 壳进程拉起版本化插件目录（校验 SHA256+Ed25519 签名，失败自动回滚）**」。
4. **内存释放**：所有返回 `char*` 的函数（除静态 `eyes_version()` 外）都必须用 `eyes_string_free` 释放。

---

## 7. 常用环境变量

| 变量 | 默认值 | 说明 |
|---|---|---|
| `EYES_ON_ME_HOST` / `EYES_ON_ME_PORT` | `127.0.0.1` / `5010` | 服务端监听地址与端口 |
| `EYES_ON_ME_DATABASE_URL` | `sqlite://DB/eyes-on-me.db` | SQLite 路径 |
| `EYES_ON_ME_MEDIA_DIR` | `DB/media` | 截图存储目录 |
| `EYES_ON_ME_AGENT_API_TOKEN` | `dev-agent-token` | 上报鉴权令牌（公网需 ≥24 位） |
| `EYES_ON_ME_DASHBOARD_TOKEN` | 未设置 | 控制台登录令牌（公网需 ≥24 位） |
| `EYES_ON_ME_INTEGRATION_TOKEN` | 未设置 | MCP 集成令牌（启用需 ≥24 位） |
| `EYES_ON_ME_OCR_COMMAND` | `tesseract` | 设为 `off` 可禁用 OCR |
| `EYES_ON_ME_AI_BASE_URL` / `API_KEY` / `MODEL` | 未设置 | 可选 OpenAI 兼容 AI 润色与向量 |
| `EYES_ON_ME_REMOTE_PROVIDER` | 未设置 | 可选 `webdav` / `s3` 远程截图镜像 |

---

## 8. 许可证

见 [LICENSE](LICENSE)。变更历史见 [docs/CHANGELOG.md](docs/CHANGELOG.md)。
