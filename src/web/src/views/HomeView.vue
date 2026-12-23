<script setup lang="ts">
import {
  AppWindow,
  ArrowRight,
  Clock3,
  FolderKanban,
  Gauge,
  Globe2,
  Laptop2,
  Moon,
  TimerReset
} from "@lucide/vue";
import { computed, onActivated, onMounted, ref, watch } from "vue";
import { RouterLink, useRoute, useRouter } from "vue-router";
import { fetchAnalysisOverview, fetchDevices, peekAnalysisOverview, peekDevices } from "../api";
import AppDetailDrawer from "../components/AppDetailDrawer.vue";
import CategoryBreakdown from "../components/CategoryBreakdown.vue";
import DailyTrend from "../components/DailyTrend.vue";
import FocusRing from "../components/FocusRing.vue";
import HourlyActivityChart from "../components/HourlyActivityChart.vue";
import RangeSwitcher from "../components/RangeSwitcher.vue";
import {
  activityHeadline,
  deriveStatusFromActivity,
  formatDateTime,
  formatDurationLong,
  isFreshActivity,
  usageShare
} from "../lib/activity";
import { analysisRangeLabel, normalizeAnalysisRange } from "../lib/analysis-range";
import type {
  AnalysisOverviewResponse,
  AnalysisRange,
  AppUsageBucket,
  DevicesResponse,
  FocusMetrics
} from "../types";

const props = defineProps<{
  connection: "connecting" | "live" | "closed";
  nowMs: number;
  refreshToken: number;
}>();

const route = useRoute();
const router = useRouter();
const selectedRange = computed(() => normalizeAnalysisRange(route.query.range));
const initialAnalysis = peekAnalysisOverview(selectedRange.value);
const initialDevices = peekDevices();
const loading = ref(!initialAnalysis || !initialDevices);
const error = ref<string | null>(null);
const analysis = ref<AnalysisOverviewResponse | null>(initialAnalysis);
const devicesResponse = ref<DevicesResponse | null>(initialDevices);
const selectedApp = ref<AppUsageBucket | null>(null);

const devicesById = computed(
  () => new Map((devicesResponse.value?.devices ?? []).map((item) => [item.device.deviceId, item]))
);
const topApps = computed(() => analysis.value?.topAppUsage ?? []);
const topDomains = computed(() => analysis.value?.topDomainUsage ?? []);
const projectUsage = computed(() =>
  (analysis.value?.projectUsage ?? []).filter((item) => item.totalTrackedMs > 0)
);
const projectTotal = computed(() =>
  projectUsage.value.reduce((sum, item) => sum + item.totalTrackedMs, 0)
);
const focusMetrics = computed<FocusMetrics | null>(() => {
  const fm = analysis.value?.focusMetrics;
  return fm && fm.totalTrackedMs > 0 ? fm : null;
});
const semanticPalette: Record<string, string> = {
  coding: "#059669",
  code_review: "#0d9488",
  ai_collab: "#7c3aed",
  writing: "#d97706",
  reading: "#2563eb",
  research: "#4f46e5",
  meeting: "#e11d48",
  chat: "#f43f5e",
  planning: "#ca8a04",
  design: "#9333ea",
  audio: "#db2777",
  video: "#ec4899",
  entertainment: "#f97316",
  other: "#64748b"
};
const semanticUsage = computed(() =>
  (analysis.value?.semanticUsage ?? []).filter((item) => item.totalTrackedMs > 0)
);
const semanticTotal = computed(() =>
  semanticUsage.value.reduce((sum, item) => sum + item.totalTrackedMs, 0)
);
const topTransitions = computed(() => analysis.value?.topTransitions ?? []);
const rhythmSummary = computed(() => {
  const r = analysis.value?.rhythmSummary;
  return r && r.activeDays > 0 ? r : null;
});
const isEmpty = computed(() => !analysis.value || analysis.value.totalTrackedMs === 0);
const deviceRows = computed(() =>
  (analysis.value?.devices ?? []).map((item) => {
    const overview = devicesById.value.get(item.deviceId);
    return {
      ...item,
      recording: overview?.recording ?? null,
      headline: overview?.device ? activityHeadline(overview.device) : item.currentLabel,
      statusText:
        overview?.recording && !overview.recording.desiredEnabled
          ? "采集已暂停"
          : overview?.device
            ? deriveStatusFromActivity(overview.device)
            : `正在使用 ${item.currentLabel}`,
      fresh:
        overview?.recording?.desiredEnabled !== false && overview?.device
          ? isFreshActivity(overview.device, props.nowMs)
          : false,
      appName: overview?.device.app.name ?? "暂无应用"
    };
  })
);

let hasMounted = false;

async function loadData(force = false) {
  loading.value = !analysis.value || !devicesResponse.value;
  try {
    const [nextAnalysis, nextDevices] = await Promise.all([
      fetchAnalysisOverview(selectedRange.value, force),
      fetchDevices(force)
    ]);
    analysis.value = nextAnalysis;
    devicesResponse.value = nextDevices;
    error.value = null;
  } catch (err) {
    error.value = err instanceof Error ? err.message : String(err);
  } finally {
    loading.value = false;
  }
}

async function updateRange(range: AnalysisRange) {
  if (range !== selectedRange.value) {
    await router.replace({ query: { ...route.query, range } });
  }
}

onMounted(() => {
  hasMounted = true;
  if (loading.value) void loadData();
});
onActivated(() => {
  if (hasMounted) void loadData(true);
});
watch(selectedRange, () => {
  analysis.value = peekAnalysisOverview(selectedRange.value);
  void loadData();
});
watch(() => props.refreshToken, () => void loadData(true));
</script>

<template>
  <div class="page-stack">
    <header class="page-heading">
      <div>
        <span class="section-kicker">Overview</span>
        <h1>活动概览</h1>
        <p v-if="analysis">{{ analysisRangeLabel(selectedRange) }} · 更新于 {{ formatDateTime(analysis.generatedAt) }}</p>
      </div>
      <RangeSwitcher :model-value="selectedRange" @update:model-value="updateRange" />
    </header>

    <div v-if="loading" class="state-view"><span class="spinner" /> 正在整理活动数据</div>
    <div v-else-if="error" class="state-view is-error">{{ error }}</div>
    <div v-else-if="isEmpty" class="state-view">
      <Clock3 :size="24" />
      <strong>这个时间范围还没有活动</strong>
      <span>桌面端 Agent 或嵌入式 SDK 开始上报后，这里会自动呈现统计。</span>
    </div>

    <template v-else-if="analysis">
      <section class="metric-grid" aria-label="核心统计">
        <article class="metric-card is-primary">
          <span><Clock3 :size="15" /> 活跃时长</span>
          <strong class="tabular-nums">{{ formatDurationLong(analysis.totalTrackedMs) }}</strong>
          <small>{{ analysis.deviceCount }} 台设备参与统计</small>
        </article>
        <article class="metric-card">
          <span><TimerReset :size="15" /> 工作时段</span>
          <strong class="tabular-nums">{{ formatDurationLong(analysis.workTrackedMs) }}</strong>
          <small>{{ usageShare(analysis.totalTrackedMs, analysis.workTrackedMs).toFixed(0) }}% 符合排程</small>
        </article>
        <article class="metric-card">
          <span><Globe2 :size="15" /> 浏览器</span>
          <strong class="tabular-nums">{{ formatDurationLong(analysis.browserTrackedMs) }}</strong>
          <small>{{ analysis.topDomainUsage.length }} 个主要域名</small>
        </article>
        <article class="metric-card">
          <span><Moon :size="15" /> 非工作时段</span>
          <strong class="tabular-nums">{{ formatDurationLong(analysis.afterHoursTrackedMs) }}</strong>
          <small>空闲 {{ formatDurationLong(analysis.idleTrackedMs) }}</small>
        </article>
        <article class="metric-card">
          <span><AppWindow :size="15" /> 活跃应用</span>
          <strong class="tabular-nums">{{ analysis.appCount }}</strong>
          <small>{{ analysis.topAppUsage.reduce((sum, item) => sum + item.windows.length, 0) }} 个窗口 / 标签页</small>
        </article>
      </section>

      <section v-if="focusMetrics || projectUsage.length" class="dashboard-grid insight-grid">
        <article v-if="focusMetrics" class="data-section">
          <header class="section-heading">
            <div><span class="section-kicker">Focus</span><h2>专注度分析</h2></div>
            <span class="inline-chip"><Gauge :size="13" /> {{ focusMetrics.contextSwitches }} 次切换</span>
          </header>
          <FocusRing :metrics="focusMetrics" />
        </article>

        <article v-if="projectUsage.length" class="data-section">
          <header class="section-heading">
            <div><span class="section-kicker">Projects</span><h2>项目归属分布</h2></div>
            <span class="inline-chip"><FolderKanban :size="13" /> {{ projectUsage.length }} 项</span>
          </header>
          <div class="category-breakdown">
            <div class="category-breakdown__bar" aria-hidden="true">
              <span
                v-for="project in projectUsage"
                :key="project.key"
                :style="{
                  width: `${usageShare(projectTotal, project.totalTrackedMs)}%`,
                  backgroundColor: project.color
                }"
              />
            </div>
            <div class="category-breakdown__list">
              <div v-for="project in projectUsage.slice(0, 6)" :key="project.key" class="category-breakdown__row">
                <span class="category-breakdown__name">
                  <i :style="{ backgroundColor: project.color }" />
                  {{ project.name }}
                </span>
                <span class="tabular-nums">{{ formatDurationLong(project.totalTrackedMs) }}</span>
                <strong class="tabular-nums">{{ usageShare(projectTotal, project.totalTrackedMs).toFixed(0) }}%</strong>
              </div>
            </div>
          </div>
        </article>
      </section>

      <section v-if="semanticUsage.length || rhythmSummary || topTransitions.length" class="analytics-trio">
        <article v-if="semanticUsage.length" class="data-section">
          <header class="section-heading">
            <div><span class="section-kicker">Intent</span><h2>语义意图分布</h2></div>
            <span>{{ semanticUsage.length }} 类</span>
          </header>
          <div class="category-breakdown">
            <div class="category-breakdown__bar" aria-hidden="true">
              <span
                v-for="item in semanticUsage"
                :key="item.key"
                :style="{
                  width: `${usageShare(semanticTotal, item.totalTrackedMs)}%`,
                  backgroundColor: semanticPalette[item.key] || semanticPalette.other
                }"
              />
            </div>
            <div class="category-breakdown__list">
              <div v-for="item in semanticUsage.slice(0, 6)" :key="item.key" class="category-breakdown__row">
                <span class="category-breakdown__name">
                  <i :style="{ backgroundColor: semanticPalette[item.key] || semanticPalette.other }" />
                  {{ item.label }}
                </span>
                <span class="tabular-nums">{{ formatDurationLong(item.totalTrackedMs) }}</span>
                <strong class="tabular-nums">{{ usageShare(semanticTotal, item.totalTrackedMs).toFixed(0) }}%</strong>
              </div>
            </div>
          </div>
        </article>

        <article v-if="rhythmSummary" class="data-section">
          <header class="section-heading">
            <div><span class="section-kicker">Schedule</span><h2>作息与节奏摘要</h2></div>
            <span>{{ rhythmSummary.activeDays }} 天活跃</span>
          </header>
          <div class="rhythm-grid">
            <div>
              <small>峰值时段</small>
              <strong class="tabular-nums">{{ rhythmSummary.peakHour != null ? `${String(rhythmSummary.peakHour).padStart(2, '0')}:00` : '—' }}</strong>
              <span class="tabular-nums">{{ formatDurationLong(rhythmSummary.peakHourMs) }}</span>
            </div>
            <div>
              <small>日均活跃</small>
              <strong class="tabular-nums">{{ formatDurationLong(rhythmSummary.avgDailyMs) }}</strong>
              <span>{{ rhythmSummary.firstActiveLocal || '—' }} – {{ rhythmSummary.lastActiveLocal || '—' }}</span>
            </div>
            <div>
              <small>工作日</small>
              <strong class="tabular-nums">{{ formatDurationLong(rhythmSummary.weekdayMs) }}</strong>
              <span class="tabular-nums">{{ usageShare(rhythmSummary.weekdayMs + rhythmSummary.weekendMs, rhythmSummary.weekdayMs).toFixed(0) }}%</span>
            </div>
            <div>
              <small>周末</small>
              <strong class="tabular-nums">{{ formatDurationLong(rhythmSummary.weekendMs) }}</strong>
              <span class="tabular-nums">{{ usageShare(rhythmSummary.weekdayMs + rhythmSummary.weekendMs, rhythmSummary.weekendMs).toFixed(0) }}%</span>
            </div>
          </div>
        </article>

        <article v-if="topTransitions.length" class="data-section">
          <header class="section-heading">
            <div><span class="section-kicker">Flow</span><h2>高频切换路径</h2></div>
            <span>Top {{ Math.min(6, topTransitions.length) }}</span>
          </header>
          <div class="transition-list">
            <div v-for="edge in topTransitions.slice(0, 6)" :key="`${edge.fromApp}->${edge.toApp}`" class="transition-row">
              <span class="transition-pair">
                <strong>{{ edge.fromApp }}</strong>
                <ArrowRight :size="13" />
                <strong>{{ edge.toApp }}</strong>
              </span>
              <span class="inline-chip tabular-nums">{{ edge.count }} 次</span>
            </div>
          </div>
        </article>
      </section>

      <section class="dashboard-grid">
        <article class="data-section is-wide">
          <header class="section-heading">
            <div><span class="section-kicker">Rhythm</span><h2>24 小时活动分布</h2></div>
            <span>本地时间</span>
          </header>
          <HourlyActivityChart :buckets="analysis.hourlyUsage" />
        </article>

        <article class="data-section">
          <header class="section-heading">
            <div><span class="section-kicker">Categories</span><h2>活动分类</h2></div>
            <span>{{ analysis.categoryUsage.length }} 类</span>
          </header>
          <CategoryBreakdown :items="analysis.categoryUsage" :total="analysis.totalTrackedMs" />
        </article>
      </section>

      <section v-if="analysis.dailyUsage.length > 1" class="data-section">
        <header class="section-heading">
          <div><span class="section-kicker">Trend</span><h2>逐日趋势</h2></div>
          <span>{{ analysis.dailyUsage.length }} 天</span>
        </header>
        <DailyTrend :items="analysis.dailyUsage" />
      </section>

      <section class="dashboard-grid lower-grid">
        <article class="data-section is-wide">
          <header class="section-heading">
            <div><span class="section-kicker">Applications</span><h2>应用排行</h2></div>
            <span>{{ topApps.length }} 个应用</span>
          </header>
          <div class="rank-list">
            <button v-for="(app, index) in topApps" :key="app.key" type="button" class="rank-row" @click="selectedApp = app">
              <span class="rank-row__index">{{ String(index + 1).padStart(2, "0") }}</span>
              <span class="app-symbol">{{ app.label.slice(0, 1).toUpperCase() }}</span>
              <span class="rank-row__main">
                <strong>{{ app.label }}</strong>
                <small>{{ app.windows.length }} 个窗口 / 标签 · {{ app.sessions }} 次进入</small>
                <i><span :style="{ width: `${usageShare(analysis.totalTrackedMs, app.totalTrackedMs)}%` }" /></i>
              </span>
              <span class="rank-row__value">
                <strong class="tabular-nums">{{ formatDurationLong(app.totalTrackedMs) }}</strong>
                <small class="tabular-nums">{{ usageShare(analysis.totalTrackedMs, app.totalTrackedMs).toFixed(1) }}%</small>
              </span>
              <ArrowRight :size="16" class="rank-row__arrow" />
            </button>
          </div>
        </article>

        <article class="data-section">
          <header class="section-heading">
            <div><span class="section-kicker">Devices</span><h2>在线设备</h2></div>
            <RouterLink to="/live" class="inline-chip">实时监控 ({{ deviceRows.length }}) →</RouterLink>
          </header>
          <div class="device-list">
            <article v-for="device in deviceRows" :key="device.deviceId" class="device-row">
              <span class="device-row__icon"><Laptop2 :size="16" /></span>
              <div>
                <strong>{{ device.deviceId }}</strong>
                <p class="device-row__status">{{ device.statusText }}</p>
                <small>
                  <i :class="{ 'is-live': device.fresh }" />
                  {{ device.recording?.desiredEnabled === false ? "暂停" : device.recording?.appliedEnabled === device.recording?.desiredEnabled ? "采集中" : "等待同步" }}
                  · {{ formatDurationLong(device.totalTrackedMs) }}
                </small>
              </div>
              <div class="device-row__actions">
                <RouterLink :to="`/devices/${encodeURIComponent(device.deviceId)}`" title="查看时间线">明细</RouterLink>
                <RouterLink :to="`/devices/${encodeURIComponent(device.deviceId)}/analysis?range=${selectedRange}`" title="查看设备分析">分析</RouterLink>
              </div>
            </article>
          </div>

          <div v-if="topDomains.length" class="domain-summary">
            <h3>主要域名</h3>
            <div v-for="domain in topDomains.slice(0, 6)" :key="domain.key">
              <span>{{ domain.label }}</span>
              <strong class="tabular-nums">{{ formatDurationLong(domain.totalTrackedMs) }}</strong>
            </div>
          </div>
        </article>
      </section>
    </template>
  </div>

  <AppDetailDrawer :app="selectedApp" @close="selectedApp = null" />
</template>
