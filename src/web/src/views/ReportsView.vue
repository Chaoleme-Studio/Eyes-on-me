<script setup lang="ts">
import { CalendarRange, Download, FileText, GitCommitHorizontal, RefreshCw, Save } from "@lucide/vue";
import { computed, onActivated, onMounted, ref } from "vue";
import {
  fetchDailyReport,
  fetchFleetReport,
  fetchGitCommits,
  fetchPeriodReview,
  fetchReports,
  generateDailyReport,
  saveDailyReport
} from "../api";
import { formatDurationLong } from "../lib/activity";
import type {
  DailyReport,
  FleetReportResponse,
  GitRepoSummary,
  PeriodReview,
  ReviewGranularity
} from "../types";

type ActiveTab = "fleet" | "daily" | "period" | "git";

const tab = ref<ActiveTab>("fleet");
const fleetDate = ref(localDate());
const fleetReport = ref<FleetReportResponse | null>(null);
const fleetLoading = ref(false);
const date = ref(localDate());
const report = ref<Awaited<ReturnType<typeof fetchDailyReport>>>(null);
const content = ref("");
const useAi = ref(false);
const loading = ref(false);
const saving = ref(false);
const error = ref<string | null>(null);
const rangeStart = ref(`${date.value.slice(0, 8)}01`);
const rangeEnd = ref(date.value);
const history = ref<DailyReport[]>([]);
const hasChanges = computed(() => content.value !== (report.value?.content ?? ""));

// Period review state
const granularity = ref<ReviewGranularity>("week");
const periodKey = ref(currentIsoWeekKey());
const periodReview = ref<PeriodReview | null>(null);
const periodLoading = ref(false);

// Git commits state
const gitDate = ref(localDate());
const gitRepos = ref<GitRepoSummary[]>([]);
const gitLoading = ref(false);

let hasMounted = false;

function localDate() {
  const now = new Date();
  const offset = now.getTimezoneOffset() * 60_000;
  return new Date(now.getTime() - offset).toISOString().slice(0, 10);
}

function currentIsoWeekKey() {
  const d = new Date();
  const temp = new Date(Date.UTC(d.getFullYear(), d.getMonth(), d.getDate()));
  const day = temp.getUTCDay() || 7;
  temp.setUTCDate(temp.getUTCDate() + 4 - day);
  const yearStart = new Date(Date.UTC(temp.getUTCFullYear(), 0, 1));
  const week = Math.ceil(((temp.getTime() - yearStart.getTime()) / 86_400_000 + 1) / 7);
  return `${temp.getUTCFullYear()}-W${String(week).padStart(2, "0")}`;
}

function switchGranularity(next: ReviewGranularity) {
  granularity.value = next;
  periodKey.value = next === "month" ? localDate().slice(0, 7) : currentIsoWeekKey();
  void loadPeriodReview();
}

async function load() {
  loading.value = true;
  try {
    report.value = await fetchDailyReport(date.value);
    content.value = report.value?.content ?? "";
    error.value = null;
  } catch (err) {
    error.value = err instanceof Error ? err.message : String(err);
  } finally {
    loading.value = false;
  }
}

async function loadHistory() {
  try {
    history.value = await fetchReports(rangeStart.value, rangeEnd.value);
  } catch (err) {
    error.value = err instanceof Error ? err.message : String(err);
  }
}

async function generate() {
  loading.value = true;
  try {
    report.value = await generateDailyReport(date.value, useAi.value);
    content.value = report.value.content;
    error.value = null;
    await loadHistory();
  } catch (err) {
    error.value = err instanceof Error ? err.message : String(err);
  } finally {
    loading.value = false;
  }
}

async function save() {
  saving.value = true;
  try {
    report.value = await saveDailyReport(date.value, content.value);
    content.value = report.value.content;
    error.value = null;
    await loadHistory();
  } catch (err) {
    error.value = err instanceof Error ? err.message : String(err);
  } finally {
    saving.value = false;
  }
}

async function loadPeriodReview(force = false) {
  periodLoading.value = true;
  try {
    periodReview.value = await fetchPeriodReview(granularity.value, periodKey.value, force);
    error.value = null;
  } catch (err) {
    error.value = err instanceof Error ? err.message : String(err);
  } finally {
    periodLoading.value = false;
  }
}

async function loadGitCommits() {
  gitLoading.value = true;
  try {
    gitRepos.value = await fetchGitCommits(gitDate.value);
    error.value = null;
  } catch (err) {
    error.value = err instanceof Error ? err.message : String(err);
  } finally {
    gitLoading.value = false;
  }
}

function openReport(item: DailyReport) {
  date.value = item.date;
  void load();
}

async function loadFleet() {
  fleetLoading.value = true;
  try {
    fleetReport.value = await fetchFleetReport(fleetDate.value);
    error.value = null;
  } catch (err) {
    error.value = err instanceof Error ? err.message : String(err);
  } finally {
    fleetLoading.value = false;
  }
}

function selectTab(next: ActiveTab) {
  tab.value = next;
  if (next === "fleet" && !fleetReport.value) void loadFleet();
  if (next === "period" && !periodReview.value) void loadPeriodReview();
  if (next === "git" && !gitRepos.value.length) void loadGitCommits();
}

const maxWeeklyMs = computed(() =>
  Math.max(1, ...(periodReview.value?.weeklyBuckets ?? []).map((b) => b.totalTrackedMs))
);

onMounted(() => {
  hasMounted = true;
  void Promise.all([loadFleet(), load(), loadHistory()]);
});
onActivated(() => {
  if (hasMounted) {
    if (tab.value === "fleet") void loadFleet();
    if (tab.value === "daily") void Promise.all([load(), loadHistory()]);
    if (tab.value === "period") void loadPeriodReview();
    if (tab.value === "git") void loadGitCommits();
  }
});
</script>

<template>
  <div class="page-stack">
    <header class="page-heading">
      <div>
        <span class="section-kicker">Reports & Review</span>
        <h1>日报与复盘</h1>
        <p>结合活动时间线、专注度指标与本地 Git 提交生成结构化回顾。</p>
      </div>
      <div class="range-control" role="tablist" aria-label="报告视图">
        <button class="range-control__option" :class="{ 'is-active': tab === 'fleet' }" type="button" @click="selectTab('fleet')">集群总报告</button>
        <button class="range-control__option" :class="{ 'is-active': tab === 'daily' }" type="button" @click="selectTab('daily')">每日日报</button>
        <button class="range-control__option" :class="{ 'is-active': tab === 'period' }" type="button" @click="selectTab('period')">周期复盘</button>
        <button class="range-control__option" :class="{ 'is-active': tab === 'git' }" type="button" @click="selectTab('git')">Git 提交</button>
      </div>
    </header>

    <p v-if="error" class="inline-error">{{ error }}</p>

    <!-- Fleet Summary Report -->
    <template v-if="tab === 'fleet'">
      <div class="subtoolbar">
        <input v-model="fleetDate" class="date-input" type="date" @change="loadFleet" />
        <button class="text-button" type="button" :disabled="fleetLoading" @click="loadFleet">
          <RefreshCw :size="14" />刷新集群报告
        </button>
        <a class="text-button" :href="`/api/reports/fleet/export?date=${encodeURIComponent(fleetDate)}`" download>
          <Download :size="14" />导出 Markdown
        </a>
      </div>

      <div v-if="fleetLoading" class="state-view"><span class="spinner" /> 正在生成集群汇总报告</div>
      <section v-else-if="fleetReport" class="page-stack">
        <div class="metric-grid metric-grid--period">
          <article class="metric-card is-primary">
            <span>接入 / 活跃设备</span>
            <strong class="tabular-nums">{{ fleetReport.executiveSummary.totalDevices }} / {{ fleetReport.executiveSummary.activeDeviceCount }}</strong>
            <small>在线 {{ fleetReport.executiveSummary.onlineCount }} · 离线 {{ fleetReport.executiveSummary.offlineCount }}</small>
          </article>
          <article class="metric-card">
            <span>集群累计活跃</span>
            <strong class="tabular-nums">{{ formatDurationLong(fleetReport.executiveSummary.totalFleetMs) }}</strong>
            <small>空闲 {{ formatDurationLong(fleetReport.executiveSummary.totalIdleMs) }}</small>
          </article>
          <article class="metric-card">
            <span>加权专注评分</span>
            <strong class="tabular-nums">{{ fleetReport.executiveSummary.weightedFocusScore }} / 100</strong>
            <small>平均 {{ fleetReport.executiveSummary.avgSwitchesPerHour }} 次切换/h</small>
          </article>
          <article class="metric-card">
            <span>异常关注项</span>
            <strong class="tabular-nums">{{ fleetReport.anomalies.length }}</strong>
            <small>暂停 {{ fleetReport.executiveSummary.pausedCount }} 台</small>
          </article>
        </div>

        <article class="data-section">
          <header class="section-heading">
            <div><span class="section-kicker">Executive Markdown</span><h2>集群总结报告 · {{ fleetReport.label }}</h2></div>
            <span>更新于 {{ new Date(fleetReport.generatedAt).toLocaleString() }}</span>
          </header>
          <pre class="markdown-preview">{{ fleetReport.markdown }}</pre>
        </article>
      </section>
    </template>

    <!-- Daily Report -->
    <template v-else-if="tab === 'daily'">
      <div class="subtoolbar">
        <input v-model="date" class="date-input" type="date" @change="load" />
        <label class="toggle-control"><input v-model="useAi" type="checkbox" /><span />AI 润色</label>
        <button class="text-button" type="button" :disabled="loading" @click="generate">
          <RefreshCw :size="14" />生成日报
        </button>
      </div>

      <div v-if="loading" class="state-view"><span class="spinner" /> 正在整理日报</div>
      <section v-else class="report-layout">
        <article class="data-section report-editor">
          <header class="section-heading">
            <div><span class="section-kicker">Markdown</span><h2>日报正文</h2></div>
            <span class="inline-chip">{{ report?.generationMode ?? "尚未生成" }}</span>
          </header>
          <textarea v-model="content" aria-label="日报正文" placeholder="选择日期后点击「生成日报」" />
          <footer>
            <span v-if="report?.fallbackReason">AI 未启用：{{ report.fallbackReason }}</span>
            <span v-else>{{ hasChanges ? "有未保存修改" : "内容已保存" }}</span>
            <div>
              <a v-if="report" class="text-button" :href="`/api/reports/${date}/export`" download><Download :size="14" />导出</a>
              <button class="primary-button" type="button" :disabled="saving || !content.trim() || !hasChanges" @click="save">
                <Save :size="14" />{{ saving ? "保存中" : "保存" }}
              </button>
            </div>
          </footer>
        </article>

        <aside class="data-section report-meta">
          <FileText :size="20" />
          <strong class="tabular-nums">{{ date }}</strong>
          <span>{{ report ? `更新于 ${new Date(report.updatedAt).toLocaleString()}` : "这一天还没有日报" }}</span>
          <dl v-if="report">
            <div><dt>生成方式</dt><dd>{{ report.generationMode }}</dd></div>
            <div><dt>模型</dt><dd>{{ report.modelName ?? "未使用" }}</dd></div>
          </dl>
          <div class="report-history-controls">
            <input v-model="rangeStart" type="date" @change="loadHistory" />
            <span>至</span>
            <input v-model="rangeEnd" type="date" @change="loadHistory" />
          </div>
          <a class="text-button" :href="`/api/reports/export?start=${rangeStart}&end=${rangeEnd}`" download>
            <Download :size="14" />导出范围
          </a>
          <div class="report-history">
            <button v-for="item in history" :key="item.date" type="button" :class="{ 'is-active': item.date === date }" @click="openReport(item)">
              <strong class="tabular-nums">{{ item.date }}</strong>
              <span>{{ item.generationMode }}</span>
            </button>
            <span v-if="!history.length">范围内暂无日报</span>
          </div>
        </aside>
      </section>
    </template>

    <!-- Period Review -->
    <template v-else-if="tab === 'period'">
      <div class="subtoolbar">
        <div class="range-control">
          <button class="range-control__option" :class="{ 'is-active': granularity === 'week' }" type="button" @click="switchGranularity('week')">周报</button>
          <button class="range-control__option" :class="{ 'is-active': granularity === 'month' }" type="button" @click="switchGranularity('month')">月报</button>
        </div>
        <input v-model="periodKey" class="date-input" type="text" :placeholder="granularity === 'week' ? '2026-W52' : '2026-12'" />
        <button class="text-button" type="button" :disabled="periodLoading" @click="loadPeriodReview(true)">
          <RefreshCw :size="14" />重新生成
        </button>
      </div>

      <div v-if="periodLoading" class="state-view"><span class="spinner" /> 正在汇总周期复盘</div>
      <section v-else-if="periodReview" class="page-stack">
        <div class="metric-grid metric-grid--period">
          <article class="metric-card is-primary">
            <span><CalendarRange :size="15" /> {{ periodReview.periodKey }}</span>
            <strong class="tabular-nums">{{ formatDurationLong(periodReview.totalTrackedMs) }}</strong>
            <small>{{ periodReview.dateFrom }} ~ {{ periodReview.dateTo }}</small>
          </article>
          <article class="metric-card">
            <span>活跃天数</span>
            <strong class="tabular-nums">{{ periodReview.activeDays }} 天</strong>
            <small v-if="periodReview.comparison">上一周期 {{ periodReview.comparison.prevActiveDays }} 天</small>
          </article>
          <article class="metric-card">
            <span>专注评分</span>
            <strong class="tabular-nums">{{ periodReview.focusMetrics.focusScore }}</strong>
            <small>深度专注 {{ periodReview.focusMetrics.deepFocusSessions }} 段</small>
          </article>
          <article class="metric-card">
            <span>环比变化</span>
            <strong v-if="periodReview.comparison?.durationDeltaPct != null" class="tabular-nums">
              {{ periodReview.comparison.durationDeltaPct >= 0 ? "+" : "" }}{{ periodReview.comparison.durationDeltaPct.toFixed(1) }}%
            </strong>
            <strong v-else>—</strong>
            <small v-if="periodReview.comparison">对比 {{ formatDurationLong(periodReview.comparison.prevTotalTrackedMs) }}</small>
          </article>
        </div>

        <article v-if="periodReview.weeklyBuckets.length" class="data-section">
          <header class="section-heading"><div><span class="section-kicker">Effort</span><h2>按周投入趋势</h2></div></header>
          <div class="daily-trend">
            <div v-for="bucket in periodReview.weeklyBuckets" :key="bucket.weekKey" class="daily-trend__column" :title="`${bucket.weekKey}: ${formatDurationLong(bucket.totalTrackedMs)}`">
              <div class="daily-trend__track">
                <span :style="{ height: `${Math.max(2, (bucket.totalTrackedMs / maxWeeklyMs) * 100)}%` }" />
              </div>
              <span>{{ bucket.weekKey }}</span>
            </div>
          </div>
        </article>

        <article class="data-section">
          <header class="section-heading">
            <div><span class="section-kicker">Markdown</span><h2>{{ periodReview.title }}</h2></div>
            <span>更新于 {{ new Date(periodReview.updatedAt).toLocaleString() }}</span>
          </header>
          <pre class="markdown-preview">{{ periodReview.markdown }}</pre>
        </article>
      </section>
    </template>

    <!-- Git Commits -->
    <template v-else>
      <div class="subtoolbar">
        <input v-model="gitDate" class="date-input" type="date" @change="loadGitCommits" />
        <button class="text-button" type="button" :disabled="gitLoading" @click="loadGitCommits">
          <RefreshCw :size="14" />刷新提交
        </button>
      </div>

      <div v-if="gitLoading" class="state-view"><span class="spinner" /> 正在扫描本地仓库</div>
      <div v-else-if="!gitRepos.length" class="state-view">
        <GitCommitHorizontal :size="24" />
        <strong>暂无 Git 提交数据</strong>
        <span>请先在「规则与备份」中添加本地 Git 仓库路径。</span>
      </div>
      <section v-else class="page-stack">
        <article v-for="repo in gitRepos" :key="repo.repoPath" class="data-section">
          <header class="section-heading">
            <div>
              <span class="section-kicker">{{ repo.branch || "HEAD" }}</span>
              <h2>{{ repo.repoName }}</h2>
            </div>
            <span class="inline-chip">{{ repo.commits.length }} 条提交</span>
          </header>
          <p class="repo-path">{{ repo.repoPath }}</p>
          <div v-if="!repo.commits.length" class="empty-inline">该日期无匹配提交</div>
          <div v-else class="commit-list">
            <div v-for="commit in repo.commits" :key="commit.hash" class="commit-row">
              <code>{{ commit.hash.slice(0, 7) }}</code>
              <span>{{ commit.subject }}</span>
              <time class="tabular-nums">{{ commit.timeLabel }}</time>
            </div>
          </div>
        </article>
      </section>
    </template>
  </div>
</template>
