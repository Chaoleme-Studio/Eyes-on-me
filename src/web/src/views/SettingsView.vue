<script setup lang="ts">
import {
  ArrowDown,
  ArrowUp,
  DatabaseBackup,
  Download,
  FolderKanban,
  GitBranch,
  Plus,
  RefreshCw,
  Save,
  Settings2,
  Trash2,
  Upload
} from "@lucide/vue";
import { computed, onActivated, onMounted, ref } from "vue";
import {
  createDatabaseBackup,
  fetchReviewSettings,
  importReviewSettings,
  reindexMemory,
  saveReviewSettings
} from "../api";
import type {
  BackupResult,
  ProjectDefinition,
  ReviewSettings,
  WorkScheduleSegment
} from "../types";

const settings = ref<ReviewSettings | null>(null);
const loading = ref(true);
const saving = ref(false);
const error = ref<string | null>(null);
const notice = ref<string | null>(null);
const importInput = ref<HTMLInputElement | null>(null);
const newRepoPath = ref("");
const backupBusy = ref(false);
const lastBackup = ref<BackupResult | null>(null);
const reindexBusy = ref(false);

const weekdays = ["周一", "周二", "周三", "周四", "周五", "周六", "周日"];
const blocks = [
  { id: "overview", label: "概览" },
  { id: "applications", label: "应用使用" },
  { id: "websites", label: "浏览站点" },
  { id: "screenshots", label: "截图线索" }
];
const orderedBlocks = computed(() => settings.value?.reportPreferences.blockOrder ?? []);

let hasMounted = false;

function newId(prefix: string) {
  return `${prefix}-${globalThis.crypto?.randomUUID?.() ?? `${Date.now()}-${Math.random().toString(16).slice(2)}`}`;
}

function ensureExtendedFields(data: ReviewSettings): ReviewSettings {
  return {
    ...data,
    projectRules: data.projectRules ?? [],
    gitRepos: data.gitRepos ?? [],
    gitAuthor: data.gitAuthor ?? "",
    capturePolicy: data.capturePolicy ?? {
      heartbeatSecs: 60,
      idleTimeoutSecs: 300,
      tabFallbackSecs: 30,
      screenshotsEnabled: false,
      screenshotCooldownSecs: 120,
      coalesceHeartbeats: true,
      coalesceWindowSecs: 180
    },
    reportPreferences: {
      ...data.reportPreferences,
      frontmatterEnabled: data.reportPreferences.frontmatterEnabled ?? false,
      targetSection: data.reportPreferences.targetSection ?? ""
    }
  };
}

const fleetEstimate = computed(() => {
  const p = settings.value?.capturePolicy;
  if (!p) return null;
  const devices = 100;
  const activeSecondsPerDay = 8 * 3600;
  const effectiveInterval = p.coalesceHeartbeats
    ? Math.max(p.heartbeatSecs, p.coalesceWindowSecs)
    : Math.max(10, p.heartbeatSecs);
  const sampleRowsPerDay = Math.round((activeSecondsPerDay / effectiveInterval) * devices);
  const switchRowsPerDay = 400 * devices;
  const totalRows = sampleRowsPerDay + switchRowsPerDay;
  const dbMbPerDay = (totalRows * 750) / (1024 * 1024);
  const shotsPerDay = p.screenshotsEnabled
    ? Math.round((activeSecondsPerDay / Math.max(15, p.screenshotCooldownSecs)) * devices)
    : 0;
  const mediaGbPerDay = (shotsPerDay * 0.35) / 1024;
  return { totalRows, dbMbPerDay, shotsPerDay, mediaGbPerDay };
});

async function load() {
  loading.value = true;
  try {
    settings.value = ensureExtendedFields(await fetchReviewSettings());
    error.value = null;
  } catch (err) {
    error.value = err instanceof Error ? err.message : String(err);
  } finally {
    loading.value = false;
  }
}

function addRule() {
  settings.value?.categoryRules.push({
    id: newId("category"),
    name: "新分类",
    color: "#2563eb",
    target: "app",
    pattern: "",
    priority: 100
  });
}
function removeRule(id: string) {
  if (settings.value) {
    settings.value.categoryRules = settings.value.categoryRules.filter((item) => item.id !== id);
  }
}

function addProject() {
  if (!settings.value) return;
  settings.value.projectRules ??= [];
  settings.value.projectRules.push({
    key: newId("proj").slice(0, 14),
    name: "新项目",
    color: "#2563EB",
    archived: false,
    rules: [{ field: "title", op: "contains", value: "" }]
  });
}
function removeProject(index: number) {
  settings.value?.projectRules?.splice(index, 1);
}
function addProjectRule(project: ProjectDefinition) {
  project.rules.push({ field: "domain", op: "contains", value: "" });
}
function removeProjectRule(project: ProjectDefinition, idx: number) {
  project.rules.splice(idx, 1);
}

function addGitRepo() {
  const path = newRepoPath.value.trim();
  if (!path || !settings.value) return;
  settings.value.gitRepos ??= [];
  if (!settings.value.gitRepos.includes(path)) {
    settings.value.gitRepos.push(path);
  }
  newRepoPath.value = "";
}
function removeGitRepo(index: number) {
  settings.value?.gitRepos?.splice(index, 1);
}

function addSchedule() {
  settings.value?.workSchedule.push({
    id: newId("schedule"),
    weekday: 1,
    startMinute: 540,
    endMinute: 1080
  });
}
function removeSchedule(id: string) {
  if (settings.value) {
    settings.value.workSchedule = settings.value.workSchedule.filter((item) => item.id !== id);
  }
}
function minuteText(value: number) {
  return `${String(Math.floor(value / 60)).padStart(2, "0")}:${String(value % 60).padStart(2, "0")}`;
}
function setMinutes(segment: WorkScheduleSegment, field: "startMinute" | "endMinute", value: string) {
  const parts = value.split(":").map(Number);
  if (parts.length !== 2 || !Number.isFinite(parts[0]) || !Number.isFinite(parts[1])) return;
  segment[field] = Math.max(0, Math.min(1440, parts[0] * 60 + parts[1]));
}
function toggleList(list: string[], id: string, enabled: boolean) {
  const index = list.indexOf(id);
  if (enabled && index < 0) list.push(id);
  if (!enabled && index >= 0) list.splice(index, 1);
}
function moveBlock(id: string, delta: number) {
  if (!settings.value) return;
  const order = settings.value.reportPreferences.blockOrder;
  const from = order.indexOf(id);
  const to = from + delta;
  if (from < 0 || to < 0 || to >= order.length) return;
  [order[from], order[to]] = [order[to], order[from]];
}
function blockLabel(id: string) {
  return blocks.find((item) => item.id === id)?.label ?? id;
}

async function save() {
  if (!settings.value) return;
  saving.value = true;
  try {
    settings.value = ensureExtendedFields(await saveReviewSettings(settings.value));
    notice.value = "设置已保存，历史统计、项目归属与专注度将按新规则计算。";
    error.value = null;
  } catch (err) {
    error.value = err instanceof Error ? err.message : String(err);
  } finally {
    saving.value = false;
  }
}

async function importBackup(event: Event) {
  const file = (event.target as HTMLInputElement).files?.[0];
  if (!file) return;
  try {
    settings.value = ensureExtendedFields(await importReviewSettings(file));
    notice.value = "设置备份已恢复。";
    error.value = null;
  } catch (err) {
    error.value = err instanceof Error ? err.message : String(err);
  } finally {
    if (importInput.value) importInput.value.value = "";
  }
}

async function runBackup() {
  backupBusy.value = true;
  try {
    lastBackup.value = await createDatabaseBackup();
    notice.value = `数据库热备份完成（${(lastBackup.value.byteSize / 1024).toFixed(1)} KB）。`;
    error.value = null;
  } catch (err) {
    error.value = err instanceof Error ? err.message : String(err);
  } finally {
    backupBusy.value = false;
  }
}

async function runReindex(mode: "incremental" | "full") {
  reindexBusy.value = true;
  try {
    const res = await reindexMemory(mode);
    notice.value = `记忆索引完成（${mode === "incremental" ? "增量" : "全量"}）：索引 ${res.indexedEntries} 条，向量 ${res.embeddedEntries} 条。`;
    error.value = null;
  } catch (err) {
    error.value = err instanceof Error ? err.message : String(err);
  } finally {
    reindexBusy.value = false;
  }
}

onMounted(() => {
  hasMounted = true;
  void load();
});
onActivated(() => {
  if (hasMounted && !settings.value) void load();
});
</script>

<template>
  <div class="page-stack">
    <header class="page-heading">
      <div>
        <span class="section-kicker">Settings & Operations</span>
        <h1>规则与备份</h1>
        <p>管理分类规则、项目归属、Git 仓库、工作时段、报告导出与热备份。</p>
      </div>
      <div class="page-heading__tools">
        <input ref="importInput" class="visually-hidden" type="file" accept="application/json,.json" @change="importBackup" />
        <button class="text-button" type="button" @click="importInput?.click()"><Upload :size="14" />导入配置</button>
        <a class="text-button" href="/api/settings/review/export" download><Download :size="14" />导出配置</a>
        <button class="primary-button" type="button" :disabled="saving || !settings" @click="save">
          <Save :size="14" />{{ saving ? "保存中" : "保存设置" }}
        </button>
      </div>
    </header>

    <div v-if="loading" class="state-view"><span class="spinner" />正在加载设置</div>
    <p v-else-if="error" class="inline-error">{{ error }}</p>
    <p v-if="notice" class="inline-notice">{{ notice }}</p>

    <template v-if="settings">
      <!-- Fleet Capture Policy -->
      <section v-if="settings.capturePolicy" class="data-section settings-section">
        <header class="section-heading">
          <div><span class="section-kicker">Fleet Policy</span><h2>采集频率与容量策略</h2></div>
          <span class="inline-chip">下发热生效 · 零重启</span>
        </header>
        <div class="policy-grid">
          <label>
            <span>心跳间隔（秒，10–600）</span>
            <input v-model.number="settings.capturePolicy.heartbeatSecs" type="number" min="10" max="600" />
          </label>
          <label>
            <span>空闲判定（秒，60–3600）</span>
            <input v-model.number="settings.capturePolicy.idleTimeoutSecs" type="number" min="60" max="3600" />
          </label>
          <label>
            <span>重复心跳合并窗口（秒，30–1800）</span>
            <input v-model.number="settings.capturePolicy.coalesceWindowSecs" type="number" min="30" max="1800" :disabled="!settings.capturePolicy.coalesceHeartbeats" />
          </label>
          <label>
            <span>截图冷却间隔（秒，15–3600）</span>
            <input v-model.number="settings.capturePolicy.screenshotCooldownSecs" type="number" min="15" max="3600" :disabled="!settings.capturePolicy.screenshotsEnabled" />
          </label>
        </div>
        <div class="policy-toggles">
          <label class="toggle-control"><input v-model="settings.capturePolicy.coalesceHeartbeats" type="checkbox" /><span />服务端合并重复心跳</label>
          <label class="toggle-control"><input v-model="settings.capturePolicy.screenshotsEnabled" type="checkbox" /><span />允许设备截图（100 台规模建议关闭或拉长冷却）</label>
        </div>
        <div v-if="fleetEstimate" class="capacity-banner">
          <span><strong>100 设备 × 8h/天 估算：</strong></span>
          <span class="tabular-nums">约 {{ fleetEstimate.totalRows.toLocaleString() }} 条事件</span>
          <span class="tabular-nums">SQLite ≈ {{ fleetEstimate.dbMbPerDay.toFixed(1) }} MB/天</span>
          <span class="tabular-nums">截图 ≈ {{ fleetEstimate.mediaGbPerDay.toFixed(1) }} GB/天（{{ fleetEstimate.shotsPerDay.toLocaleString() }} 张，按 350KB 计）</span>
        </div>
      </section>

      <!-- Operations: Backup & Memory Reindex -->
      <section class="data-section settings-section">
        <header class="section-heading">
          <div><span class="section-kicker">Maintenance</span><h2>数据库备份与记忆索引</h2></div>
          <DatabaseBackup :size="18" />
        </header>
        <div class="ops-row">
          <button class="text-button" type="button" :disabled="backupBusy" @click="runBackup">
            <DatabaseBackup :size="14" />{{ backupBusy ? "备份中..." : "立即热备份 (VACUUM INTO)" }}
          </button>
          <button class="text-button" type="button" :disabled="reindexBusy" @click="runReindex('incremental')">
            <RefreshCw :size="14" />增量重建记忆
          </button>
          <button class="text-button" type="button" :disabled="reindexBusy" @click="runReindex('full')">
            <RefreshCw :size="14" />全量重建记忆
          </button>
        </div>
        <div v-if="lastBackup" class="backup-summary">
          <code>{{ lastBackup.path }}</code>
          <span class="tabular-nums">{{ (lastBackup.byteSize / 1024).toFixed(1) }} KB · SHA256 {{ lastBackup.sha256.slice(0, 12) }}…</span>
        </div>
      </section>

      <!-- Project Attribution -->
      <section class="data-section settings-section">
        <header class="section-heading">
          <div><span class="section-kicker">Projects</span><h2>项目归属规则</h2></div>
          <button class="icon-button" type="button" title="添加项目" aria-label="添加项目" @click="addProject"><Plus :size="16" /></button>
        </header>
        <div v-if="!(settings.projectRules?.length)" class="empty-inline">暂未配置项目归属规则</div>
        <div v-else class="project-editor-list">
          <article v-for="(project, pIdx) in settings.projectRules" :key="`${project.key}-${pIdx}`" class="project-editor-card">
            <div class="project-editor-card__head">
              <input v-model="project.color" class="color-input" type="color" :aria-label="`${project.name} 颜色`" />
              <input v-model="project.name" type="text" placeholder="项目名称" aria-label="项目名称" />
              <input v-model="project.key" type="text" placeholder="project-key" aria-label="项目 Key" />
              <button class="icon-button" type="button" title="添加匹配条件" @click="addProjectRule(project)"><Plus :size="14" /></button>
              <button class="icon-button is-danger" type="button" title="删除项目" @click="removeProject(pIdx)"><Trash2 :size="14" /></button>
            </div>
            <div v-for="(rule, rIdx) in project.rules" :key="rIdx" class="project-rule-row">
              <select v-model="rule.field" aria-label="匹配字段">
                <option value="title">窗口标题</option>
                <option value="app">应用名</option>
                <option value="domain">域名</option>
                <option value="url_path">URL 路径</option>
                <option value="executable_path">可执行路径</option>
              </select>
              <select v-model="rule.op" aria-label="匹配方式">
                <option value="contains">包含</option>
                <option value="equals">精确等于</option>
                <option value="regex">正则</option>
              </select>
              <input v-model="rule.value" type="text" placeholder="匹配值" aria-label="匹配值" />
              <button class="icon-button is-danger" type="button" title="删除条件" @click="removeProjectRule(project, rIdx)"><Trash2 :size="13" /></button>
            </div>
          </article>
        </div>
      </section>

      <!-- Categories -->
      <section class="data-section settings-section">
        <header class="section-heading">
          <div><span class="section-kicker">Categories</span><h2>应用与域名分类</h2></div>
          <button class="icon-button" type="button" title="添加分类规则" aria-label="添加分类规则" @click="addRule"><Plus :size="16" /></button>
        </header>
        <div class="settings-table category-rule-table">
          <div class="settings-table__head"><span>颜色</span><span>分类</span><span>目标</span><span>匹配规则</span><span>优先级</span><span /></div>
          <div v-for="rule in settings.categoryRules" :key="rule.id" class="settings-table__row">
            <input v-model="rule.color" class="color-input" type="color" :aria-label="`${rule.name} 颜色`" />
            <input v-model="rule.name" type="text" aria-label="分类名称" />
            <select v-model="rule.target" aria-label="分类目标"><option value="app">应用</option><option value="domain">域名</option></select>
            <input v-model="rule.pattern" type="text" placeholder="*github.com" aria-label="匹配规则" />
            <input v-model.number="rule.priority" type="number" min="-1000" max="1000" aria-label="优先级" />
            <button class="icon-button is-danger" type="button" title="删除规则" aria-label="删除规则" @click="removeRule(rule.id)"><Trash2 :size="14" /></button>
          </div>
          <div v-if="!settings.categoryRules.length" class="empty-inline">当前使用内置 ~140 域名 / ~70 应用分类规则</div>
        </div>
      </section>

      <!-- Git Repos -->
      <section class="data-section settings-section">
        <header class="section-heading">
          <div><span class="section-kicker">Git Commits</span><h2>本地 Git 仓库关联</h2></div>
          <GitBranch :size="18" />
        </header>
        <div class="git-config-grid">
          <label>
            <span>作者过滤（可选）</span>
            <input v-model="settings.gitAuthor" type="text" placeholder="例如 your-name 或邮箱" />
          </label>
          <div class="git-add-row">
            <input v-model="newRepoPath" type="text" placeholder="/absolute/path/to/repo" @keyup.enter="addGitRepo" />
            <button class="text-button" type="button" @click="addGitRepo"><Plus :size="14" />添加</button>
          </div>
        </div>
        <div v-if="settings.gitRepos?.length" class="repo-chip-list">
          <div v-for="(repo, idx) in settings.gitRepos" :key="repo" class="repo-chip">
            <FolderKanban :size="13" />
            <code>{{ repo }}</code>
            <button type="button" aria-label="移除仓库" @click="removeGitRepo(idx)"><Trash2 :size="13" /></button>
          </div>
        </div>
      </section>

      <!-- Work Schedule -->
      <section class="data-section settings-section">
        <header class="section-heading">
          <div><span class="section-kicker">Working hours</span><h2>多段工作时段</h2></div>
          <button class="icon-button" type="button" title="添加工作时段" aria-label="添加工作时段" @click="addSchedule"><Plus :size="16" /></button>
        </header>
        <div class="schedule-grid">
          <div v-for="segment in settings.workSchedule" :key="segment.id" class="schedule-row">
            <select v-model.number="segment.weekday" aria-label="星期">
              <option v-for="(label, index) in weekdays" :key="label" :value="index + 1">{{ label }}</option>
            </select>
            <input :value="minuteText(segment.startMinute)" type="time" aria-label="开始时间" @input="setMinutes(segment, 'startMinute', ($event.target as HTMLInputElement).value)" />
            <span>至</span>
            <input :value="minuteText(segment.endMinute)" type="time" aria-label="结束时间" @input="setMinutes(segment, 'endMinute', ($event.target as HTMLInputElement).value)" />
            <button class="icon-button is-danger" type="button" title="删除时段" aria-label="删除时段" @click="removeSchedule(segment.id)"><Trash2 :size="14" /></button>
          </div>
        </div>
      </section>

      <!-- Report Preferences -->
      <section class="data-section settings-section">
        <header class="section-heading">
          <div><span class="section-kicker">Reports</span><h2>日报区块与导出</h2></div>
          <Settings2 :size="18" />
        </header>
        <div class="report-block-list">
          <div v-for="(id, index) in orderedBlocks" :key="id" class="report-block-row">
            <strong>{{ blockLabel(id) }}</strong>
            <label class="check-control"><input type="checkbox" :checked="settings.reportPreferences.pinnedBlocks.includes(id)" @change="toggleList(settings.reportPreferences.pinnedBlocks, id, ($event.target as HTMLInputElement).checked)" />置顶</label>
            <label class="check-control"><input type="checkbox" :checked="settings.reportPreferences.hiddenBlocks.includes(id)" @change="toggleList(settings.reportPreferences.hiddenBlocks, id, ($event.target as HTMLInputElement).checked)" />隐藏</label>
            <button class="icon-button" type="button" :disabled="index === 0" title="上移" aria-label="上移" @click="moveBlock(id, -1)"><ArrowUp :size="14" /></button>
            <button class="icon-button" type="button" :disabled="index === orderedBlocks.length - 1" title="下移" aria-label="下移" @click="moveBlock(id, 1)"><ArrowDown :size="14" /></button>
          </div>
        </div>
        <div class="auto-export-row">
          <label class="toggle-control"><input v-model="settings.reportPreferences.autoExportEnabled" type="checkbox" /><span />自动导出</label>
          <input v-model="settings.reportPreferences.autoExportDirectory" type="text" :disabled="!settings.reportPreferences.autoExportEnabled" placeholder="/absolute/path/to/reports" aria-label="自动导出目录" />
        </div>
        <div class="auto-export-row">
          <label class="toggle-control"><input v-model="settings.reportPreferences.frontmatterEnabled" type="checkbox" /><span />YAML Frontmatter</label>
          <input v-model="settings.reportPreferences.targetSection" type="text" placeholder="可选锚点章节，例如 ## Work Review" aria-label="目标章节" />
        </div>
      </section>
    </template>
  </div>
</template>
