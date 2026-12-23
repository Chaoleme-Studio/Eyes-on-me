<script setup lang="ts">
import {
  AlertTriangle,
  BarChart3,
  CirclePause,
  CirclePlay,
  Globe2,
  History,
  Laptop2,
  LayoutGrid,
  List,
  Radio,
  RefreshCw,
  Search
} from "@lucide/vue";
import { computed, onActivated, onMounted, ref, watch } from "vue";
import { RouterLink } from "vue-router";
import { fetchFleetLive, setDeviceRecording } from "../api";
import DeviceMonitorDrawer from "../components/DeviceMonitorDrawer.vue";
import { activityHeadline, activityUrl, formatDuration, formatDurationLong } from "../lib/activity";
import type { AnalysisRange, FleetDeviceLive, FleetLiveResponse } from "../types";

const props = defineProps<{
  connection: "connecting" | "live" | "closed";
  nowMs: number;
  refreshToken: number;
}>();

type StatusFilter = "all" | "online" | "idle" | "locked" | "paused" | "offline" | "anomaly";
type Density = "compact" | "standard" | "detailed";
type SortMode = "anomaly" | "recent" | "active" | "name";

const fleet = ref<FleetLiveResponse | null>(null);
const loading = ref(true);
const error = ref<string | null>(null);
const searchQuery = ref("");
const statusFilter = ref<StatusFilter>("all");
const sortMode = ref<SortMode>("anomaly");
const selectedRange = ref<AnalysisRange>("today");
const viewMode = ref<"wall" | "table">("wall");
const density = ref<Density>(loadSavedDensity());
const selectedDeviceId = ref<string | null>(null);
const busyDevice = ref<string | null>(null);
const visibleCount = ref(60);

let hasMounted = false;

function loadSavedDensity(): Density {
  try {
    const v = localStorage.getItem("eom-wall-density");
    if (v === "compact" || v === "standard" || v === "detailed") return v;
  } catch {
    // ignore storage errors
  }
  return "standard";
}

function setDensity(next: Density) {
  density.value = next;
  try {
    localStorage.setItem("eom-wall-density", next);
  } catch {
    // ignore
  }
}

function stateKey(d: FleetDeviceLive) {
  return !d.recording.desiredEnabled ? "paused" : d.onlineState;
}

function stateLabel(d: FleetDeviceLive) {
  if (!d.recording.desiredEnabled) return "已暂停";
  switch (d.onlineState) {
    case "online": return "活跃";
    case "idle": return "空闲";
    case "locked": return "锁屏";
    default: return "离线";
  }
}

function relativeAgo(iso: string) {
  const sec = Math.max(0, Math.floor((props.nowMs - new Date(iso).getTime()) / 1000));
  if (sec < 60) return `${sec}s 前`;
  if (sec < 3600) return `${Math.floor(sec / 60)}m 前`;
  if (sec < 86400) return `${Math.floor(sec / 3600)}h 前`;
  return `${Math.floor(sec / 86400)}d 前`;
}

function fmtTime24(iso: string) {
  return new Date(iso).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hour12: false });
}

const summary = computed(() =>
  fleet.value?.summary ?? {
    totalDevices: 0,
    onlineCount: 0,
    idleCount: 0,
    lockedCount: 0,
    pausedCount: 0,
    offlineCount: 0,
    anomalyCount: 0,
    totalTrackedMs: 0
  }
);

const filteredDevices = computed(() => {
  const q = searchQuery.value.trim().toLowerCase();
  const list = (fleet.value?.devices ?? []).filter((d) => {
    const st = stateKey(d);
    if (statusFilter.value === "anomaly") {
      if (!d.healthAlerts.length) return false;
    } else if (statusFilter.value !== "all" && st !== statusFilter.value) {
      return false;
    }
    if (!q) return true;
    const hay = [
      d.deviceId,
      d.agentName,
      d.platform,
      d.liveSummary,
      d.currentActivity?.app.name ?? "",
      d.currentActivity?.windowTitle ?? "",
      d.currentActivity?.browser?.domain ?? "",
      ...d.topApps.map((a) => a.name),
      ...d.topTags.map((t) => t.label)
    ]
      .join(" ")
      .toLowerCase();
    return hay.includes(q);
  });

  return [...list].sort((a, b) => {
    if (sortMode.value === "name") return a.deviceId.localeCompare(b.deviceId);
    if (sortMode.value === "active") return b.totalTrackedMs - a.totalTrackedMs;
    if (sortMode.value === "recent") {
      return new Date(b.lastSeen).getTime() - new Date(a.lastSeen).getTime();
    }
    // anomaly-first (default): alerts & active issues surface immediately
    const score = (d: FleetDeviceLive) =>
      d.healthAlerts.length * 10 + (d.onlineState === "online" ? 5 : 0);
    return score(b) - score(a) || b.totalTrackedMs - a.totalTrackedMs;
  });
});

const shownDevices = computed(() => filteredDevices.value.slice(0, visibleCount.value));

const selectedIndex = computed(() =>
  selectedDeviceId.value
    ? filteredDevices.value.findIndex((d) => d.deviceId === selectedDeviceId.value)
    : -1
);
const selectedDevice = computed(() =>
  selectedIndex.value >= 0 ? filteredDevices.value[selectedIndex.value] : null
);

async function loadData(showSpinner = false) {
  if (showSpinner || !fleet.value) loading.value = true;
  try {
    fleet.value = await fetchFleetLive(selectedRange.value);
    error.value = null;
  } catch (err) {
    error.value = err instanceof Error ? err.message : String(err);
  } finally {
    loading.value = false;
  }
}

async function toggleRecording(device: FleetDeviceLive) {
  busyDevice.value = device.deviceId;
  try {
    const next = await setDeviceRecording(device.deviceId, !device.recording.desiredEnabled);
    device.recording = next;
    await loadData(false);
  } catch (err) {
    error.value = err instanceof Error ? err.message : String(err);
  } finally {
    busyDevice.value = null;
  }
}

function stepDevice(delta: number) {
  const next = selectedIndex.value + delta;
  if (next >= 0 && next < filteredDevices.value.length) {
    selectedDeviceId.value = filteredDevices.value[next].deviceId;
  }
}

const appPalette = ["#059669", "#2563EB", "#7C3AED", "#D97706"];

onMounted(() => {
  hasMounted = true;
  void loadData(true);
});
onActivated(() => {
  if (hasMounted) void loadData(false);
});
watch(selectedRange, () => void loadData(false));
watch(() => props.refreshToken, () => void loadData(false));
</script>

<template>
  <div class="page-stack wall-page">
    <header class="page-heading">
      <div>
        <span class="section-kicker">Fleet Monitor Wall</span>
        <h1>实时监控墙</h1>
        <p>面向 50–100+ 设备的实时大屏：一眼看清每台设备正在看什么、实时摘要、Top 3 应用与主要标签，点击卡片展开详情。</p>
      </div>
      <div class="page-heading__tools">
        <span class="inline-chip">
          <Radio :size="13" />
          {{ props.connection === "live" ? "实时推送中" : props.connection === "connecting" ? "连接中" : "已断开" }}
        </span>
        <select v-model="selectedRange" class="wall-select" aria-label="统计窗口">
          <option value="3h">最近 3 小时</option>
          <option value="6h">最近 6 小时</option>
          <option value="today">今日</option>
          <option value="1d">最近 24 小时</option>
        </select>
        <button class="text-button" type="button" @click="loadData(false)">
          <RefreshCw :size="14" />刷新
        </button>
      </div>
    </header>

    <section class="live-status-strip is-seven" aria-label="集群状态筛选">
      <button type="button" :class="{ 'is-active': statusFilter === 'all' }" @click="statusFilter = 'all'">
        <span>全部</span><strong class="tabular-nums">{{ summary.totalDevices }}</strong>
      </button>
      <button type="button" :class="{ 'is-active': statusFilter === 'online' }" @click="statusFilter = 'online'">
        <span><i class="live-dot is-online" />活跃</span><strong class="tabular-nums">{{ summary.onlineCount }}</strong>
      </button>
      <button type="button" :class="{ 'is-active': statusFilter === 'idle' }" @click="statusFilter = 'idle'">
        <span><i class="live-dot is-idle" />空闲</span><strong class="tabular-nums">{{ summary.idleCount }}</strong>
      </button>
      <button type="button" :class="{ 'is-active': statusFilter === 'locked' }" @click="statusFilter = 'locked'">
        <span><i class="live-dot is-locked" />锁屏</span><strong class="tabular-nums">{{ summary.lockedCount }}</strong>
      </button>
      <button type="button" :class="{ 'is-active': statusFilter === 'paused' }" @click="statusFilter = 'paused'">
        <span><i class="live-dot is-paused" />已暂停</span><strong class="tabular-nums">{{ summary.pausedCount }}</strong>
      </button>
      <button type="button" :class="{ 'is-active': statusFilter === 'offline' }" @click="statusFilter = 'offline'">
        <span><i class="live-dot is-offline" />离线</span><strong class="tabular-nums">{{ summary.offlineCount }}</strong>
      </button>
      <button type="button" class="is-anomaly-pill" :class="{ 'is-active': statusFilter === 'anomaly' }" @click="statusFilter = 'anomaly'">
        <span><AlertTriangle :size="13" />异常</span><strong class="tabular-nums">{{ summary.anomalyCount }}</strong>
      </button>
    </section>

    <div class="live-toolbar">
      <div class="activity-search">
        <Search :size="15" />
        <input v-model="searchQuery" type="search" placeholder="搜索设备、应用、窗口标题、域名或标签..." />
      </div>

      <div class="wall-controls">
        <select v-model="sortMode" class="wall-select" aria-label="排序方式">
          <option value="anomaly">异常/活跃优先</option>
          <option value="recent">最近上报</option>
          <option value="active">今日活跃最高</option>
          <option value="name">设备名排序</option>
        </select>

        <div v-if="viewMode === 'wall'" class="range-control" role="tablist" aria-label="卡片信息密度">
          <button class="range-control__option" :class="{ 'is-active': density === 'compact' }" type="button" @click="setDensity('compact')">精简</button>
          <button class="range-control__option" :class="{ 'is-active': density === 'standard' }" type="button" @click="setDensity('standard')">标准</button>
          <button class="range-control__option" :class="{ 'is-active': density === 'detailed' }" type="button" @click="setDensity('detailed')">详尽</button>
        </div>

        <div class="range-control" role="tablist" aria-label="视图切换">
          <button class="range-control__option" :class="{ 'is-active': viewMode === 'wall' }" type="button" title="监控墙卡片" @click="viewMode = 'wall'">
            <LayoutGrid :size="14" />
          </button>
          <button class="range-control__option" :class="{ 'is-active': viewMode === 'table' }" type="button" title="紧凑表格" @click="viewMode = 'table'">
            <List :size="14" />
          </button>
        </div>
      </div>
    </div>

    <p v-if="error" class="inline-error">{{ error }}</p>
    <div v-if="loading" class="state-view"><span class="spinner" /> 正在同步集群实时状态</div>
    <div v-else-if="!filteredDevices.length" class="state-view">
      <Laptop2 :size="24" />
      <strong>暂无匹配设备</strong>
      <span>采集端或嵌入式 SDK 上报后，此处会实时显示全部监控卡片。</span>
    </div>

    <!-- Monitor Wall Card Grid (Default) -->
    <template v-else-if="viewMode === 'wall'">
      <section class="monitor-wall" :class="`is-${density}`" aria-label="设备实时监控卡片">
        <article
          v-for="device in shownDevices"
          :key="device.deviceId"
          class="wall-card"
          :class="[`is-${stateKey(device)}`, { 'is-selected': selectedDeviceId === device.deviceId }]"
          tabindex="0"
          role="button"
          :aria-pressed="selectedDeviceId === device.deviceId"
          @click="selectedDeviceId = device.deviceId"
          @keydown.enter.prevent="selectedDeviceId = device.deviceId"
          @keydown.space.prevent="selectedDeviceId = device.deviceId"
        >
          <!-- Card Header -->
          <header class="wall-card__head">
            <div class="wall-card__id">
              <i class="live-dot" :class="`is-${stateKey(device)}`" />
              <strong>{{ device.deviceId }}</strong>
              <AlertTriangle v-if="device.healthAlerts.length && stateKey(device) !== 'paused'" :size="13" class="wall-warn-icon" />
            </div>
            <div class="wall-card__meta">
              <span class="state-badge" :class="`is-${stateKey(device)}`">{{ stateLabel(device) }}</span>
              <time class="tabular-nums">{{ relativeAgo(device.lastSeen) }}</time>
            </div>
          </header>

          <!-- Current Activity -->
          <div class="wall-card__now">
            <span class="wall-card__glyph">
              {{ (device.currentActivity?.app.name || device.deviceId).slice(0, 1).toUpperCase() }}
            </span>
            <div class="wall-card__now-text">
              <strong>{{ device.currentActivity ? activityHeadline(device.currentActivity) : "暂无活动" }}</strong>
              <div v-if="density !== 'compact'" class="wall-card__sub">
                <span>{{ device.currentActivity?.app.name || device.platform }}</span>
                <a
                  v-if="device.currentActivity && activityUrl(device.currentActivity)"
                  class="wall-domain-link"
                  :href="activityUrl(device.currentActivity)!"
                  target="_blank"
                  rel="noreferrer"
                  @click.stop
                >
                  <Globe2 :size="11" />{{ device.currentActivity.browser?.domain || "链接" }}
                </a>
              </div>
            </div>
          </div>

          <!-- Real-time Summary -->
          <p class="wall-card__summary" :class="{ 'is-single': density === 'compact' }">
            {{ device.liveSummary }}
          </p>

          <!-- Optional mini screenshot in Detailed mode -->
          <div v-if="density === 'detailed' && device.latestScreenshot" class="wall-card__shot">
            <img :src="device.latestScreenshot.thumbnailUrl" alt="最新截图" loading="lazy" />
          </div>

          <!-- Top 3 Apps -->
          <div v-if="device.topApps.length" class="wall-card__apps">
            <template v-if="density === 'compact'">
              <div class="wall-app-chips">
                <span v-for="app in device.topApps" :key="app.name" class="wall-app-chip tabular-nums">
                  {{ app.name }} {{ Math.round(app.share * 100) }}%
                </span>
              </div>
            </template>
            <template v-else-if="density === 'standard'">
              <div class="wall-stack-bar" aria-hidden="true">
                <span
                  v-for="(app, idx) in device.topApps"
                  :key="app.name"
                  :style="{ width: `${Math.max(4, app.share * 100)}%`, backgroundColor: appPalette[idx % appPalette.length] }"
                />
              </div>
              <div class="wall-app-legend">
                <span v-for="(app, idx) in device.topApps" :key="app.name" class="tabular-nums">
                  <i :style="{ backgroundColor: appPalette[idx % appPalette.length] }" />
                  <b>{{ app.name }}</b> {{ formatDuration(app.totalTrackedMs) }}
                </span>
              </div>
            </template>
            <template v-else>
              <div class="wall-app-bars">
                <div v-for="(app, idx) in device.topApps" :key="app.name" class="wall-app-bar-row">
                  <span class="wall-app-name">{{ app.name }}</span>
                  <i class="wall-app-track">
                    <span :style="{ width: `${Math.max(4, app.share * 100)}%`, backgroundColor: appPalette[idx % appPalette.length] }" />
                  </i>
                  <strong class="tabular-nums">{{ formatDuration(app.totalTrackedMs) }}</strong>
                  <small class="tabular-nums">{{ Math.round(app.share * 100) }}%</small>
                </div>
              </div>
            </template>
          </div>

          <!-- 3 Tags -->
          <div v-if="device.topTags.length" class="wall-tags">
            <span v-for="tag in device.topTags" :key="`${tag.kind}-${tag.label}`" class="wall-tag">
              <i :style="{ backgroundColor: tag.color }" />
              <strong>{{ tag.label }}</strong>
            </span>
          </div>

          <!-- Detailed mode mini ticker of recent visits -->
          <div v-if="density === 'detailed' && device.recentActivities.length" class="wall-ticker">
            <div v-for="ev in device.recentActivities.slice(0, 3)" :key="ev.eventId" class="wall-ticker__row">
              <time class="tabular-nums">{{ fmtTime24(ev.ts) }}</time>
              <span>{{ ev.appName }} · {{ ev.title }}</span>
            </div>
          </div>

          <!-- Footer -->
          <footer v-if="density !== 'compact'" class="wall-card__foot">
            <div class="wall-card__stats tabular-nums">
              <span>活跃 <b>{{ formatDurationLong(device.totalTrackedMs) }}</b></span>
              <span>切换 <b>{{ device.switchesPerHour }}/h</b></span>
              <span v-if="density === 'detailed'">专注 <b>{{ device.focusScore }}</b></span>
            </div>
            <div class="wall-card__actions" @click.stop>
              <button
                class="wall-mini-btn"
                type="button"
                :disabled="busyDevice === device.deviceId"
                :title="device.recording.desiredEnabled ? '暂停采集' : '恢复采集'"
                @click="toggleRecording(device)"
              >
                <CirclePause v-if="device.recording.desiredEnabled" :size="13" />
                <CirclePlay v-else :size="13" />
              </button>
              <RouterLink class="wall-mini-btn" :to="`/devices/${encodeURIComponent(device.deviceId)}`" title="完整时间线">
                <History :size="13" />
              </RouterLink>
              <RouterLink class="wall-mini-btn" :to="`/devices/${encodeURIComponent(device.deviceId)}/analysis`" title="设备分析">
                <BarChart3 :size="13" />
              </RouterLink>
            </div>
          </footer>
        </article>
      </section>

      <div v-if="filteredDevices.length > shownDevices.length" class="load-more-row">
        <button class="text-button" type="button" @click="visibleCount += 60">
          加载更多设备（剩余 {{ filteredDevices.length - shownDevices.length }} 台）
        </button>
      </div>
    </template>

    <!-- Secondary Bulk Table View (Row click opens the same Slide-Over Inspector) -->
    <section v-else class="data-section">
      <header class="section-heading">
        <div><span class="section-kicker">Fleet Table</span><h2>设备列表</h2></div>
        <span class="tabular-nums">显示 {{ shownDevices.length }} / {{ filteredDevices.length }} 台</span>
      </header>
      <div class="live-table is-clean">
        <div class="live-table__head">
          <span>设备</span>
          <span>当前访问</span>
          <span>实时摘要</span>
          <span>今日活跃</span>
          <span>状态</span>
          <span>上报</span>
        </div>
        <button
          v-for="device in shownDevices"
          :key="device.deviceId"
          type="button"
          class="live-table__row is-clickable"
          @click="selectedDeviceId = device.deviceId"
        >
          <div class="live-device-cell">
            <i class="live-dot" :class="`is-${stateKey(device)}`" />
            <div>
              <strong>{{ device.deviceId }}</strong>
              <small>{{ device.platform }}</small>
            </div>
          </div>
          <div class="live-target-cell">
            <span class="live-target-title">{{ device.currentActivity?.app.name || "—" }} · {{ device.currentActivity ? activityHeadline(device.currentActivity) : "—" }}</span>
          </div>
          <div class="live-target-cell">
            <span class="live-target-title muted">{{ device.liveSummary }}</span>
          </div>
          <strong class="tabular-nums">{{ formatDurationLong(device.totalTrackedMs) }}</strong>
          <span class="state-badge" :class="`is-${stateKey(device)}`">{{ stateLabel(device) }}</span>
          <span class="live-time-cell tabular-nums">{{ relativeAgo(device.lastSeen) }}</span>
        </button>
      </div>
    </section>

    <DeviceMonitorDrawer
      :device="selectedDevice"
      :now-ms="props.nowMs"
      :has-prev="selectedIndex > 0"
      :has-next="selectedIndex >= 0 && selectedIndex < filteredDevices.length - 1"
      :busy="Boolean(selectedDevice && busyDevice === selectedDevice.deviceId)"
      @close="selectedDeviceId = null"
      @prev="stepDevice(-1)"
      @next="stepDevice(1)"
      @toggle-recording="toggleRecording"
    />
  </div>
</template>
