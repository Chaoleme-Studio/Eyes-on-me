# Eyes on Me

[中文](README.md) | [English](README_EN.md)

A headless, multi-device local activity telemetry system and hot-pluggable C-ABI dynamic library SDK (`.dylib` / `.so` / `.dll`) built in Rust. Capture runs without a GUI; storage, analytics, reports, semantic memory, and fleet capture policy live in the server and web console.

---

## 1. Screenshots

### Live Fleet Monitor Wall (Real-Time Active Software, Window Titles, Top 3 App Duration Bars & Project Tags)

![Live Fleet Monitor Wall](docs/assets/Live.png)

### Slide-Over Live Device Inspector (Current Activity, Top Apps Breakdown & Recent Timeline)

![Slide-Over Live Device Inspector](docs/assets/LiveDrawer.png)

### Fleet Overview (Cluster KPIs, Per-Device Leaderboard, 24h Rhythm & Shared App/Domain Durations)

![Fleet Overview](docs/assets/Home.png)

### Device App-Duration Analytics (Proportional App Usage Treemap, Window Breakdown & Browser Domains)

![Device App-Duration Analytics](docs/assets/Analysis.png)

### Fleet Summary Report & Reviews (Executive Markdown / Daily / Period / Git)

![Reports](docs/assets/Reports.png)

### Rules & Backup (Fleet Policy, Projects, Hot Backup, Incremental Reindex)

![Settings](docs/assets/Settings.png)

---

## 2. Repository Layout

```text
Eyes_on_me/
├── Cargo.toml                 # Rust workspace
├── src/
│   ├── shared/                # eyes-on-me-shared: wire DTOs and contracts
│   ├── core/                  # eyes-on-me-core: pure domain logic (privacy, semantic, focus, insights, projects, git)
│   ├── capture/               # eyes-on-me-capture: headless OS watcher (macOS/Windows/Linux)
│   ├── media/                 # eyes-on-me-media: screenshots, dHash, OCR, durable spool, HTTP transport
│   ├── ffi/                   # eyes-on-me-ffi: drop-in C-ABI cdylib, header, examples
│   ├── agent/                 # eyes-on-me-agent: thin headless daemon (formerly client-desktop)
│   ├── cli/                   # eyes-on-me-cli: standalone CLI collector (live terminal status, config file, durable spool)
│   ├── server/                # eyes-on-me-server: Axum server + SQLite + MCP (formerly client-server)
│   └── web/                   # Vue 3 + TypeScript + Vite console (light/dark themes)
├── scripts/                   # Dev, packaging, and isolated acceptance scripts
├── docs/                      # Docs, CHANGELOG, Todo, architecture specs, screenshots
└── .github/workflows/         # CI and multi-platform Release (including FFI SDK)
```

---

## 3. Fleet Monitoring & Analytics Dimensions

- **Live Fleet Monitor Wall (`/live`)**: card grid built for 50–100+ devices showing current activity, real-time summary, Top 3 apps, and 3 tags (`project / category / domain`), with **Compact / Standard / Detailed** density modes, table toggle, and a right-side Slide-Over Inspector Drawer (`J`/`K`/`←`/`→` stepping, `Esc` to close).
- **Fleet Overview (`/`)**: cluster KPIs, anomaly watchlist (spool backlog, high switching, low focus, paused, offline), per-device comparison leaderboard, cluster 24h rhythm, and shared apps/domains with device reach counts.
- **Fleet Summary Report (`/reports`)**: default executive Markdown report across the entire fleet (`/api/reports/fleet`, `/api/reports/fleet/export`), alongside daily reports, weekly/monthly reviews, and read-only Git commits.
- **Time breakdown**: total active, scheduled work hours, after-hours, browser, idle, and locked durations.
- **Apps & windows**: app-level totals with drill-down drawers per window/tab.
- **Browser hierarchy**: `browser -> domain -> page` durations and session counts.
- **Categories & rules**: ~140 built-in domains / ~70 apps, overridden by user rules.
- **Semantic intent breakdown**: `coding`, `code_review`, `ai_collab`, `writing`, `reading`, `research`, `meeting`, `chat`, `planning`, `design`, `audio`, `video`, `entertainment`.
- **Project attribution**: equals/contains/bounded-regex rules over app, title, domain, URL path, and executable path.
- **Focus metrics**: focus score (0–100), longest/average focus, deep focus blocks (≥25m), switches/hour, top short interrupters.
- **Daily rhythm summary**: peak hour, active days, average daily duration, weekday vs weekend split, first/last local active times.
- **Top transition paths**: most frequent cross-app switch pairs (`App A -> App B`) within a 30-minute window.
- **Period reviews & Git**: cached weekly/monthly reviews with deltas and read-only local Git commits.

---

## 4. Self-Hosting & Local Use

```bash
# Build frontend
cd src/web && pnpm install && pnpm build && cd ../..

# Start server (default http://127.0.0.1:5010, DB/eyes-on-me.db)
./scripts/run-server.sh

# Start local agent in another terminal (or use the standalone CLI collector)
./scripts/run-agent.sh
# or:
./scripts/run-cli.sh --help   # supports --server/--device-id/--save, config file, and durable spool
```

For Vite hot reload: `./scripts/run-web-dev.sh` (`http://127.0.0.1:5173`).

### Scaling to 100+ Devices

- Default heartbeat is `60s` (configurable `10–600s`), idle timeout `300s`, screenshots **disabled by default**.
- Duplicate consecutive `activity_sample` events are coalesced on ingest within `coalesceWindowSecs` (default `180s`).
- Edit **Fleet Policy** under Settings to push live policy updates via `/api/agent/control/{device_id}` with a built-in 100-device daily storage estimator.
- Hot backup via `POST /api/backup` (`VACUUM INTO` + SHA256), incremental memory reindex via `POST /api/memory/reindex?mode=incremental`.
- Run isolated end-to-end checks: `bash scripts/test-acceptance.sh`.

---

## 5. External Teams & Custom Clients

```bash
EYES_ON_ME_AGENT_API_TOKEN='long-random-token-24-plus-chars' \
EYES_ON_ME_DASHBOARD_TOKEN='long-random-token-24-plus-chars' \
EYES_ON_ME_INTEGRATION_TOKEN='long-random-token-24-plus-chars' \
EYES_ON_ME_SECURE_COOKIE=1 \
./scripts/run-server-public.sh
```

Agent HTTP contract (`Authorization: Bearer <AGENT_API_TOKEN>`, unique `deviceId` per device):
`POST /api/agent/activity`, `POST /api/agent/status`, `POST /api/agent/diagnostics`, `GET/POST /api/agent/control/{device_id}`, `POST /api/agent/screenshots/{event_id}`.

---

## 6. Using the Drop-In Dynamic Library SDK (`eyes-on-me-ffi`)

Download the matching asset from GitHub Releases:
`Eyes_on_me-ffi-windows-amd64.dll`, `Eyes_on_me-ffi-darwin-arm64.dylib`, `Eyes_on_me-ffi-linux-{amd64,arm64}.so`, plus `Eyes_on_me-ffi-eyes_on_me.h`.

Host apps only need two calls for turnkey capture + privacy + offline spool + HTTP upload (no callback required):

```c
EyesAgentHandle *agent = eyes_agent_create(config_json, NULL, NULL, &err);
eyes_agent_start(agent, &err);
/* ... */
eyes_agent_stop(agent);
eyes_agent_destroy(agent);
```

See [src/ffi/examples/host_demo.py](src/ffi/examples/host_demo.py) and [src/ffi/README.md](src/ffi/README.md). Lower-level `eyes_collector_*` and stateless helpers (`eyes_classify_event_json`, `eyes_apply_privacy_json`, `eyes_compute_focus_json`, `eyes_redact_text`) are exported in the same library.

Notes: match OS & CPU architecture; on macOS, TCC permissions attach to the **host application**; free returned strings via `eyes_string_free`; prefer hot JSON policy updates + a versioned supervisor/plugin slot over in-process `dlclose` hot-swapping.

---

## 7. License

See [LICENSE](LICENSE) and [docs/CHANGELOG.md](docs/CHANGELOG.md).
