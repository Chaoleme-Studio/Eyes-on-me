<script setup lang="ts">
import {
  BarChart3,
  ChevronDown,
  ChevronRight,
  CirclePause,
  CirclePlay,
  ExternalLink,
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
import { fetchCurrent, fetchDevices, fetchTimeline, setDeviceRecording } from "../api";
import {
  activityHeadline,
  activityUrl,
  formatDateTime,
  formatDuration,
  isFreshActivity
} from "../lib/activity";
import type { ActivityEvent, DeviceOverview, TimelineItem } from "../types";

const props = defineProps<{
  connection: "connecting" | "live" | "closed";
  nowMs: number;
  refreshToken: number;
}>();

type StatusFilter = "all" | "active" | "idle" | "locked" | "paused" | "offline";

const devices = ref<DeviceOverview[]>([]);
const recentEvents = ref<ActivityEvent[]>([]);
const loading = ref(true);
const error = ref<string | null>(null);
const searchQuery = ref("");
const statusFilter = ref<StatusFilter>("all");
const viewMode = ref<"table" | "grid">("table");
const visibleDevices = ref(40);
const visibleFeed = ref(30);
const expandedDevice = ref<string | null>(null);
const expandedHistory = ref<Record<string, TimelineItem[]>>({});
const expandedLoading = ref<Record<string, boolean>>({});
const busyDevice = ref<string | null>(null);

let hasMounted = false;

function deviceState(item: DeviceOverview): Exclude<StatusFilter, "all"> {
  if (!item.recording.desiredEnabled) return "paused";
  if (!isFreshActivity(item.device, props.nowMs)) return "offline";
  if (item.device.presence === "locked") return "locked";
  if (item.device.presence === "idle") return "idle";
  return "active";
}

function stateLabel(state: Exclude<StatusFilter, "all">) {
  switch (state) {
    case "active": return "活跃";
    case "idle": return "空闲";
    case "locked": return "锁屏";
    case "paused": return "已暂停";
    case "offline": return "离线";
  }
}

function relativeAgo(iso: string) {
  const diffSec = Math.max(0, Math.floor((props.nowMs - new Date(iso).getTime()) / 1000));
  if (diffSec < 60) return `${diffSec} 秒前`;
  if (diffSec < 3600) return `${Math.floor(diffSec / 60)} 分钟前`;
  if (diffSec < 86400) return `${Math.floor(diffSec / 3600)} 小时前`;
  return `${Math.floor(diffSec / 86400)} 天前`;
}

function localDate() {
  const now = new Date();
  return new Date(now.getTime() - now.getTimezoneOffset() * 60_000).toISOString().slice(0, 10);
}

const counts = computed(() => {
  const c = { all: devices.value.length, active: 0, idle: 0, locked: 0, paused: 0, offline: 0 };
  for (const d of devices.value) {
    c[deviceState(d)] += 1;
  }
  return c;
});

const filteredDevices = computed(() => {
  const q = searchQuery.value.trim().toLowerCase();
  const list = devices.value.filter((item) => {
    const st = deviceState(item);
    if (statusFilter.value !== "all" && st !== statusFilter.value) return false;
    if (!q) return true;
    const hay = [
      item.device.deviceId,
      item.device.platform,
      item.device.app.name,
      item.device.windowTitle ?? "",
      item.device.browser?.domain ?? "",
      item.device.browser?.url ?? "",
      item.latestStatus?.statusText ?? ""
    ]
      .join(" ")
      .toLowerCase();
    return hay.includes(q);
  });
  return list.sort((a, b) => {
    const rank = { active: 0, idle: 1, locked: 2, paused: 3, offline: 4 };
    const diff = rank[deviceState(a)] - rank[deviceState(b)];
    if (diff !== 0) return diff;
    return new Date(b.device.ts).getTime() - new Date(a.device.ts).getTime();
  });
});

const shownDevices = computed(() => filteredDevices.value.slice(0, visibleDevices.value));

const filteredFeed = computed(() => {
  const q = searchQuery.value.trim().toLowerCase();
  const list = q
    ? recentEvents.value.filter((ev) =>
        [ev.deviceId, ev.app.name, ev.windowTitle ?? "", ev.browser?.domain ?? "", ev.browser?.url ?? ""]
          .join(" ")
          .toLowerCase()
          .includes(q)
      )
    : recentEvents.value;
  return list.slice(0, visibleFeed.value);
});

async function loadData(force = false) {
  if (!devices.value.length && !recentEvents.value.length) loading.value = true;
  try {
    const [devRes, curRes] = await Promise.all([fetchDevices(force), fetchCurrent(force)]);
    devices.value = devRes.devices;
    recentEvents.value = curRes.recentActivities;
    error.value = null;
  } catch (err) {
    error.value = err instanceof Error ? err.message : String(err);
  } finally {
    loading.value = false;
  }
}

async function toggleExpand(deviceId: string) {
  if (expandedDevice.value === deviceId) {
    expandedDevice.value = null;
    return;
  }
  expandedDevice.value = deviceId;
  expandedLoading.value[deviceId] = true;
  try {
    const res = await fetchTimeline({ date: localDate(), deviceId, limit: 12, offset: 0 });
    expandedHistory.value[deviceId] = res.items;
  } catch (err) {
    error.value = err instanceof Error ? err.message : String(err);
  } finally {
    expandedLoading.value[deviceId] = false;
  }
}

async function toggleRecording(item: DeviceOverview) {
  busyDevice.value = item.device.deviceId;
  try {
    const next = await setDeviceRecording(item.device.deviceId, !item.recording.desiredEnabled);
    item.recording = next;
  } catch (err) {
    error.value = err instanceof Error ? err.message : String(err);
  } finally {
    busyDevice.value = null;
  }
}

onMounted(() => {
  hasMounted = true;
  void loadData();
});
onActivated(() => {
  if (hasMounted) void loadData(true);
});
watch(() => props.refreshToken, () => void loadData(true));
</script>

<template>
  <div class="page-stack">
    <header class="page-heading">
      <div>
        <span class="section-kicker">Live Fleet Monitor</span>
        <h1>实时监控</h1>
        <p>实时查看每台设备正在访问的应用、窗口与网址，展开即可回看最近访问轨迹。</p>
      </div>
      <div class="page-heading__tools">
        <span class="inline-chip">
          <Radio :size="13" />
          {{ props.connection === "live" ? "SSE 实时推送中" : props.connection === "connecting" ? "连接中" : "已断开" }}
        </span>
        <button class="text-button" type="button" @click="loadData(true)">
          <RefreshCw :size="14" />刷新
        </button>
      </div>
    </header>

    <section class="live-status-strip" aria-label="设备状态筛选">
      <button type="button" :class="{ 'is-active': statusFilter === 'all' }" @click="statusFilter = 'all'">
        <span>全部设备</span><strong class="tabular-nums">{{ counts.all }}</strong>
      </button>
      <button type="button" class="is-live" :class="{ 'is-active': statusFilter === 'active' }" @click="statusFilter = 'active'">
        <span><i class="live-dot is-active" />活跃采集中</span><strong class="tabular-nums">{{ counts.active }}</strong>
      </button>
      <button type="button" :class="{ 'is-active': statusFilter === 'idle' }" @click="statusFilter = 'idle'">
        <span><i class="live-dot is-idle" />空闲</span><strong class="tabular-nums">{{ counts.idle }}</strong>
      </button>
      <button type="button" :class="{ 'is-active': statusFilter === 'locked' }" @click="statusFilter = 'locked'">
        <span><i class="live-dot is-locked" />锁屏</span><strong class="tabular-nums">{{ counts.locked }}</strong>
      </button>
      <button type="button" :class="{ 'is-active': statusFilter === 'paused' }" @click="statusFilter = 'paused'">
        <span><i class="live-dot is-paused" />已暂停</span><strong class="tabular-nums">{{ counts.paused }}</strong>
      </button>
      <button type="button" :class="{ 'is-active': statusFilter === 'offline' }" @click="statusFilter = 'offline'">
        <span><i class="live-dot is-offline" />离线</span><strong class="tabular-nums">{{ counts.offline }}</strong>
      </button>
    </section>

    <div class="live-toolbar">
      <div class="activity-search">
        <Search :size="15" />
        <input v-model="searchQuery" type="search" placeholder="搜索设备名、应用、窗口标题或域名 / URL..." />
      </div>
      <div class="range-control">
        <button class="range-control__option" :class="{ 'is-active': viewMode === 'table' }" type="button" @click="viewMode = 'table'">
          <List :size="14" />
        </button>
        <button class="range-control__option" :class="{ 'is-active': viewMode === 'grid' }" type="button" @click="viewMode = 'grid'">
          <LayoutGrid :size="14" />
        </button>
      </div>
    </div>

    <p v-if="error" class="inline-error">{{ error }}</p>
    <div v-if="loading" class="state-view"><span class="spinner" /> 正在同步设备实时状态</div>
    <div v-else-if="!filteredDevices.length" class="state-view">
      <Laptop2 :size="24" />
      <strong>暂无匹配的设备</strong>
      <span>采集端或嵌入式 SDK 上报后，这里会实时显示每台设备的当前画面与历史访问。</span>
    </div>

    <template v-else>
      <section v-if="viewMode === 'table'" class="data-section live-table-section">
        <header class="section-heading">
          <div><span class="section-kicker">Devices</span><h2>设备实时状态</h2></div>
          <span class="tabular-nums">显示 {{ shownDevices.length }} / {{ filteredDevices.length }} 台</span>
        </header>

        <div class="live-table">
          <div class="live-table__head">
            <span />
            <span>设备</span>
            <span>当前应用</span>
            <span>正在访问的窗口 / 网址</span>
            <span>状态</span>
            <span>最近上报</span>
            <span>操作</span>
          </div>

          <template v-for="item in shownDevices" :key="item.device.deviceId">
            <div class="live-table__row" :class="{ 'is-expanded': expandedDevice === item.device.deviceId }">
              <button
                class="live-expand-btn"
                type="button"
                :aria-label="expandedDevice === item.device.deviceId ? '收起历史' : '展开最近访问'"
                @click="toggleExpand(item.device.deviceId)"
              >
                <ChevronDown v-if="expandedDevice === item.device.deviceId" :size="15" />
                <ChevronRight v-else :size="15" />
              </button>

              <div class="live-device-cell">
                <i class="live-dot" :class="`is-${deviceState(item)}`" />
                <div>
                  <strong>{{ item.device.deviceId }}</strong>
                  <small>{{ item.device.platform }}</small>
                </div>
              </div>

              <div class="live-app-cell">
                <strong>{{ item.device.app.name }}</strong>
              </div>

              <div class="live-target-cell">
                <span class="live-target-title">{{ activityHeadline(item.device) }}</span>
                <a
                  v-if="activityUrl(item.device)"
                  class="live-url"
                  :href="activityUrl(item.device)!"
                  target="_blank"
                  rel="noreferrer"
                >
                  <Globe2 :size="11" /> {{ item.device.browser?.domain || activityUrl(item.device) }}
                </a>
              </div>

              <div>
                <span class="state-badge" :class="`is-${deviceState(item)}`">{{ stateLabel(deviceState(item)) }}</span>
              </div>

              <div class="live-time-cell tabular-nums">
                <span>{{ relativeAgo(item.device.ts) }}</span>
              </div>

              <div class="live-actions-cell">
                <RouterLink :to="`/devices/${encodeURIComponent(item.device.deviceId)}`" class="row-action" title="完整历史与截图">
                  <History :size="14" />历史
                </RouterLink>
                <RouterLink :to="`/devices/${encodeURIComponent(item.device.deviceId)}/analysis`" class="row-action" title="单设备分析">
                  <BarChart3 :size="14" />
                </RouterLink>
                <button
                  class="row-action"
                  type="button"
                  :disabled="busyDevice === item.device.deviceId"
                  :title="item.recording.desiredEnabled ? '暂停采集' : '恢复采集'"
                  @click="toggleRecording(item)"
                >
                  <CirclePause v-if="item.recording.desiredEnabled" :size="14" />
                  <CirclePlay v-else :size="14" />
                </button>
              </div>
            </div>

            <div v-if="expandedDevice === item.device.deviceId" class="live-drawer-row">
              <div v-if="expandedLoading[item.device.deviceId]" class="empty-inline">正在加载最近访问...</div>
              <div v-else-if="!(expandedHistory[item.device.deviceId]?.length)" class="empty-inline">今日暂无更多记录</div>
              <div v-else class="live-history-list">
                <div v-for="hist in expandedHistory[item.device.deviceId]" :key="hist.activity.eventId" class="live-history-item">
                  <time class="tabular-nums">{{ formatDateTime(hist.activity.ts) }}</time>
                  <span class="inline-chip">{{ hist.activity.app.name }}</span>
                  <span class="live-history-title">{{ activityHeadline(hist.activity) }}</span>
                  <span class="tabular-nums muted">{{ formatDuration(hist.durationMs) }}</span>
                </div>
                <RouterLink class="live-history-more" :to="`/devices/${encodeURIComponent(item.device.deviceId)}`">
                  查看该设备全部时间线、截图与 OCR <ExternalLink :size="12" />
                </RouterLink>
              </div>
            </div>
          </template>
        </div>

        <div v-if="filteredDevices.length > shownDevices.length" class="load-more-row">
          <button class="text-button" type="button" @click="visibleDevices += 40">
            加载更多设备（剩余 {{ filteredDevices.length - shownDevices.length }} 台）
          </button>
        </div>
      </section>

      <section v-else class="live-card-grid">
        <article v-for="item in shownDevices" :key="item.device.deviceId" class="data-section live-device-card">
          <div class="live-device-card__head">
            <div class="live-device-cell">
              <i class="live-dot" :class="`is-${deviceState(item)}`" />
              <div>
                <strong>{{ item.device.deviceId }}</strong>
                <small>{{ item.device.platform }} · {{ relativeAgo(item.device.ts) }}</small>
              </div>
            </div>
            <span class="state-badge" :class="`is-${deviceState(item)}`">{{ stateLabel(deviceState(item)) }}</span>
          </div>
          <div class="live-device-card__body">
            <small>{{ item.device.app.name }}</small>
            <strong>{{ activityHeadline(item.device) }}</strong>
            <span v-if="item.device.browser?.domain" class="live-url">
              <Globe2 :size="11" /> {{ item.device.browser.domain }}
            </span>
          </div>
          <div class="live-device-card__foot">
            <RouterLink :to="`/devices/${encodeURIComponent(item.device.deviceId)}`" class="text-button">
              <History :size="13" />历史轨迹
            </RouterLink>
            <RouterLink :to="`/devices/${encodeURIComponent(item.device.deviceId)}/analysis`" class="text-button">
              <BarChart3 :size="13" />分析
            </RouterLink>
          </div>
        </article>
      </section>

      <section class="data-section">
        <header class="section-heading">
          <div><span class="section-kicker">Stream</span><h2>实时抓取动态流</h2></div>
          <span class="tabular-nums">最新 {{ filteredFeed.length }} 条切换记录</span>
        </header>

        <div v-if="!filteredFeed.length" class="empty-inline">暂无实时切换记录</div>
        <div v-else class="live-feed">
          <div v-for="ev in filteredFeed" :key="ev.eventId" class="live-feed-row">
            <time class="tabular-nums">{{ formatDateTime(ev.ts) }}</time>
            <RouterLink class="live-feed-device" :to="`/devices/${encodeURIComponent(ev.deviceId)}`">
              {{ ev.deviceId }}
            </RouterLink>
            <span class="inline-chip">{{ ev.app.name }}</span>
            <span class="live-feed-title">{{ activityHeadline(ev) }}</span>
            <span v-if="ev.browser?.domain" class="live-feed-domain">{{ ev.browser.domain }}</span>
          </div>
        </div>
        <div v-if="recentEvents.length > visibleFeed" class="load-more-row">
          <button class="text-button" type="button" @click="visibleFeed += 30">
            加载更早动态
          </button>
        </div>
      </section>
    </template>
  </div>
</template>
