<script setup lang="ts">
import {
  AlertTriangle,
  BarChart3,
  Clock3,
  Globe2,
  History,
  Laptop2,
  Radio,
  ShieldAlert,
  TimerReset,
  Users
} from "@lucide/vue";
import { computed, onActivated, onMounted, ref, watch } from "vue";
import { RouterLink, useRoute, useRouter } from "vue-router";
import { fetchAnalysisOverview, fetchFleetLive, fetchFleetReport } from "../api";
import CategoryBreakdown from "../components/CategoryBreakdown.vue";
import DailyTrend from "../components/DailyTrend.vue";
import HourlyActivityChart from "../components/HourlyActivityChart.vue";
import RangeSwitcher from "../components/RangeSwitcher.vue";
import { formatDateTime, formatDurationLong, usageShare } from "../lib/activity";
import { analysisRangeLabel, normalizeAnalysisRange } from "../lib/analysis-range";
import type {
  AnalysisOverviewResponse,
  AnalysisRange,
  FleetLiveResponse,
  FleetReportResponse
} from "../types";

const props = defineProps<{
  connection: "connecting" | "live" | "closed";
  nowMs: number;
  refreshToken: number;
}>();

const route = useRoute();
const router = useRouter();
const selectedRange = computed(() => normalizeAnalysisRange(route.query.range));
const loading = ref(true);
const error = ref<string | null>(null);
const analysis = ref<AnalysisOverviewResponse | null>(null);
const fleetLive = ref<FleetLiveResponse | null>(null);
const fleetReport = ref<FleetReportResponse | null>(null);

let hasMounted = false;

const summary = computed(() => fleetReport.value?.executiveSummary ?? null);
const liveSummary = computed(() => fleetLive.value?.summary ?? null);
const anomalies = computed(() => fleetReport.value?.anomalies ?? []);
const leaderboard = computed(() => fleetReport.value?.deviceLeaderboard ?? []);
const sharedApps = computed(() => fleetReport.value?.sharedTopApps ?? []);
const sharedDomains = computed(() => fleetReport.value?.sharedTopDomains ?? []);

async function loadData(force = false) {
  if (!analysis.value && !fleetLive.value) loading.value = true;
  try {
    const [nextAnalysis, nextLive, nextReport] = await Promise.all([
      fetchAnalysisOverview(selectedRange.value, force),
      fetchFleetLive("today"),
      fetchFleetReport()
    ]);
    analysis.value = nextAnalysis;
    fleetLive.value = nextLive;
    fleetReport.value = nextReport;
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

function stateLabel(state: string, enabled: boolean) {
  if (!enabled) return "已暂停";
  switch (state) {
    case "online": return "活跃";
    case "idle": return "空闲";
    case "locked": return "锁屏";
    default: return "离线";
  }
}

function stateKey(state: string, enabled: boolean) {
  return !enabled ? "paused" : state;
}

onMounted(() => {
  hasMounted = true;
  void loadData();
});
onActivated(() => {
  if (hasMounted) void loadData(true);
});
watch(selectedRange, () => void loadData(false));
watch(() => props.refreshToken, () => void loadData(true));
</script>

<template>
  <div class="page-stack">
    <header class="page-heading">
      <div>
        <span class="section-kicker">Fleet Overview</span>
        <h1>集群概览</h1>
        <p v-if="analysis">
          面向多设备集群的全局监控与对比分析 · {{ analysisRangeLabel(selectedRange) }} · 更新于 {{ formatDateTime(analysis.generatedAt) }}
        </p>
      </div>
      <div class="page-heading__tools">
        <RouterLink class="primary-button" to="/live"><Radio :size="15" />进入实时监控墙</RouterLink>
        <RangeSwitcher :model-value="selectedRange" @update:model-value="updateRange" />
      </div>
    </header>

    <div v-if="loading" class="state-view"><span class="spinner" /> 正在汇总集群数据</div>
    <div v-else-if="error" class="state-view is-error">{{ error }}</div>

    <template v-else>
      <!-- Cluster KPI Strip -->
      <section class="metric-grid metric-grid--six" aria-label="集群核心指标">
        <article class="metric-card is-primary">
          <span><Users :size="15" /> 接入设备</span>
          <strong class="tabular-nums">{{ liveSummary?.totalDevices ?? 0 }}</strong>
          <small>活跃 {{ liveSummary?.onlineCount ?? 0 }} · 今日活跃 {{ summary?.activeDeviceCount ?? 0 }}</small>
        </article>
        <article class="metric-card">
          <span><Laptop2 :size="15" /> 在线 / 空闲</span>
          <strong class="tabular-nums">{{ liveSummary?.onlineCount ?? 0 }} / {{ (liveSummary?.idleCount ?? 0) + (liveSummary?.lockedCount ?? 0) }}</strong>
          <small>锁屏 {{ liveSummary?.lockedCount ?? 0 }} · 离线 {{ liveSummary?.offlineCount ?? 0 }}</small>
        </article>
        <article class="metric-card">
          <span><ShieldAlert :size="15" /> 异常 / 暂停</span>
          <strong class="tabular-nums">{{ liveSummary?.anomalyCount ?? 0 }}</strong>
          <small>暂停 {{ liveSummary?.pausedCount ?? 0 }} 台</small>
        </article>
        <article class="metric-card">
          <span><Clock3 :size="15" /> 集群累计活跃</span>
          <strong class="tabular-nums">{{ formatDurationLong(analysis?.totalTrackedMs ?? 0) }}</strong>
          <small>所选范围总计</small>
        </article>
        <article class="metric-card">
          <span><TimerReset :size="15" /> 加权专注分</span>
          <strong class="tabular-nums">{{ summary?.weightedFocusScore ?? 0 }}</strong>
          <small>均值切换 {{ summary?.avgSwitchesPerHour ?? 0 }}/h</small>
        </article>
        <article class="metric-card">
          <span><Globe2 :size="15" /> 覆盖应用 / 域名</span>
          <strong class="tabular-nums">{{ analysis?.appCount ?? 0 }} / {{ analysis?.topDomainUsage.length ?? 0 }}</strong>
          <small>浏览器 {{ formatDurationLong(analysis?.browserTrackedMs ?? 0) }}</small>
        </article>
      </section>

      <!-- Anomalies Watchlist -->
      <section v-if="anomalies.length" class="data-section anomaly-section">
        <header class="section-heading">
          <div><span class="section-kicker">Watchlist</span><h2>异常与关注清单</h2></div>
          <span class="inline-chip"><AlertTriangle :size="13" /> {{ anomalies.length }} 项</span>
        </header>
        <div class="anomaly-grid">
          <div v-for="(item, idx) in anomalies.slice(0, 8)" :key="`${item.deviceId}-${item.kind}-${idx}`" class="anomaly-card" :class="`is-${item.severity}`">
            <AlertTriangle :size="15" />
            <div>
              <RouterLink :to="`/devices/${encodeURIComponent(item.deviceId)}`"><strong>{{ item.deviceId }}</strong></RouterLink>
              <small>{{ item.message }}</small>
            </div>
          </div>
        </div>
      </section>

      <!-- Full-Width Per-Device Comparison Leaderboard -->
      <section class="data-section">
        <header class="section-heading">
          <div><span class="section-kicker">Leaderboard</span><h2>各设备横向对比（今日）</h2></div>
          <RouterLink class="inline-chip" to="/reports">查看完整集群总结报告 →</RouterLink>
        </header>
        <div v-if="!leaderboard.length" class="empty-inline">暂无设备上报</div>
        <div v-else class="fleet-table">
          <div class="fleet-table__head">
            <span>设备</span>
            <span>状态</span>
            <span>今日活跃</span>
            <span>空闲 / 锁屏</span>
            <span>专注分</span>
            <span>切换/h</span>
            <span>首要应用</span>
            <span>首要域名</span>
            <span>操作</span>
          </div>
          <div v-for="row in leaderboard" :key="row.deviceId" class="fleet-table__row">
            <div class="live-device-cell">
              <i class="live-dot" :class="`is-${stateKey(row.onlineState, row.recordingEnabled)}`" />
              <div>
                <strong>{{ row.deviceId }}</strong>
                <small>{{ row.platform }}</small>
              </div>
            </div>
            <span class="state-badge" :class="`is-${stateKey(row.onlineState, row.recordingEnabled)}`">
              {{ stateLabel(row.onlineState, row.recordingEnabled) }}
            </span>
            <strong class="tabular-nums">{{ formatDurationLong(row.totalTrackedMs) }}</strong>
            <span class="tabular-nums muted">{{ formatDurationLong(row.idleTrackedMs + row.lockedTrackedMs) }}</span>
            <span class="tabular-nums">{{ row.focusScore }}</span>
            <span class="tabular-nums">{{ row.switchesPerHour }}/h</span>
            <span class="fleet-ellipsis">{{ row.topApp || "—" }}</span>
            <span class="fleet-ellipsis blue">{{ row.topDomain || "—" }}</span>
            <div class="live-actions-cell">
              <RouterLink class="row-action" :to="`/devices/${encodeURIComponent(row.deviceId)}`" title="时间线"><History :size="13" /></RouterLink>
              <RouterLink class="row-action" :to="`/devices/${encodeURIComponent(row.deviceId)}/analysis`" title="深度分析"><BarChart3 :size="13" /></RouterLink>
            </div>
          </div>
        </div>
      </section>

      <!-- Cluster Rhythm & Shared Reach Rollups -->
      <section v-if="analysis && analysis.totalTrackedMs > 0" class="dashboard-grid">
        <article class="data-section is-wide">
          <header class="section-heading">
            <div><span class="section-kicker">Cluster Rhythm</span><h2>集群 24 小时活动分布</h2></div>
            <span>本地时间</span>
          </header>
          <HourlyActivityChart :buckets="analysis.hourlyUsage" />
        </article>

        <article class="data-section">
          <header class="section-heading">
            <div><span class="section-kicker">Categories</span><h2>集群活动分类</h2></div>
            <span>{{ analysis.categoryUsage.length }} 类</span>
          </header>
          <CategoryBreakdown :items="analysis.categoryUsage" :total="analysis.totalTrackedMs" />
        </article>
      </section>

      <section v-if="analysis && analysis.dailyUsage.length > 1" class="data-section">
        <header class="section-heading">
          <div><span class="section-kicker">Trend</span><h2>集群逐日趋势</h2></div>
          <span>{{ analysis.dailyUsage.length }} 天</span>
        </header>
        <DailyTrend :items="analysis.dailyUsage" />
      </section>

      <section v-if="sharedApps.length || sharedDomains.length" class="dashboard-grid insight-grid">
        <article class="data-section">
          <header class="section-heading">
            <div><span class="section-kicker">Shared Apps</span><h2>集群高频应用（含覆盖设备数）</h2></div>
          </header>
          <div class="shared-list">
            <div v-for="app in sharedApps.slice(0, 8)" :key="app.label" class="shared-row">
              <strong>{{ app.label }}</strong>
              <span class="inline-chip tabular-nums">{{ app.deviceCount }} 台</span>
              <span class="tabular-nums muted">{{ formatDurationLong(app.totalTrackedMs) }}</span>
              <strong class="tabular-nums">{{ usageShare(summary?.totalFleetMs ?? 1, app.totalTrackedMs).toFixed(0) }}%</strong>
            </div>
          </div>
        </article>

        <article class="data-section">
          <header class="section-heading">
            <div><span class="section-kicker">Shared Domains</span><h2>集群高频域名（含覆盖设备数）</h2></div>
          </header>
          <div class="shared-list">
            <div v-for="dom in sharedDomains.slice(0, 8)" :key="dom.label" class="shared-row">
              <strong class="blue">{{ dom.label }}</strong>
              <span class="inline-chip tabular-nums">{{ dom.deviceCount }} 台</span>
              <span class="tabular-nums muted">{{ formatDurationLong(dom.totalTrackedMs) }}</span>
              <strong class="tabular-nums">{{ (dom.share * 100).toFixed(0) }}%</strong>
            </div>
          </div>
        </article>
      </section>
    </template>
  </div>
</template>
